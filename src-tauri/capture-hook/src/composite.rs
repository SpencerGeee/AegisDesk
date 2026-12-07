//! Software compositing of app-published HUD pixels.
//!
//! The overlay is excluded from capture (`WDA_EXCLUDEFROMCAPTURE`), and Windows blanks
//! `PrintWindow` on an excluded window even for its owner.  The app therefore renders the HUD with
//! WebView2 `CapturePreview` (renderer-level, unaffected by display affinity) and publishes straight
//! BGRA frames through `capture::publish_frame`.  This module only maps those pixels into a capture
//! surface: no window snapping, no affinity toggling, no cross-process `PrintWindow`.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null_mut, slice_from_raw_parts_mut};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HANDLE, POINT};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDCOrgEx, GetObjectType, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, OBJ_MEMDC,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
}

/// The clipped, scaled placement of a HUD sub-rect inside a capture rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mapping {
    /// Source sub-rect in HUD frame pixels.
    pub sx: i32,
    pub sy: i32,
    pub sw: i32,
    pub sh: i32,
    /// Destination sub-rect in the capture surface.
    pub dx: i32,
    pub dy: i32,
    pub dw: i32,
    pub dh: i32,
}

/// Intersect the HUD with the captured source region, then map the intersection into the
/// destination region.  `hud` is the screen rect and `hud_px` the published frame's pixel size;
/// they can differ by DPI rounding, so source coordinates are scaled separately.  `src` and `dst`
/// are screen-space rectangles; `dst` may be larger or smaller than `src` (StretchBlt), in which
/// case the HUD is scaled with it.
pub fn map(hud: Rect, hud_px: (i32, i32), src: Rect, dst: Rect) -> Option<Mapping> {
    if hud.is_empty() || hud_px.0 <= 0 || hud_px.1 <= 0 || src.is_empty() || dst.is_empty() {
        return None;
    }
    let x1 = hud.x.max(src.x);
    let y1 = hud.y.max(src.y);
    let x2 = hud.right().min(src.right());
    let y2 = hud.bottom().min(src.bottom());
    if x2 <= x1 || y2 <= y1 {
        return None;
    }
    let map_axis = |pos: i32, origin: i32, size: i32, dest_origin: i32, dest_size: i32| -> i32 {
        let rel = (pos - origin) as i64;
        (dest_origin as i64 + rel * dest_size as i64 / size as i64) as i32
    };
    let sx = ((x1 - hud.x) as i64 * hud_px.0 as i64 / hud.w as i64) as i32;
    let sy = ((y1 - hud.y) as i64 * hud_px.1 as i64 / hud.h as i64) as i32;
    let sx2 = ((x2 - hud.x) as i64 * hud_px.0 as i64 / hud.w as i64) as i32;
    let sy2 = ((y2 - hud.y) as i64 * hud_px.1 as i64 / hud.h as i64) as i32;
    let dx = map_axis(x1, src.x, src.w, dst.x, dst.w);
    let dy = map_axis(y1, src.y, src.h, dst.y, dst.h);
    let dx2 = map_axis(x2, src.x, src.w, dst.x, dst.w);
    let dy2 = map_axis(y2, src.y, src.h, dst.y, dst.h);
    let dw = (dx2 - dx).max(1);
    let dh = (dy2 - dy).max(1);
    Some(Mapping { sx, sy, sw: (sx2 - sx).max(1), sh: (sy2 - sy).max(1), dx, dy, dw, dh })
}

/// One published HUD frame: straight (non-premultiplied) top-down BGRA.
pub struct HudFrame {
    pub w: i32,
    pub h: i32,
    pixels: Vec<u8>,
}

impl HudFrame {
    fn sample(&self, x: i32, y: i32) -> (u8, u8, u8, u8) {
        let x = x.clamp(0, self.w - 1);
        let y = y.clamp(0, self.h - 1);
        let i = ((y * self.w + x) * 4) as usize;
        (self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3])
    }
}

