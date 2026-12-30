//! Zero-`PushLayer` drag-over glow overlay and radial drop-burst ripple for Shelf.

use ailand_core::{ColorRgba, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_BRUSH_PROPERTIES, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER;
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::BrushCache;

use super::shelf::paint_upload_arrow;
use super::{draw_text, rounded_rect, set_color, to_d2d_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_drag_overlay(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    pos_dip: Option<(f32, f32)>,
) -> Result<()> {
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(pill, radius),
            set_color(brush, ColorRgba::new(0.02, 0.03, 0.06, 0.66)),
        );
    }
    let (sx, sy) = pos_dip.unwrap_or((pill.center_x(), pill.center_y()));
    brushes.fill_soft_spot(
        dc,
        pill,
        radius,
        sx.clamp(pill.x, pill.right()),
        sy.clamp(pill.y, pill.bottom()),
        (pill.w * 0.42).max(60.0),
        (pill.h * 0.72).max(50.0),
        accent,
        0.52,
    )?;
    unsafe {
        dc.DrawRoundedRectangle(
            &rounded_rect(pill, radius),
            set_color(brush, accent.with_alpha(0.75)),
            1.4,
            None,
        );
    }
    paint_upload_arrow(
        dc,
        brush,
        pill.center_x(),
        pill.center_y() - (if pill.h > 80.0 { 12.0 } else { 2.0 }),
        ColorRgba::new(1.0, 1.0, 1.0, 0.94),
    );
    if pill.h > 80.0 {
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.98, 1.0, 0.96),
            true,
            "Suelta para añadir al Estante",
            &formats.clock,
            RectF::new(pill.x + 20.0, pill.center_y() + 10.0, pill.w - 40.0, 24.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

pub(super) fn paint_drop_burst(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    progress: f32,
    origin_dip: Option<(f32, f32)>,
) -> Result<()> {
    let t = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let fade = (1.0 - t).max(0.0);
    let (ox, oy) = origin_dip.unwrap_or((pill.center_x(), pill.center_y()));
    let ring_r = (14.0 + pill.w.max(pill.h) * 0.62 * ease).max(16.0);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(accent.with_alpha(0.24 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.72, color: to_d2d_color(accent.with_alpha(0.05 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.86, color: to_d2d_color(accent.with_alpha(0.68 * fade)) },
        D2D1_GRADIENT_STOP {
            position: 0.94,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.45 * fade)),
        },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(accent.with_alpha(0.0)) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: ox, Y: oy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: ring_r,
        radiusY: ring_r,
    };
    let b_props = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&b_props), &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}
