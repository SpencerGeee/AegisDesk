pub mod deepgram;
pub mod groq;
pub mod vad;
pub mod whisper_sidecar;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerChannel {
    Interviewer, // WASAPI Loopback
    Candidate,   // WASAPI Microphone
}

impl SpeakerChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            SpeakerChannel::Interviewer => "interviewer",
            SpeakerChannel::Candidate => "candidate",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptDelta {
    pub speaker: SpeakerChannel,
    pub text: String,
    pub is_final: bool,
    pub confidence: f32,
    pub audio_latency_ms: f64,
    pub timestamp_ms: i64,
    pub engine: String,
    /// Flux EagerEndOfTurn: turn probably over; safe to start a speculative answer.
    #[serde(default)]
    pub eager: bool,
}

/// One 32 ms (512-sample) 16 kHz frame plus its VAD decision.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub pcm: Vec<i16>,
    pub speech: bool,
}

pub const FRAME: usize = 512;
pub const RATE: u32 = 16_000;

/// Engines consume frames until the stream ends (Ok) or the engine fails (Err → router fails over, same receiver).
#[async_trait]
pub trait SttEngine: Send + Sync {
    fn engine_name(&self) -> &'static str;
    async fn run(&self, channel: SpeakerChannel, rx: &mut mpsc::Receiver<AudioFrame>, out: &mpsc::Sender<TranscriptDelta>) -> anyhow::Result<()>;
    async fn health_check(&self) -> bool;
}

/// Utterance-level engines (Groq, whisper-server) transcribe one VAD-segmented WAV.
#[async_trait]
pub trait UtteranceTranscriber: Send + Sync {
    fn name(&self) -> &'static str;
    async fn transcribe(&self, wav: Vec<u8>) -> anyhow::Result<String>;
}

/// Generic VAD segmenter → utterance transcriber adapter. Utterance ends after 250 ms (8 frames) of silence.
pub struct UtteranceEngine<T: UtteranceTranscriber>(pub T);

pub fn now_ms() -> i64 {
    crate::db::now_ms()
}

#[async_trait]
impl<T: UtteranceTranscriber> SttEngine for UtteranceEngine<T> {
    fn engine_name(&self) -> &'static str {
        self.0.name()
    }
    async fn run(&self, channel: SpeakerChannel, rx: &mut mpsc::Receiver<AudioFrame>, out: &mpsc::Sender<TranscriptDelta>) -> anyhow::Result<()> {
        let mut seg: Vec<i16> = Vec::new();
        let mut silence = 0usize;
        while let Some(f) = rx.recv().await {
            if f.speech {
                silence = 0;
                seg.extend_from_slice(&f.pcm);
            } else if !seg.is_empty() {
                silence += 1;
                seg.extend_from_slice(&f.pcm);
                // flush at end-of-utterance, or cap utterances at 30 s
                if silence >= 8 || seg.len() > RATE as usize * 30 {
                    let pcm = std::mem::take(&mut seg);
                    silence = 0;
                    if pcm.len() < RATE as usize / 4 {
                        continue; // <250 ms blip
                    }
                    let t0 = std::time::Instant::now();
                    let text = self.0.transcribe(wav_bytes(&pcm)?).await?;
                    let text = text.trim().to_string();
                    if text.is_empty() || text == "[BLANK_AUDIO]" {
                        continue;
                    }
                    out.send(TranscriptDelta {
                        speaker: channel,
                        text,
                        is_final: true,
                        confidence: 0.0,
                        audio_latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                        timestamp_ms: now_ms(),
                        engine: self.0.name().into(),
                        eager: false,
                    })
                    .await?;
                }
            }
        }
        Ok(())
    }
    async fn health_check(&self) -> bool {
        true
    }
}

pub fn wav_bytes(pcm: &[i16]) -> anyhow::Result<Vec<u8>> {
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::new(&mut cur, spec)?;
        for s in pcm {
            w.write_sample(*s)?;
        }
        w.finalize()?;
    }
    Ok(cur.into_inner())
}

/// Box-filter decimating resampler (acts as a crude low-pass for 48k/44.1k → 16k). Carries phase across packets.
pub struct Resampler {
    ratio: f64,
    pos: f64,
    acc: f32,
    n: u32,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self { ratio: in_rate as f64 / out_rate as f64, pos: 0.0, acc: 0.0, n: 0 }
    }
    pub fn push(&mut self, s: f32, out: &mut Vec<i16>) {
        self.acc += s;
        self.n += 1;
        self.pos += 1.0;
        while self.pos >= self.ratio {
            let v = (self.acc / self.n.max(1) as f32).clamp(-1.0, 1.0);
            out.push((v * 32767.0) as i16);
            self.pos -= self.ratio;
            if self.pos >= self.ratio {
                continue; // upsampling: repeat sample
            }
            self.acc = 0.0;
            self.n = 0;
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SttPreference {
    Auto,
    Cloud,
    Local,
}

/// Ordered engine chain per preference. Engines lacking credentials are skipped by their constructors.
pub async fn build_chain(pref: SttPreference, auth: &dyn crate::llm::AuthCredentialProvider, sidecar: Arc<whisper_sidecar::WhisperSidecar>) -> Vec<Arc<dyn SttEngine>> {
    let mut chain: Vec<Arc<dyn SttEngine>> = vec![];
    if pref != SttPreference::Local {
        if let Ok(crate::llm::AuthCredential::ApiKey { secret }) = auth.resolve("deepgram").await {
            chain.push(Arc::new(deepgram::Deepgram::new(zeroize::Zeroizing::new(secret))));
        }
        if let Ok(crate::llm::AuthCredential::ApiKey { secret }) = auth.resolve("groq").await {
            chain.push(Arc::new(UtteranceEngine(groq::GroqWhisper::new(zeroize::Zeroizing::new(secret)))));
        }
    }
    if pref != SttPreference::Cloud || chain.is_empty() {
        chain.push(Arc::new(UtteranceEngine(whisper_sidecar::SidecarTranscriber(sidecar))));
    }
    chain
}

/// Reports (channel, active engine, error) whenever the router switches backend.
pub type SwitchFn = Arc<dyn Fn(SpeakerChannel, &str, Option<String>) + Send + Sync>;

/// SttRouter: runs engines in order on the same frame receiver; on failure fails over mid-session without dropping
/// queued audio. `on_switch` reports the active backend (Amber pill in HUD).
pub async fn run_router(
    channel: SpeakerChannel,
    chain: Vec<Arc<dyn SttEngine>>,
    mut rx: mpsc::Receiver<AudioFrame>,
    out: mpsc::Sender<TranscriptDelta>,
    on_switch: SwitchFn,
) {
    for engine in chain.iter() {
        on_switch(channel, engine.engine_name(), None);
        match engine.run(channel, &mut rx, &out).await {
            Ok(()) => return,
            Err(e) => on_switch(channel, engine.engine_name(), Some(e.to_string())),
        }
    }
    on_switch(channel, "none", Some("all STT engines failed".into()));
    while rx.recv().await.is_some() {} // drain so capture never blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_48k_to_16k_ratio() {
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = vec![];
        for i in 0..48_000 {
            r.push(((i as f32) * 0.01).sin() * 0.5, &mut out);
        }
        assert_eq!(out.len(), 16_000);
        let mut r = Resampler::new(8_000, 16_000);
        let mut out = vec![];
        for _ in 0..8_000 {
            r.push(0.25, &mut out);
        }
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|s| (*s - 8191).abs() < 2));
    }

    #[test]
    fn wav_header() {
        let w = wav_bytes(&[0i16; 160]).unwrap();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(w.len(), 44 + 320);
    }
}