struct Cached {
    seq: u32,
    w: i32,
    h: i32,
    frame: Arc<HudFrame>,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// Copy (once per `frame_seq`) and return the latest HUD frame.  The DLL caches by sequence so a
/// 60 fps DXGI capture does not recopy the bitmap for every desktop frame.
pub fn hud() -> Option<Arc<HudFrame>> {
    let snap = crate::shared::peek()?;
    if let Ok(guard) = CACHE.lock() {
        if let Some(c) = guard.as_ref() {
            if c.seq == snap.frame_seq && c.w == snap.frame_w as i32 && c.h == snap.frame_h as i32 {
                return Some(c.frame.clone());
            }
        }
    }
    let data = crate::shared::frame()?;
    let frame = Arc::new(HudFrame { w: data.w, h: data.h, pixels: data.pixels });
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some(Cached { seq: data.seq, w: data.w, h: data.h, frame: frame.clone() });
    }
    Some(frame)
}

/// Paint a mapped HUD region onto a memory DC with `AlphaBlend`.  1:1 only: scaling happens in the
/// temporary DIB so GDI never has to stretch an alpha channel (StretchBlt drops it).  Pixel alpha
/// already carries the CSS glass opacity, so no extra global multiplier is applied.
pub fn paint_dc(dest: HDC, m: &Mapping, frame: &HudFrame) -> bool {
    if m.dw <= 0 || m.dh <= 0 || m.sw <= 0 || m.sh <= 0 {
        return false;
    }
    SCRATCH.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else { return false };
        if !slot.as_ref().is_some_and(|d| d.w == m.dw && d.h == m.dh) {
            *slot = Dib::new(m.dw, m.dh);
        }
        let Some(tmp) = slot.as_mut() else { return false };
        let pixels = tmp.pixels();
        for y in 0..m.dh {
            let sy = m.sy + (y as i64 * m.sh as i64 / m.dh as i64) as i32;
            for x in 0..m.dw {
                let sx = m.sx + (x as i64 * m.sw as i64 / m.dw as i64) as i32;
                let (b, g, r, a) = frame.sample(sx, sy);
                let i = ((y * m.dw + x) * 4) as usize;
                // AlphaBlend expects premultiplied source pixels.
                pixels[i] = (b as u32 * a as u32 / 255) as u8;
                pixels[i + 1] = (g as u32 * a as u32 / 255) as u8;
                pixels[i + 2] = (r as u32 * a as u32 / 255) as u8;
                pixels[i + 3] = a;
            }
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        // SAFETY: both DCs are valid for the duration of the call and `tmp` is `dw x dh`.
        unsafe { AlphaBlend(dest, m.dx, m.dy, m.dw, m.dh, tmp.hdc, 0, 0, m.dw, m.dh, blend).as_bool() }
    })
}

thread_local! {
    /// Reused across frames: capture clients call `BitBlt` at 30-120 fps, and allocating a
    /// multi-megabyte DIB for every composited frame is measurable CPU and allocator churn.
    static SCRATCH: RefCell<Option<Dib>> = const { RefCell::new(None) };
}

/// Composite into a top-down BGRA buffer (the staging copy of a DXGI desktop frame).
pub fn blend_buffer(dst: &mut [u8], pitch: usize, height: i32, m: &Mapping, frame: &HudFrame) {
    if m.dw <= 0 || m.dh <= 0 || m.sw <= 0 || m.sh <= 0 || pitch < 4 {
        return;
    }
    for y in 0..m.dh {
        let row = m.dy + y;
        if row < 0 || row >= height {
            continue;
        }
        let sy = m.sy + (y as i64 * m.sh as i64 / m.dh as i64) as i32;
        let row_base = row as usize * pitch;
        for x in 0..m.dw {
            let col = m.dx + x;
            if col < 0 {
                continue;
            }
            let i = row_base + col as usize * 4;
            if i + 3 >= dst.len() {
                continue;
            }
            let sx = m.sx + (x as i64 * m.sw as i64 / m.dw as i64) as i32;
            let (b, g, r, a) = frame.sample(sx, sy);
            if a == 0 {
                continue;
            }
            let inv = 255 - a as u32;
            for (offset, src) in [b, g, r].into_iter().enumerate() {
                let d = dst[i + offset] as u32;
                dst[i + offset] = ((src as u32 * a as u32 + d * inv) / 255) as u8;
            }
            dst[i + 3] = 255;
        }
    }
}

