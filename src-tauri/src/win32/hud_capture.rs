//! Publishes HUD pixels to the capture-hook shared page.
//!
//! `WDA_EXCLUDEFROMCAPTURE` blanks `PrintWindow` on the overlay (even for its owner), so the DLL
//! cannot snapshot the HUD itself.  WebView2's `CapturePreview` renders the web content directly in
//! the renderer, independent of DWM/display affinity, and preserves the transparent background.
//! This worker asks the UI thread for one PNG at a time, decodes it, converts RGBA to BGRA and calls
//! [`capture::publish_frame`].  The cadence is 25 fps when the HUD is live (`INTERVAL`
//! below) — the old 7-8 Hz was a slideshow in recordings. CapturePreview is async
//! (one in flight), and frames wider than `MAX_PUBLISH_W` are box-downscaled
//! before publish so a 2560px HUD does not cost a full PNG round-trip at 25 fps.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
use webview2_com::CapturePreviewCompletedHandler;
use win62::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use win62::Win32::System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};

use crate::win32::capture;

/// 25 fps while live (one CapturePreview in flight at a time, so the
/// effective rate is min(25, WebView2's completion rate)).
const INTERVAL: Duration = Duration::from_millis(40);
/// Publish width cap. CapturePreview PNG-encodes at full WebView2 size;
/// publishing 2560-wide frames costs more than the composite saves.
const MAX_PUBLISH_W: u32 = 1920;
const CAPTURE_TIMEOUT: Duration = Duration::from_millis(2500);
const MAX_PNG_BYTES: u64 = 64 * 1024 * 1024;

static STARTED: AtomicBool = AtomicBool::new(false);

/// Start the publisher once.  The thread lives for the process lifetime and idles when no live
/// session is armed, so `teardown()` does not need to join it.
pub fn start(app: &AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("hud-capture".into()).spawn(move || {
        // A panic in the WebView2 plumbing must not silently disable compositing forever: clear the
        // guard so the next `start` (next session) can spawn a fresh worker.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(app)));
        STARTED.store(false, Ordering::SeqCst);
        tracing::warn!("hud capture: worker stopped");
    });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
        tracing::warn!("hud capture: could not start worker");
    }
}

fn run(app: AppHandle) {
    let mut failures = 0u32;
    loop {
        if !capture::is_live() {
            failures = 0;
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        let started = Instant::now();
        match capture_once(&app) {
            Ok(png) => {
                failures = 0;
                if let Err(e) = publish_png(&png) {
                    tracing::warn!("hud capture: {e:#}");
                    failures += 1;
                }
            }
            Err(e) => {
                failures += 1;
                if failures <= 3 || failures.is_multiple_of(60) {
                    tracing::debug!("hud capture: {e:#}");
                }
            }
        }
        if failures >= 4 {
            // Four consecutive failures (typically a broken WebView2 capture) mean legacy
            // captures cannot composite.  Count one fault per streak, not one per attempt.
            if failures == 4 {
                capture::fault();
            }
            std::thread::sleep(Duration::from_millis(500));
        } else {
            let elapsed = started.elapsed();
            if elapsed < INTERVAL {
                std::thread::sleep(INTERVAL - elapsed);
            }
        }
    }
}

/// Ask the overlay's WebView2 for one PNG and copy it out of the COM stream on the UI thread.
fn capture_once(app: &AppHandle) -> anyhow::Result<Vec<u8>> {
    let window = app
        .get_webview_window("overlay")
        .ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    let (tx, rx) = mpsc::channel::<Option<Vec<u8>>>();
    let err_tx = tx.clone();
    window.with_webview(move |platform| {
        let core = match unsafe { platform.controller().CoreWebView2() } {
            Ok(core) => core,
            Err(_) => {
                let _ = err_tx.send(None);
                return;
            }
        };
        // SAFETY: a plain COM stream allocation.
        let stream = match unsafe { CreateStreamOnHGlobal(Default::default(), true) } {
            Ok(s) => s,
            Err(_) => {
                let _ = err_tx.send(None);
                return;
            }
        };
        let keep = stream.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            let bytes = if hr.is_ok() { read_stream(&keep) } else { None };
            let _ = tx.send(bytes);
            Ok(())
        }));
        // SAFETY: the controller is live on the UI thread and the handler keeps the stream alive
        // until WebView2 completes the capture.
        if unsafe { core.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) }.is_err() {
            let _ = err_tx.send(None);
        }
    })?;
    match rx.recv_timeout(CAPTURE_TIMEOUT) {
        Ok(Some(png)) if !png.is_empty() => Ok(png),
        Ok(_) => anyhow::bail!("CapturePreview returned no image"),
        Err(_) => anyhow::bail!("CapturePreview timed out"),
    }
}

