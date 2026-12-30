//! DIB (`BI_RGB` & `BI_BITFIELDS` 32bpp masks) <-> PNG WIC codec with whole-image alpha check
//! and exact `IStream::Stat().cbSize` bounds.

use std::path::Path;
use std::ptr;

use windows::core::Interface;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, STATFLAG_NONAME, STATSTG};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

pub const MAX_IMAGE_DIM: u32 = 1280;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

#[inline]
fn extract_channel(px: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    if max_val == 0 {
        return 0;
    }
    let v = (px & mask) >> shift;
    ((v as u64 * 255 + (max_val as u64 / 2)) / max_val as u64).min(255) as u8
}

/// Decodes a Windows `CF_DIB` / `CF_DIBV5` buffer (24/32bpp `BI_RGB` or `BI_BITFIELDS`)
/// into top-down 32bpp BGRA with whole-image alpha detection.
pub fn decode_dib_to_bgra(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height_raw = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bpp = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);

    if width <= 0 || height_raw == 0 || width > 8192 || height_raw.unsigned_abs() > 8192 {
        return None;
    }
    let w = width as usize;
    let h = height_raw.unsigned_abs() as usize;
    let top_down = height_raw < 0;

    let mut mask_offset = header_size;
    let (mut r_mask, mut g_mask, mut b_mask, mut a_mask) = (0x00FF_0000u32, 0x0000_FF00u32, 0x0000_00FFu32, 0xFF00_0000u32);
    if compression == BI_BITFIELDS {
        let m_base = if header_size == 40 {
            mask_offset = mask_offset.checked_add(12)?;
            40
        } else {
            40
        };
        if dib.len() >= m_base + 12 {
            r_mask = u32::from_le_bytes(dib[m_base..m_base + 4].try_into().ok()?);
            g_mask = u32::from_le_bytes(dib[m_base + 4..m_base + 8].try_into().ok()?);
            b_mask = u32::from_le_bytes(dib[m_base + 8..m_base + 12].try_into().ok()?);
            if header_size >= 56 && dib.len() >= m_base + 16 {
                a_mask = u32::from_le_bytes(dib[m_base + 12..m_base + 16].try_into().ok()?);
            } else {
                a_mask = 0;
            }
        }
    }

    let palette_bytes = (colors_used as usize).checked_mul(4)?;
    let pixel_offset = mask_offset.checked_add(palette_bytes)?;
    if pixel_offset >= dib.len() {
        return None;
    }
    let pixels = &dib[pixel_offset..];
    let mut out = vec![0u8; w.checked_mul(h)?.checked_mul(4)?];

    match bpp {
        32 if compression == BI_RGB || compression == BI_BITFIELDS => {
            let stride = w * 4;
            if pixels.len() < stride * h {
                return None;
            }
            let standard_bgra = compression == BI_RGB
                || (r_mask == 0x00FF_0000 && g_mask == 0x0000_FF00 && b_mask == 0x0000_00FF);
            if standard_bgra {
                for y in 0..h {
                    let src_y = if top_down { y } else { h - 1 - y };
                    let src_row = &pixels[src_y * stride..(src_y + 1) * stride];
                    out[y * stride..(y + 1) * stride].copy_from_slice(src_row);
                }
                // Check alpha across the ENTIRE image so partially transparent rows stay accurate.
                let any_alpha = out.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                if !any_alpha || (compression == BI_BITFIELDS && a_mask == 0) {
                    for px in out.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
            } else {
                let mut any_alpha = false;
                for y in 0..h {
                    let src_y = if top_down { y } else { h - 1 - y };
                    let src_row = &pixels[src_y * stride..(src_y + 1) * stride];
                    let dst_row = &mut out[y * stride..(y + 1) * stride];
                    for x in 0..w {
                        let px = u32::from_le_bytes([
                            src_row[x * 4], src_row[x * 4 + 1], src_row[x * 4 + 2], src_row[x * 4 + 3],
                        ]);
                        let a = if a_mask != 0 { extract_channel(px, a_mask) } else { 255 };
                        if a != 0 { any_alpha = true; }
                        dst_row[x * 4] = extract_channel(px, b_mask);
                        dst_row[x * 4 + 1] = extract_channel(px, g_mask);
                        dst_row[x * 4 + 2] = extract_channel(px, r_mask);
                        dst_row[x * 4 + 3] = a;
                    }
                }
                if !any_alpha {
                    for px in out.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
            }
            Some((w as u32, h as u32, out))
        }
        24 if compression == BI_RGB => {
            let stride = (w * 3 + 3) & !3;
            if pixels.len() < stride * h {
                return None;
            }
            for y in 0..h {
                let src_y = if top_down { y } else { h - 1 - y };
                let src_row = &pixels[src_y * stride..src_y * stride + w * 3];
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    dst_row[x * 4] = src_row[x * 3];
                    dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                    dst_row[x * 4 + 2] = src_row[x * 3 + 2];
                    dst_row[x * 4 + 3] = 255;
                }
            }
            Some((w as u32, h as u32, out))
        }
        _ => None,
    }
}

