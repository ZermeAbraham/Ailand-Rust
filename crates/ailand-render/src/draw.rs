//! Shared Direct2D draw primitives used across island views, Settings, and Screenshot editor.
//! ZERO `dc.PushLayer` calls anywhere.

use ailand_core::{ColorRgba, RectF};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1BitmapBrush, ID2D1DeviceContext, ID2D1SolidColorBrush,
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_EXTEND_MODE_CLAMP, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT,
};
use windows_numerics::Matrix3x2;

#[inline]
pub(crate) fn to_d2d_color(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[inline]
pub(crate) fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

#[inline]
pub(crate) fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
pub(crate) fn set_color(brush: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe {
        brush.SetColor(&to_d2d_color(c));
    }
    brush
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    color: ColorRgba,
    translucent_shadow: bool,
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<()> {
    scratch.clear();
    scratch.extend(text.encode_utf16());
    unsafe {
        let _ = format.SetTextAlignment(align);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        if translucent_shadow {
            let shadow_rect = RectF::new(rect.x, rect.y + 0.75, rect.w, rect.h);
            dc.DrawText(
                scratch,
                format,
                &to_d2d_rect(shadow_rect),
                set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.36 * color.a)),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        dc.DrawText(
            scratch,
            format,
            &to_d2d_rect(rect),
            set_color(brush, color),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

/// Fills a rounded rect using an already-cached `ID2D1BitmapBrush` (zero per-frame COM creation).
pub(crate) fn paint_rounded_bitmap_cached(
    dc: &ID2D1DeviceContext,
    bitmap: &ID2D1Bitmap1,
    bbrush: &ID2D1BitmapBrush,
    dest: RectF,
    radius: f32,
    opacity: f32,
) {
    let sz = unsafe { bitmap.GetSize() };
    if sz.width < 1.0 || sz.height < 1.0 || opacity <= 0.004 {
        return;
    }
    let transform = Matrix3x2 {
        M11: dest.w / sz.width,
        M12: 0.0,
        M21: 0.0,
        M22: dest.h / sz.height,
        M31: dest.x,
        M32: dest.y,
    };
    unsafe {
        bbrush.SetOpacity(opacity.clamp(0.0, 1.0));
        bbrush.SetTransform(&transform);
        dc.FillRoundedRectangle(&rounded_rect(dest, radius), bbrush);
    }
}

/// Fills a rounded rect using an `ID2D1Bitmap1` (fallback for game cover cache).
pub(crate) fn paint_rounded_bitmap(
    dc: &ID2D1DeviceContext,
    bitmap: &ID2D1Bitmap1,
    dest: RectF,
    radius: f32,
    opacity: f32,
) -> Result<()> {
    let sz = unsafe { bitmap.GetSize() };
    if sz.width < 1.0 || sz.height < 1.0 || opacity <= 0.004 {
        return Ok(());
    }
    let transform = Matrix3x2 {
        M11: dest.w / sz.width,
        M12: 0.0,
        M21: 0.0,
        M22: dest.h / sz.height,
        M31: dest.x,
        M32: dest.y,
    };
    let bb_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    let b_props = D2D1_BRUSH_PROPERTIES {
        opacity: opacity.clamp(0.0, 1.0),
        transform,
    };
    let base_bmp: ID2D1Bitmap = bitmap.cast()?;
    let brush = unsafe { dc.CreateBitmapBrush(&base_bmp, Some(&bb_props), Some(&b_props))? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(dest, radius), &brush);
    }
    Ok(())
}