fn read_stream(stream: &IStream) -> Option<Vec<u8>> {
    let mut stat = STATSTG::default();
    // SAFETY: `stream` is a live COM stream held by the caller.
    unsafe {
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        if stat.cbSize == 0 || stat.cbSize > MAX_PNG_BYTES {
            return None;
        }
        let mut bytes = vec![0u8; stat.cbSize as usize];
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut filled = 0usize;
        while filled < bytes.len() {
            let mut read = 0u32;
            let hr = stream.Read(bytes[filled..].as_mut_ptr() as *mut _, (bytes.len() - filled) as u32, Some(&mut read));
            if hr.is_err() || read == 0 {
                break;
            }
            filled += read as usize;
        }
        if filled == 0 {
            return None;
        }
        bytes.truncate(filled);
        Some(bytes)
    }
}

/// Decode the PNG, swap RGBA to BGRA and hand the straight-alpha pixels to the shared page.
fn publish_png(png: &[u8]) -> anyhow::Result<()> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)?;
    let mut rgba = image.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        anyhow::bail!("empty HUD capture");
    }
    if w > capture::MAX_FRAME_W || h > capture::MAX_FRAME_H {
        anyhow::bail!("HUD capture {w}x{h} exceeds the shared-page limit");
    }
    // The v3 slot is wider/shorter (3840×2160); a 3072×3072 frame fits v2 but
    // not v3. publish_frame dual-publishes only when the frame fits v3.
    let pixels: &mut [u8] = &mut rgba;
    swap_rb(pixels);
    let (pixels, w, h) = shrink_to_width(pixels, w, h);
    if !capture::publish_frame(&pixels, w, h) {
        anyhow::bail!("could not publish HUD frame");
    }
    Ok(())
}

/// Box-downscale to `MAX_PUBLISH_W` (nearest-sample over the source; cheap and
/// adequate for HUD text at recording scale). Returns the (possibly copied)
/// buffer and its dimensions.
fn shrink_to_width(px: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    if w <= MAX_PUBLISH_W {
        return (px.to_vec(), w, h);
    }
    let nw = MAX_PUBLISH_W;
    let nh = ((h as u64 * nw as u64) / w as u64).max(1) as u32;
    let xr = w as f32 / nw as f32;
    let yr = h as f32 / nh as f32;
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let sy = (y as f32 * yr) as u32;
        for x in 0..nw {
            let sx = (x as f32 * xr) as u32;
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((y * nw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&px[si..si + 4]);
        }
    }
    (out, nw, nh)
}

fn swap_rb(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_to_bgra_swaps_red_and_blue() {
        let mut px = [1u8, 2, 3, 4, 5, 6, 7, 8];
        swap_rb(&mut px);
        assert_eq!(px, [3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn shrink_below_cap_is_identity_and_above_cap_downscales() {
        let small = vec![9u8; 100 * 50 * 4];
        let (px, w, h) = shrink_to_width(&small, 100, 50);
        assert_eq!((w, h), (100, 50));
        assert_eq!(px.len(), small.len());

        let big = vec![7u8; 2560 * 1440 * 4];
        let (px, w, h) = shrink_to_width(&big, 2560, 1440);
        assert_eq!(w, MAX_PUBLISH_W);
        assert_eq!(h, 1080);
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert!(px.iter().all(|&b| b == 7));
    }
}
