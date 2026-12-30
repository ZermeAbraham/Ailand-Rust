//! Crisp offscreen Direct2D/DirectWrite rasterization of `ShotCmd::Text` and `ShotCmd::Step`
//! digits directly into exported PBGRA buffers (zero dependencies, runs only on export).

use ailand_core::ShotCmd;
use windows::core::{w, Interface};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapCacheOnLoad, WICBitmapLockRead, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

fn d2d_rgb(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

/// Rasterizes vector `ShotCmd::Text` and `ShotCmd::Step` numeric labels into `pbgra`.
/// Expects coordinates inside `cmds` to already be in destination pixel space.
pub fn bake_text_and_steps_into_pbgra(w_px: u32, h_px: u32, pbgra: &mut [u8], cmds: &[ShotCmd]) {
    let has_labels = cmds
        .iter()
        .any(|c| matches!(c, ShotCmd::Text { .. } | ShotCmd::Step { .. }));
    if !has_labels || w_px == 0 || h_px == 0 {
        return;
    }
    let Some(stride) = w_px.checked_mul(4) else {
        return;
    };
    let Some(expected) = stride.checked_mul(h_px) else {
        return;
    };
    if pbgra.len() < expected as usize {
        return;
    }

    unsafe {
        let Ok(wic): Result<IWICImagingFactory, _> =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        let Ok(wic_bmp) = wic.CreateBitmapFromMemory(
            w_px,
            h_px,
            &GUID_WICPixelFormat32bppPBGRA,
            stride,
            pbgra,
        ) else {
            return;
        };
        let Ok(d2d_factory): Result<ID2D1Factory, _> =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
        else {
            return;
        };
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            ..Default::default()
        };
        let Ok(rt) = d2d_factory.CreateWicBitmapRenderTarget(&wic_bmp, &rt_props) else {
            return;
        };
        let Ok(dwrite): Result<IDWriteFactory, _> =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
        else {
            return;
        };
        let Ok(brush) = rt.CreateSolidColorBrush(&d2d_rgb(0xFFFFFF), None) else {
            return;
        };

        rt.BeginDraw();
        for cmd in cmds {
            match cmd {
                ShotCmd::Step {
                    x,
                    y,
                    number,
                    radius,
                    ..
                } => {
                    let font_sz = (radius * 1.15).clamp(11.0, 48.0);
                    if let Ok(fmt) = dwrite.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        DWRITE_FONT_WEIGHT_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        font_sz,
                        w!("es-ES"),
                    ) {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let num_w: Vec<u16> = number.to_string().encode_utf16().collect();
                        brush.SetColor(&d2d_rgb(0xFFFFFF));
                        let rect = D2D_RECT_F {
                            left: x - radius,
                            top: y - radius,
                            right: x + radius,
                            bottom: y + radius,
                        };
                        rt.DrawText(
                            &num_w,
                            &fmt,
                            &rect,
                            &brush,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                ShotCmd::Text {
                    x,
                    y,
                    text,
                    color,
                    size,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    if let Ok(fmt) = dwrite.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size.clamp(10.0, 96.0),
                        w!("es-ES"),
                    ) {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let wide: Vec<u16> = text.encode_utf16().collect();
                        let rect = D2D_RECT_F {
                            left: *x,
                            top: *y,
                            right: w_px as f32,
                            bottom: h_px as f32,
                        };
                        let shadow_rect = D2D_RECT_F {
                            left: x + 1.0,
                            top: y + 1.0,
                            right: w_px as f32,
                            bottom: h_px as f32,
                        };
                        brush.SetColor(&D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.72,
                        });
                        rt.DrawText(
                            &wide,
                            &fmt,
                            &shadow_rect,
                            &brush,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                        );
                        brush.SetColor(&d2d_rgb(*color));
                        rt.DrawText(
                            &wide,
                            &fmt,
                            &rect,
                            &brush,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                _ => {}
            }
        }
        let _ = rt.EndDraw(None, None);

        // Copy rasterized pixels back from WIC bitmap into caller's slice.
        let lock_rect = WICRect {
            X: 0,
            Y: 0,
            Width: w_px as i32,
            Height: h_px as i32,
        };
        if let Ok(lock) = wic_bmp.Lock(&lock_rect, WICBitmapLockRead.0 as u32) {
            let mut size = 0u32;
            let mut ptr_out: *mut u8 = std::ptr::null_mut();
            if lock.GetDataPointer(&mut size, &mut ptr_out).is_ok() && !ptr_out.is_null() {
                let copy_n = (size as usize).min(pbgra.len());
                std::ptr::copy_nonoverlapping(ptr_out, pbgra.as_mut_ptr(), copy_n);
            }
        }
        let _ = wic.cast::<windows::core::IUnknown>();
        let _ = WICBitmapCacheOnLoad;
    }
}
