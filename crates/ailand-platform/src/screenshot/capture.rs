//! Screen capture (BitBlt DIB), Z-ordered visible window enumeration (DWM bounds),
//! and 11×11 physical-pixel magnifier / `#RRGGBB` eyedropper sampling.

use std::mem::size_of;
use std::ptr;

use ailand_core::{MediaArtwork, RectF, ScreenRect};
use ailand_render::MagnifierPatch;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

/// Captures the requested monitor rectangle into a 32bpp opaque top-down PBGRA buffer.
pub fn capture_screen_pbgra(screen: ScreenRect) -> Option<(u32, u32, Vec<u8>)> {
    let w = screen.width.max(1) as u32;
    let h = screen.height.max(1) as u32;
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.0.is_null() {
            return None;
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.0.is_null() {
            ReleaseDC(None, hdc_screen);
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return None;
        };
        let old = SelectObject(hdc_mem, hbmp.into());
        let ok = BitBlt(
            hdc_mem,
            0,
            0,
            w as i32,
            h as i32,
            Some(hdc_screen),
            screen.left,
            screen.top,
            SRCCOPY,
        )
        .is_ok();
        let out = if ok && !bits.is_null() {
            let len = (w * h * 4) as usize;
            let mut buf = vec![0u8; len];
            ptr::copy_nonoverlapping(bits.cast::<u8>(), buf.as_mut_ptr(), len);
            for px in buf.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            Some((w, h, buf))
        } else {
            None
        };
        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);
        out
    }
}

struct EnumCtx {
    screen: ScreenRect,
    scale: f32,
    own_pid: u32,
    rects: Vec<RectF>,
}

/// Enumerates visible non-cloaked top-level windows intersecting `screen`, in Z order,
/// mapped into local DIP coordinates relative to `screen.(left, top)`.
pub fn enumerate_visible_windows_for_screen(screen: ScreenRect, scale: f32) -> Vec<RectF> {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL::from(true);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.own_pid {
                return BOOL::from(true);
            }
            let mut cls_buf = [0u16; 64];
            let clen = GetClassNameW(hwnd, &mut cls_buf);
            if clen > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..clen as usize]);
                if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
                    return BOOL::from(true);
                }
            }
            let mut cloaked = 0u32;
            let ck_ok = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            );
            if ck_ok.is_ok() && cloaked != 0 {
                return BOOL::from(true);
            }
            let mut rc = RECT::default();
            let got = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut rc as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
            .is_ok()
                || GetWindowRect(hwnd, &mut rc).is_ok();
            if !got {
                return BOOL::from(true);
            }
            let sl = ctx.screen.left;
            let st = ctx.screen.top;
            let sr = sl + ctx.screen.width;
            let sb = st + ctx.screen.height;
            let ix0 = rc.left.max(sl);
            let iy0 = rc.top.max(st);
            let ix1 = rc.right.min(sr);
            let iy1 = rc.bottom.min(sb);
            let s = ctx.scale.max(0.5);
            let w_dip = (ix1 - ix0) as f32 / s;
            let h_dip = (iy1 - iy0) as f32 / s;
            if w_dip >= 40.0 && h_dip >= 40.0 {
                ctx.rects.push(RectF::new(
                    (ix0 - sl) as f32 / s,
                    (iy0 - st) as f32 / s,
                    w_dip,
                    h_dip,
                ));
            }
        }
        BOOL::from(true)
    }

    let mut ctx = EnumCtx {
        screen,
        scale: scale.max(0.5),
        own_pid: std::process::id(),
        rects: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.rects
}

/// Samples an 11×11 physical pixel neighborhood centered at `(px_dip, py_dip)`.
pub fn sample_magnifier(art: &MediaArtwork, scale: f32, px_dip: f32, py_dip: f32) -> MagnifierPatch {
    let w = art.width as i32;
    let h = art.height as i32;
    let cx = (px_dip * scale).round().clamp(0.0, (w - 1).max(0) as f32) as i32;
    let cy = (py_dip * scale).round().clamp(0.0, (h - 1).max(0) as f32) as i32;
    let mut grid_rgb = [0u32; 121];
    let mut center_rgb = 0u32;
    for dy in -5i32..=5 {
        for dx in -5i32..=5 {
            let sx = cx + dx;
            let sy = cy + dy;
            let rgb = if sx >= 0 && sx < w && sy >= 0 && sy < h {
                let off = ((sy as usize) * (w as usize) + (sx as usize)) * 4;
                if off + 2 < art.pbgra.len() {
                    let b = art.pbgra[off] as u32;
                    let g = art.pbgra[off + 1] as u32;
                    let r = art.pbgra[off + 2] as u32;
                    (r << 16) | (g << 8) | b
                } else {
                    0
                }
            } else {
                0
            };
            grid_rgb[((dy + 5) * 11 + (dx + 5)) as usize] = rgb;
            if dx == 0 && dy == 0 {
                center_rgb = rgb;
            }
        }
    }
    MagnifierPatch {
        cursor_dip: (px_dip, py_dip),
        hex: format!("#{center_rgb:06X}"),
        center_rgb,
        grid_rgb,
    }
}
