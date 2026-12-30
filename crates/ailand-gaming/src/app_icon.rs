//! Native Win32 executable icon extractor (`SHGetFileInfoW` -> 32bpp PBGRA `MediaArtwork`).
//! Zero external crates, zero GDI leaks.

use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};

use ailand_core::MediaArtwork;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, GetObjectW,
    SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, GetIconInfo, DI_NORMAL, HICON, ICONINFO,
};

static ICON_SEQ: AtomicU64 = AtomicU64::new(900_000);

/// Extracts the shell icon for an `.exe` path into premultiplied BGRA bytes.
pub fn extract_exe_icon_pbgra(exe_path: &str, size_hint: u32) -> Option<MediaArtwork> {
    if exe_path.trim().is_empty() {
        return None;
    }
    let _com = crate::com_guard::ComGuard::init_sta();
    let path_w = HSTRING::from(exe_path);
    let mut sfi = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(path_w.as_ptr()),
            Default::default(),
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if res == 0 || sfi.hIcon.is_invalid() {
        return None;
    }
    let hicon = sfi.hIcon;
    let out = unsafe { icon_to_pbgra(hicon, size_hint) };
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    out
}

unsafe fn render_monochrome_icon_pbgra(
    hicon: HICON,
    hbm_mask: HBITMAP,
    size_hint: u32,
) -> Option<MediaArtwork> {
    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            hbm_mask.into(),
            size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    let (w, h) = if got > 0 && bm.bmWidth > 0 && bm.bmHeight >= 2 {
        ((bm.bmWidth as u32).clamp(1, 256), ((bm.bmHeight / 2) as u32).clamp(1, 256))
    } else {
        let s = size_hint.clamp(16, 256);
        (s, s)
    };
    let px_count = (w as usize).checked_mul(h as usize)?;
    let byte_len = px_count.checked_mul(4)?;
    let render_on_bg = |bg: u8| -> Option<Vec<u8>> {
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return None;
        }
        let bi = BITMAPINFO {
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
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = (unsafe { CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) }) else {
            unsafe { let _ = DeleteDC(hdc); }
            return None;
        };
        if bits.is_null() {
            unsafe {
                let _ = DeleteObject(dib.into());
                let _ = DeleteDC(hdc);
            }
            return None;
        }
        unsafe {
            std::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len).fill(bg);
            let old = SelectObject(hdc, dib.into());
            let _ = DrawIconEx(hdc, 0, 0, hicon, w as i32, h as i32, 0, None, DI_NORMAL);
            let out = std::slice::from_raw_parts(bits.cast::<u8>(), byte_len).to_vec();
            let _ = SelectObject(hdc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(hdc);
            Some(out)
        }
    };

    let mut black = render_on_bg(0x00)?;
    let white = render_on_bg(0xFF)?;
    let mut any_opaque = false;
    for (bpx, wpx) in black.as_chunks_mut::<4>().0.iter_mut().zip(white.as_chunks::<4>().0.iter()) {
        if bpx[0] == 0 && bpx[1] == 0 && bpx[2] == 0 && wpx[0] == 255 && wpx[1] == 255 && wpx[2] == 255 {
            *bpx = [0, 0, 0, 0];
        } else if bpx[0] == 255 && bpx[1] == 255 && bpx[2] == 255 && wpx[0] == 0 && wpx[1] == 0 && wpx[2] == 0 {
            *bpx = [255, 255, 255, 255];
            any_opaque = true;
        } else {
            bpx[3] = 255;
            any_opaque = true;
        }
    }
    any_opaque.then(|| MediaArtwork {
        id: ICON_SEQ.fetch_add(1, Ordering::Relaxed),
        width: w,
        height: h,
        pbgra: black,
    })
}

unsafe fn icon_to_pbgra(hicon: HICON, size_hint: u32) -> Option<MediaArtwork> {
    let mut ii = ICONINFO::default();
    if unsafe { GetIconInfo(hicon, &mut ii) }.is_err() {
        return None;
    }
    let result = if !ii.hbmColor.is_invalid() {
        let mut bm = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                ii.hbmColor.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            )
        };
        if got > 0 && bm.bmWidth > 0 && bm.bmHeight > 0 && bm.bmWidth <= 256 && bm.bmHeight <= 256 {
            let w = bm.bmWidth as u32;
            let h = bm.bmHeight as u32;
            let hdc = unsafe { CreateCompatibleDC(None) };
            if !hdc.is_invalid() {
                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut pbgra = vec![0u8; (w * h * 4) as usize];
                let rows = unsafe {
                    GetDIBits(
                        hdc,
                        ii.hbmColor,
                        0,
                        h,
                        Some(pbgra.as_mut_ptr().cast()),
                        &mut bi,
                        DIB_RGB_COLORS,
                    )
                };
                let has_alpha = pbgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                if rows > 0 && !has_alpha && !ii.hbmMask.is_invalid() {
                    let mut mask = vec![0u8; (w * h * 4) as usize];
                    let m_rows = unsafe {
                        GetDIBits(
                            hdc,
                            ii.hbmMask,
                            0,
                            h,
                            Some(mask.as_mut_ptr().cast()),
                            &mut bi,
                            DIB_RGB_COLORS,
                        )
                    };
                    if m_rows > 0 {
                        for (px, mpx) in pbgra
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(mask.as_chunks::<4>().0.iter())
                        {
                            px[3] = if mpx[0] > 127 { 0 } else { 255 };
                        }
                    } else {
                        for px in pbgra.as_chunks_mut::<4>().0.iter_mut() {
                            px[3] = 255;
                        }
                    }
                }
                // Premultiply alpha for Direct2D `D2D1_ALPHA_MODE_PREMULTIPLIED`
                for px in pbgra.as_chunks_mut::<4>().0.iter_mut() {
                    let a = px[3] as u16;
                    if a == 0 {
                        px[0] = 0;
                        px[1] = 0;
                        px[2] = 0;
                    } else if a < 255 {
                        px[0] = ((px[0] as u16 * a) / 255) as u8;
                        px[1] = ((px[1] as u16 * a) / 255) as u8;
                        px[2] = ((px[2] as u16 * a) / 255) as u8;
                    }
                }
                let _ = unsafe { DeleteDC(hdc) };
                if rows > 0 && pbgra.as_chunks::<4>().0.iter().any(|px| px[3] > 0) {
                    Some(MediaArtwork {
                        id: ICON_SEQ.fetch_add(1, Ordering::Relaxed),
                        width: w,
                        height: h,
                        pbgra,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else if !ii.hbmMask.is_invalid() {
        unsafe { render_monochrome_icon_pbgra(hicon, ii.hbmMask, size_hint) }
    } else {
        None
    };

    if !ii.hbmColor.is_invalid() {
        let _ = unsafe { DeleteObject(ii.hbmColor.into()) };
    }
    if !ii.hbmMask.is_invalid() {
        let _ = unsafe { DeleteObject(ii.hbmMask.into()) };
    }
    result
}
