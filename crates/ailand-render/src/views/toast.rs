//! Ephemeral toast notification renderer.

use ailand_core::{ColorRgba, IslandModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows_numerics::Vector2;

use super::{draw_text, rounded_rect, set_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_toast(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let Some(toast) = model.toast.as_ref() else {
        return Ok(());
    };
    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 12.0, radiusY: 12.0 },
            set_color(brush, accent_col.with_alpha(0.24 * alpha)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 5.0, radiusY: 5.0 },
            set_color(brush, accent_col.with_alpha(alpha)),
        );
    }
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary.with_alpha(theme.text_primary.a * alpha),
        translucent,
        &toast.title,
        &formats.toast_title,
        RectF::new(pill.x + 48.0, pill.y + 7.0, pill.w - 68.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_secondary.with_alpha(theme.text_secondary.a * alpha),
        translucent,
        &toast.subtitle,
        &formats.toast_sub,
        RectF::new(pill.x + 48.0, pill.y + 25.0, pill.w - 68.0, 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let bar_w = (pill.w - 48.0) * toast.progress();
    if bar_w > 2.0 {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(pill.x + 24.0, pill.bottom() - 4.5, bar_w, 2.2), 1.1),
                set_color(brush, accent_col.with_alpha(alpha)),
            );
        }
    }
    Ok(())
}
