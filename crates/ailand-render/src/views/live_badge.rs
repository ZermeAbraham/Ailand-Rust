//! Full-pill ferrofluid liquid views for Express countdown timers and universal Live Activities
//! inside `IslandState::Compact`, plus micro-dot indicator in `IslandState::Peek`.
//! Zero `dc.PushLayer` calls and strictly 0 FPS in static idle.

use ailand_core::{ColorRgba, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;
use crate::draw::{draw_text, set_color};
use super::liquid::paint_pill_liquid_fill;

/// Paints an Express Timer or Live Activity filling 100% of the compact pill with organic liquid.
/// Returns `true` if a full-pill live view was painted.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_full_live(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    right_reserve: f32,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
) -> Result<bool> {
    if let Some(ref timer) = model.express_timer {
        let col = if timer.paused {
            ColorRgba::from_hex(0x94A3B8, 1.0)
        } else {
            ColorRgba::from_hex(0xF59E0B, 1.0)
        };
        paint_pill_liquid_fill(
            dc,
            factory,
            brush,
            pill,
            pill_radius,
            timer.progress(),
            model.liquid_phase,
            if timer.paused { 0.0 } else { model.liquid_energy },
            col,
            alpha,
        );
        let cx = pill.x + 17.0;
        let cy = pill.center_y();
        unsafe {
            dc.DrawEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 5.2, radiusY: 5.2 },
                set_color(brush, col.with_alpha(0.95 * alpha)),
                1.35,
                None,
            );
            if timer.paused {
                dc.DrawLine(
                    Vector2 { X: cx - 1.6, Y: cy - 2.2 },
                    Vector2 { X: cx - 1.6, Y: cy + 2.2 },
                    set_color(brush, col.with_alpha(0.95 * alpha)),
                    1.3,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + 1.6, Y: cy - 2.2 },
                    Vector2 { X: cx + 1.6, Y: cy + 2.2 },
                    set_color(brush, col.with_alpha(0.95 * alpha)),
                    1.3,
                    None,
                );
            } else {
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy },
                    Vector2 { X: cx, Y: cy - 2.8 },
                    set_color(brush, col.with_alpha(0.95 * alpha)),
                    1.2,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy },
                    Vector2 { X: cx + 2.3, Y: cy },
                    set_color(brush, col.with_alpha(0.95 * alpha)),
                    1.2,
                    None,
                );
            }
        }
        let time_str = timer.formatted();
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.99, 0.99, 1.0, 0.98 * alpha),
            translucent,
            &time_str,
            &formats.clock,
            RectF::new(pill.x + 29.0, pill.y, 68.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let label_text = if timer.paused { "En pausa" } else { timer.label.as_str() };
        let lx = pill.x + 92.0;
        let lw = (pill.right() - 14.0 - right_reserve - lx).max(24.0);
        draw_text(
            dc,
            scratch,
            brush,
            if timer.paused {
                ColorRgba::new(0.88, 0.90, 0.94, 0.78 * alpha)
            } else {
                ColorRgba::new(0.99, 0.96, 0.88, 0.84 * alpha)
            },
            translucent,
            label_text,
            &formats.label,
            RectF::new(lx, pill.y, lw, pill.h),
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        return Ok(true);
    }

    if let Some(ref act) = model.live_activity {
        let col = ColorRgba::from_hex(0x38BDF8, 1.0);
        let ratio = act.progress_ratio().unwrap_or(0.35);
        paint_pill_liquid_fill(
            dc,
            factory,
            brush,
            pill,
            pill_radius,
            ratio,
            model.liquid_phase,
            model.liquid_energy,
            col,
            alpha,
        );
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: pill.x + 15.0, Y: pill.center_y() },
                    radiusX: 5.2,
                    radiusY: 5.2,
                },
                set_color(brush, col.with_alpha(0.26 * alpha)),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: pill.x + 15.0, Y: pill.center_y() },
                    radiusX: 2.8,
                    radiusY: 2.8,
                },
                set_color(brush, col.with_alpha(0.98 * alpha)),
            );
        }
        let short = act.short_title();
        let pct_reserve = if act.progress.is_some() { 42.0 } else { 8.0 };
        let tx = pill.x + 26.0;
        let tw = (pill.right() - 10.0 - right_reserve - pct_reserve - tx).max(32.0);
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.99, 1.0, 0.96 * alpha),
            translucent,
            &short,
            &formats.label,
            RectF::new(tx, pill.y, tw, pill.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if let Some(pct) = act.progress {
            let pct_s = format!("{pct}%");
            draw_text(
                dc,
                scratch,
                brush,
                col.with_alpha(0.98 * alpha),
                translucent,
                &pct_s,
                &formats.label,
                RectF::new(pill.right() - 48.0 - right_reserve, pill.y, 38.0, pill.h),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
        }
        return Ok(true);
    }

    Ok(false)
}

/// Static micro-dot on the left side of the OLED Peek filament when a timer or activity runs.
pub(super) fn paint_peek_live_dot(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    is_timer: bool,
    alpha: f32,
) {
    let col = ColorRgba::from_hex(if is_timer { 0xF59E0B } else { 0x38BDF8 }, alpha.clamp(0.0, 1.0));
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: 4.5, radiusY: 4.5 },
            set_color(brush, col.with_alpha(col.a * 0.28)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: 2.3, radiusY: 2.3 },
            set_color(brush, col),
        );
    }
}