/// A memory DC with a top-down 32-bit DIB selected.  Top-down (`-height`) matches DXGI row order.
struct Dib {
    hdc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

// The DIB is only touched while the caller holds it; hooks serialize with a thread-local guard.
unsafe impl Send for Dib {}

impl Dib {
    fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        bmi.bmiHeader.biSizeImage = (w as u32) * (h as u32) * 4;
        let mut bits: *mut c_void = null_mut();
        // SAFETY: a plain DIB allocation; every failure path deletes what it created.
        unsafe {
            let bitmap = match CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
                Ok(b) => b,
                Err(_) => return None,
            };
            if bits.is_null() {
                let _ = DeleteObject(bitmap);
                return None;
            }
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                let _ = DeleteObject(bitmap);
                return None;
            }
            let old = SelectObject(hdc, bitmap);
            Some(Dib { hdc, bitmap, old, bits: bits as *mut u8, w, h })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the DIB owns `w * h * 4` bytes of top-down BGRA.
        unsafe { &mut *slice_from_raw_parts_mut(self.bits, (self.w as usize) * (self.h as usize) * 4) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: restoring the original object before deleting is required by GDI.
        unsafe {
            SelectObject(self.hdc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.hdc);
        }
    }
}

/// Screen origin of a DC: the point that its (0,0) maps to.
pub fn dc_origin(hdc: HDC) -> Option<POINT> {
    let mut origin = POINT::default();
    // SAFETY: plain GDI query.
    if unsafe { GetDCOrgEx(hdc, &mut origin) }.as_bool() {
        Some(origin)
    } else {
        None
    }
}

/// True for memory DCs, i.e. the destinations of screen-capture blits.  Painting a screen DC would
/// draw the HUD a second time, on screen.
pub fn is_memory_dc(hdc: HDC) -> bool {
    // SAFETY: plain GDI query.
    unsafe { GetObjectType(HGDIOBJ(hdc.0)) == OBJ_MEMDC.0 as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn map_clips_and_preserves_position() {
        let m = map(rect(100, 100, 50, 50), (50, 50), rect(0, 0, 200, 200), rect(0, 0, 200, 200)).unwrap();
        assert_eq!((m.sx, m.sy, m.sw, m.sh), (0, 0, 50, 50));
        assert_eq!((m.dx, m.dy, m.dw, m.dh), (100, 100, 50, 50));
    }

    #[test]
    fn map_clips_at_capture_edge() {
        // HUD starts at x=180, capture ends at 200: 20 px of HUD are actually in the image.
        let m = map(rect(180, 0, 50, 50), (50, 50), rect(0, 0, 200, 50), rect(0, 0, 200, 50)).unwrap();
        assert_eq!((m.sx, m.dx, m.sw), (0, 180, 20));
    }

    #[test]
    fn map_is_none_outside() {
        assert!(map(rect(300, 300, 10, 10), (10, 10), rect(0, 0, 100, 100), rect(0, 0, 100, 100)).is_none());
        assert!(map(rect(0, 0, 0, 0), (1, 1), rect(0, 0, 1, 1), rect(0, 0, 1, 1)).is_none());
    }

    #[test]
    fn map_scales_with_stretch_blit() {
        // Source region 100x100 scaled to 200x200: HUD at (10,10) lands at (20,20), doubled.
        let m = map(rect(10, 10, 20, 20), (20, 20), rect(0, 0, 100, 100), rect(0, 0, 200, 200)).unwrap();
        assert_eq!((m.dx, m.dy, m.dw, m.dh), (20, 20, 40, 40));
        assert_eq!((m.sx, m.sy, m.sw, m.sh), (0, 0, 20, 20));
    }

    #[test]
    fn map_scales_source_pixels_independently_of_screen_size() {
        // 125 % DPI: 100 screen px correspond to 125 frame px.
        let m = map(rect(0, 0, 100, 100), (125, 125), rect(0, 0, 100, 100), rect(0, 0, 100, 100)).unwrap();
        assert_eq!((m.sx, m.sy, m.sw, m.sh), (0, 0, 125, 125));
    }
}