pub(super) fn maybe_downscale_bgra(w: u32, h: u32, bgra: Vec<u8>, max_dim: u32) -> (u32, u32, Vec<u8>) {
    let max_side = w.max(h);
    if max_side <= max_dim || w == 0 || h == 0 {
        return (w, h, bgra);
    }
    let scale = max_dim as f32 / max_side as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let Some(out_len) = (nw as usize).checked_mul(nh as usize).and_then(|px| px.checked_mul(4)) else {
        return (w, h, bgra);
    };
    let mut out = vec![0u8; out_len];
    for y in 0..nh {
        let sy = ((y as u64 * h as u64) / nh as u64).min(h as u64 - 1) as usize;
        for x in 0..nw {
            let sx = ((x as u64 * w as u64) / nw as u64).min(w as u64 - 1) as usize;
            let si = (sy * w as usize + sx) * 4;
            let di = (y as usize * nw as usize + x as usize) * 4;
            out[di..di + 4].copy_from_slice(&bgra[si..si + 4]);
        }
    }
    (nw, nh, out)
}

/// Encodes top-down 32bpp BGRA pixels to PNG bytes using WIC, honoring exact `IStream::Stat().cbSize`.
pub fn encode_bgra_to_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let stride = width.checked_mul(4)?;
    if width == 0 || height == 0 || bgra.len() < needed {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, ptr::null()).ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame.WritePixels(height, stride, bgra).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let mut stat = STATSTG::default();
        let exact_len = stream
            .Stat(&mut stat, STATFLAG_NONAME)
            .ok()
            .map(|_| stat.cbSize as usize);

        let hmem = GetHGlobalFromStream(&stream).ok()?;
        let alloc_size = GlobalSize(hmem);
        let size = exact_len.unwrap_or(alloc_size).min(alloc_size);
        if size == 0 {
            return None;
        }
        let locked = GlobalLock(hmem);
        if locked.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(locked.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(hmem);
        Some(out)
    }
}

pub(super) fn decode_png_to_dib(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wic_stream = factory.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&wic_stream, ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let (dw, dh) = if w.max(h) > MAX_IMAGE_DIM {
            let s = MAX_IMAGE_DIM as f32 / w.max(h) as f32;
            (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1))
        } else {
            (w, h)
        };
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, dw, dh, WICBitmapInterpolationModeFant).ok()?;
        let src: IWICBitmapSource = scaler.cast().ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let stride_u32 = dw.checked_mul(4)?;
        let stride = stride_u32 as usize;
        let total_len = stride.checked_mul(dh as usize)?;
        let mut top_down = vec![0u8; total_len];
        conv.CopyPixels(ptr::null(), stride_u32, &mut top_down).ok()?;

        let img_bytes = top_down.len();
        let mut dib = Vec::with_capacity(40 + img_bytes);
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(dw as i32).to_le_bytes());
        dib.extend_from_slice(&(dh as i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&BI_RGB.to_le_bytes());
        dib.extend_from_slice(&(img_bytes as u32).to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        for y in (0..dh as usize).rev() {
            dib.extend_from_slice(&top_down[y * stride..(y + 1) * stride]);
        }
        Some(dib)
    }
}

pub fn dib_to_png_bytes(dib: &[u8]) -> Option<Vec<u8>> {
    let (w, h, bgra) = decode_dib_to_bgra(dib)?;
    let (dw, dh, scaled) = maybe_downscale_bgra(w, h, bgra, MAX_IMAGE_DIM);
    encode_bgra_to_png(dw, dh, &scaled)
}
