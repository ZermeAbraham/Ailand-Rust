//! Screenshot export helpers: `CF_DIB` clipboard copy, vector + DirectWrite baking,
//! and collision-safe `Ailand_YYYYMMDD_HHMMSS.png` paths.

use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;

use ailand_core::{bake_commands_into_pbgra, MediaArtwork, RectF, ShotCmd, ShotEditorModel};
use ailand_render::bake_text_and_steps_into_pbgra;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use crate::telemetry::local_datetime_filename_stamp;

const CF_DIB: u32 = 8;

/// Writes a 32bpp bottom-up PBGRA image to the Windows clipboard as standard `CF_DIB`
/// (expected by Paint, Word, Discord, and Electron consumers).
pub fn write_pbgra_to_clipboard_dib(hwnd: HWND, width: u32, height: u32, pbgra: &[u8]) -> bool {
    let Some(row_bytes) = width.checked_mul(4) else {
        return false;
    };
    let Some(pixel_bytes) = row_bytes.checked_mul(height) else {
        return false;
    };
    let row_bytes = row_bytes as usize;
    let pixel_bytes = pixel_bytes as usize;
    if width == 0 || height == 0 || pbgra.len() < pixel_bytes {
        return false;
    }
    let hdr = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };
    let total = size_of::<BITMAPINFOHEADER>() + pixel_bytes;
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let ok = if EmptyClipboard().is_ok() {
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) {
                let dst = GlobalLock(hmem).cast::<u8>();
                if !dst.is_null() {
                    ptr::copy_nonoverlapping(
                        (&hdr as *const BITMAPINFOHEADER).cast::<u8>(),
                        dst,
                        size_of::<BITMAPINFOHEADER>(),
                    );
                    let pixels_dst = dst.add(size_of::<BITMAPINFOHEADER>());
                    let h = height as usize;
                    for y in 0..h {
                        let src_row = pbgra.as_ptr().add((h - 1 - y) * row_bytes);
                        ptr::copy_nonoverlapping(src_row, pixels_dst.add(y * row_bytes), row_bytes);
                    }
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_DIB, Some(HANDLE(hmem.0))).is_ok() {
                        true
                    } else {
                        let _ = GlobalFree(Some(hmem));
                        false
                    }
                } else {
                    let _ = GlobalFree(Some(hmem));
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        let _ = CloseClipboard();
        ok
    }
}

/// Crops `bg_art` to `sel` and bakes ALL vector tools (including Text & Step digits via D2D/DWrite).
pub(super) fn crop_and_bake_pbgra(
    bg_art: &MediaArtwork,
    sel: RectF,
    scale: f32,
    editor: &ShotEditorModel,
) -> (u32, u32, Vec<u8>) {
    let x0 = (sel.x * scale).round().max(0.0) as u32;
    let y0 = (sel.y * scale).round().max(0.0) as u32;
    let cw = ((sel.w * scale).round() as u32).clamp(1, bg_art.width.saturating_sub(x0).max(1));
    let ch = ((sel.h * scale).round() as u32).clamp(1, bg_art.height.saturating_sub(y0).max(1));
    let mut out = vec![0u8; (cw * ch * 4) as usize];
    for row in 0..ch {
        let sy = (y0 + row).min(bg_art.height.saturating_sub(1)) as usize;
        let src_off = (sy * bg_art.width as usize + x0 as usize) * 4;
        let dst_off = (row * cw * 4) as usize;
        let copy_len = (cw as usize * 4).min(bg_art.pbgra.len().saturating_sub(src_off));
        if copy_len > 0 {
            out[dst_off..dst_off + copy_len]
                .copy_from_slice(&bg_art.pbgra[src_off..src_off + copy_len]);
        }
    }
    let s = scale;
    let shifted: Vec<ShotCmd> = editor
        .undo_stack
        .iter()
        .map(|c| match c {
            ShotCmd::Pen { points, color, width } => ShotCmd::Pen {
                points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(),
                color: *color,
                width: width * s,
            },
            ShotCmd::Highlight { points, color, width } => ShotCmd::Highlight {
                points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(),
                color: *color,
                width: width * s,
            },
            ShotCmd::Arrow { x0, y0, x1, y1, color, width } => ShotCmd::Arrow {
                x0: (x0 - sel.x) * s,
                y0: (y0 - sel.y) * s,
                x1: (x1 - sel.x) * s,
                y1: (y1 - sel.y) * s,
                color: *color,
                width: width * s,
            },
            ShotCmd::Rect { rect, color, width } => ShotCmd::Rect {
                rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s),
                color: *color,
                width: width * s,
            },
            ShotCmd::Blur { rect, block_size } => ShotCmd::Blur {
                rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s),
                block_size: (*block_size as f32 * s).round().max(6.0) as u32,
            },
            ShotCmd::Step { x, y, number, color, radius } => ShotCmd::Step {
                x: (x - sel.x) * s,
                y: (y - sel.y) * s,
                number: *number,
                color: *color,
                radius: radius * s,
            },
            ShotCmd::Text { x, y, text, color, size } => ShotCmd::Text {
                x: (x - sel.x) * s,
                y: (y - sel.y) * s,
                text: text.clone(),
                color: *color,
                size: size * s,
            },
        })
        .collect();
    bake_commands_into_pbgra(cw, ch, &mut out, &shifted);
    bake_text_and_steps_into_pbgra(cw, ch, &mut out, &shifted);
    (cw, ch, out)
}

/// Returns a collision-free screenshot save path (`Ailand_YYYYMMDD_HHMMSS.png`).
pub(super) fn unique_screenshot_path() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let pics = base.join("Pictures").join("Screenshots");
    let dir = if pics.is_dir() { pics } else { base.join("Pictures") };
    let _ = std::fs::create_dir_all(&dir);
    let stamp = local_datetime_filename_stamp();
    let candidate = dir.join(format!("Ailand_{stamp}.png"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 1..1000u32 {
        let next = dir.join(format!("Ailand_{stamp}_{n}.png"));
        if !next.exists() {
            return next;
        }
    }
    candidate
}
