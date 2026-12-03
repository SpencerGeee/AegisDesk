//! Dual-channel WASAPI capture (FR-B4): loopback of the default render endpoint (interviewer) and the default
//! capture endpoint (candidate). Each channel runs on its own MMCSS "Pro Audio" thread, converts the mix format to
//! 16 kHz mono i16, and pushes into a lock-free SPSC ring buffer. Device loss/default-device change → rebind.
use crate::stt::{Resampler, SpeakerChannel};
use ringbuf::traits::Producer;
use ringbuf::HeapProd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;

/// Running Welford stats over packet inter-arrival time.
#[derive(Default)]
pub struct AudioStats {
    pub dropped_frames: AtomicU64,
    pub recoveries: AtomicU64,
    pub captured_samples: AtomicU64,
    jitter: Mutex<(u64, f64, f64)>, // n, mean, m2
}

impl AudioStats {
    fn record_interval(&self, ms: f64) {
        if let Ok(mut j) = self.jitter.lock() {
            let (n, mean, m2) = &mut *j;
            *n += 1;
            let d = ms - *mean;
            *mean += d / *n as f64;
            *m2 += d * (ms - *mean);
        }
    }
    /// Standard deviation of packet inter-arrival interval, ms.
    pub fn jitter_ms(&self) -> f64 {
        self.jitter.lock().map(|j| if j.0 > 1 { (j.2 / (j.0 - 1) as f64).sqrt() } else { 0.0 }).unwrap_or(0.0)
    }
}

pub fn spawn_capture(
    channel: SpeakerChannel,
    mut prod: HeapProd<i16>,
    stop: Arc<AtomicBool>,
    stats: Arc<AudioStats>,
    on_event: Arc<dyn Fn(String) + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("wasapi-{channel:?}"))
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let task: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
            let mut idx = 0u32;
            let _ = AvSetMmThreadCharacteristicsW(PCWSTR(task.as_ptr()), &mut idx);
            while !stop.load(Ordering::Relaxed) {
                match run_session(channel, &mut prod, &stop, &stats) {
                    Ok(()) => break,
                    Err(e) => {
                        stats.recoveries.fetch_add(1, Ordering::Relaxed);
                        on_event(format!("{channel:?} audio rebind: {e}"));
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        })
        .expect("spawn wasapi thread")
}

unsafe fn default_device_id(en: &IMMDeviceEnumerator, loopback: bool) -> windows::core::Result<String> {
    let dev = en.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
    let p = dev.GetId()?;
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    Ok(s)
}

unsafe fn run_session(channel: SpeakerChannel, prod: &mut HeapProd<i16>, stop: &AtomicBool, stats: &AudioStats) -> anyhow::Result<()> {
    let loopback = channel == SpeakerChannel::Interviewer;
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let dev = en.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
    let bound_id = default_device_id(&en, loopback)?;
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let pfmt = client.GetMixFormat()?;
    let fmt: WAVEFORMATEX = *pfmt;
    let is_float = fmt.wFormatTag as u32 == WAVE_FORMAT_IEEE_FLOAT
        || (fmt.wFormatTag as u32 == WAVE_FORMAT_EXTENSIBLE && {
            let ext = pfmt as *const WAVEFORMATEXTENSIBLE;
            std::ptr::read_unaligned(std::ptr::addr_of!((*ext).SubFormat)) == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        });
    let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
    let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, pfmt, None);
    CoTaskMemFree(Some(pfmt as *const _));
    init?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;

    let chans = fmt.nChannels.max(1) as usize;
    let bits = fmt.wBitsPerSample;
    let mut rs = Resampler::new(fmt.nSamplesPerSec, 16_000);
    let mut out = Vec::with_capacity(4096);
    let mut last_packet: Option<Instant> = None;
    let mut last_dev_check = Instant::now();
    let result = loop {
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
        loop {
            let n = cap.GetNextPacketSize()?;
            if n == 0 {
                break;
            }
            let now = Instant::now();
            if let Some(t) = last_packet {
                stats.record_interval(now.duration_since(t).as_secs_f64() * 1000.0);
            }
            last_packet = Some(now);
            let (mut data, mut frames, mut bflags) = (std::ptr::null_mut(), 0u32, 0u32);
            cap.GetBuffer(&mut data, &mut frames, &mut bflags, None, None)?;
            out.clear();
            let silent = bflags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            for f in 0..frames as usize {
                let mut acc = 0f32;
                if !silent {
                    for c in 0..chans {
                        let i = f * chans + c;
                        acc += match (is_float, bits) {
                            (true, _) => *(data as *const f32).add(i),
                            (false, 16) => *(data as *const i16).add(i) as f32 / 32768.0,
                            (false, 32) => *(data as *const i32).add(i) as f32 / 2_147_483_648.0,
                            _ => 0.0,
                        };
                    }
                }
                rs.push(acc / chans as f32, &mut out);
            }
            cap.ReleaseBuffer(frames)?;
            let pushed = prod.push_slice(&out);
            stats.captured_samples.fetch_add(pushed as u64, Ordering::Relaxed);
            stats.dropped_frames.fetch_add((out.len() - pushed) as u64, Ordering::Relaxed);
        }
        if last_dev_check.elapsed() > Duration::from_secs(1) {
            last_dev_check = Instant::now();
            // ponytail: polls default-device id each second instead of an IMMNotificationClient COM sink; same rebind path.
            if default_device_id(&en, loopback).map(|id| id != bound_id).unwrap_or(true) {
                break Err(anyhow::anyhow!("default endpoint changed"));
            }
        }
    };
    let _ = client.Stop();
    result
}
