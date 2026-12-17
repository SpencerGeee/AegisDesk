//! Foreground-window capture (GDI BitBlt from the screen DC — capture-excluded windows such as our overlay are
//! omitted by DWM), perceptual dHash for static-frame skipping, WinRT Windows.Media.Ocr, and WebP encoding (FR-B7).
use base64::Engine;
use image::{imageops::FilterType, DynamicImage, RgbaImage};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowTextW};

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn foreground() -> Option<(isize, String)> {
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(h, &mut buf);
        Some((h.0 as isize, String::from_utf16_lossy(&buf[..n.max(0) as usize])))
    }
}

/// Capture the screen region under `hwnd` (or the full primary screen when hwnd == 0).
pub fn capture(hwnd: isize) -> anyhow::Result<Frame> {
    unsafe {
        let mut r = RECT::default();
        if hwnd != 0 {
            GetWindowRect(HWND(hwnd as *mut _), &mut r)?;
        } else {
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            r.right = GetSystemMetrics(SM_CXSCREEN);
            r.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        anyhow::ensure!(w > 8 && h > 8, "window too small to capture");
        let screen = GetDC(HWND::default());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let blt = BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(bgra.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(HWND::default(), screen);
        blt?;
        anyhow::ensure!(lines == h, "GetDIBits failed");
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(Frame { width: w as u32, height: h as u32, bgra })
    }
}

pub fn to_rgba(f: &Frame) -> RgbaImage {
    let mut rgba = f.bgra.clone();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    RgbaImage::from_raw(f.width, f.height, rgba).unwrap_or_default()
}

/// 64-bit difference hash of a 9x8 grayscale thumbnail.
pub fn dhash(img: &RgbaImage) -> u64 {
    let g = DynamicImage::ImageRgba8(img.clone()).resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let mut h = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            h = (h << 1) | (g.get_pixel(x, y)[0] > g.get_pixel(x + 1, y)[0]) as u64;
        }
    }
    h
}

pub fn ocr_available() -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}

/// Local, zero-cost WinRT OCR. Lines joined with newlines.
pub fn ocr(f: &Frame) -> anyhow::Result<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| anyhow::anyhow!("no Windows OCR language pack installed"))?;
    let max = OcrEngine::MaxImageDimension()?;
    let (w, h, bytes) = if f.width.max(f.height) > max {
        let img = DynamicImage::ImageRgba8(to_rgba(f)).resize(max, max, FilterType::Triangle).to_rgba8();
        let (w, h) = img.dimensions();
        let mut b = img.into_raw();
        for px in b.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        (w, h, b)
    } else {
        (f.width, f.height, f.bgra.clone())
    };
    let writer = DataWriter::new()?;
    writer.WriteBytes(&bytes)?;
    let buf = writer.DetachBuffer()?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let result = engine.RecognizeAsync(&bmp)?.get()?;
    let mut lines = vec![];
    for line in result.Lines()? {
        lines.push(line.Text()?.to_string());
    }
    Ok(lines.join("\n"))
}

/// JPEG q82 base64: lossy WebP of a photo-like screenshot runs 5-20× the
/// bytes of q82 JPEG, and every byte is upload + vision-ingest latency on the
/// critical path (measured solves at 25s+ with lossless). q82 is visually
/// transparent for screen text at these sizes.
fn encode_shot(img: DynamicImage, max_width: u32) -> anyhow::Result<String> {
    let img = if img.width() > max_width {
        img.resize(max_width, u32::MAX, FilterType::Triangle)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    enc.encode_image(&rgb)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

/// Screenshot base64 (JPEG q82), downscaled to `max_width`.
pub fn webp_base64(f: &Frame, max_width: u32) -> anyhow::Result<String> {
    encode_shot(DynamicImage::ImageRgba8(to_rgba(f)), max_width)
}

/// Left-pane crop (x in 0..frac of width), WebP base64 at native resolution
/// capped by `max_width`. Coding platforms put the problem statement+stub in
/// the left pane; at full-window scale that text is too small for the vision
/// model to read the exact stub signature (observed: invented function name).
pub fn webp_base64_left_crop(f: &Frame, frac: f32, max_width: u32) -> anyhow::Result<String> {
    let img = DynamicImage::ImageRgba8(to_rgba(f));
    let w = ((f.width as f32 * frac) as u32).max(1).min(f.width);
    let cropped = img.crop_imm(0, 0, w, f.height);
    encode_shot(cropped, max_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhash_stable_and_sensitive() {
        let a = RgbaImage::from_fn(64, 64, |x, _| image::Rgba([(x * 4) as u8, 0, 0, 255]));
        let b = RgbaImage::from_fn(64, 64, |x, _| image::Rgba([255 - (x * 4) as u8, 0, 0, 255]));
        assert_eq!(dhash(&a), dhash(&a.clone()));
        assert_ne!(dhash(&a), dhash(&b));
    }

    #[test]
    fn webp_encodes() {
        let f = Frame { width: 2000, height: 100, bgra: vec![128; 2000 * 100 * 4] };
        assert!(!webp_base64(&f, 1280).unwrap().is_empty());
    }
}
