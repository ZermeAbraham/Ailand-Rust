//! Discreet Direct2D badge for universal Live Activities and Express countdown timers
//! rendered inside `IslandState::Compact` (idle) and micro-dot in `IslandState::Peek`.
//! Zero `dc.PushLayer` calls and zero animation timers between 1-second ticks.

use ailand_core::{ColorRgba, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;
use crate::draw::{draw_text, rounded_rect, set_color};

/// Paints the active Express Timer or Live Activity inside the left side of the compact idle pill.
/// Returns `true` if a badge was painted.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_live_badge(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    badge: RectF,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
) -> Result<bool> {
    if let Some(ref timer) = model.express_timer {
        let col = ColorRgba::from_hex(0xF59E0B, 1.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(badge, 10.5),
                set_color(brush, col.with_alpha(0.14 * alpha)),
            );
            // Tiny clock icon
            let cx = badge.x + 10.0;
            let cy = badge.center_y() - 0.5;
            dc.DrawEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.2, radiusY: 4.2 },
                set_color(brush, col.with_alpha(0.92 * alpha)),
                1.2,
                None,
            );
            dc.DrawLine(
                Vector2 { X: cx, Y: cy },
                Vector2 { X: cx, Y: cy - 2.3 },
                set_color(brush, col.with_alpha(0.92 * alpha)),
                1.1,
                None,
            );
            dc.DrawLine(
                Vector2 { X: cx, Y: cy },
                Vector2 { X: cx + 2.0, Y: cy },
                set_color(brush, col.with_alpha(0.92 * alpha)),
                1.1,
                None,
            );
        }
        let time_str = timer.formatted();
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.98, 1.0, 0.96 * alpha),
            translucent,
            &time_str,
            &formats.tiny,
            RectF::new(badge.x + 17.5, badge.y, 40.0, badge.h - 2.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.98, 1.0, 0.72 * alpha),
            translucent,
            &timer.label,
            &formats.tiny,
            RectF::new(badge.x + 56.0, badge.y, (badge.w - 62.0).max(20.0), badge.h - 2.0),
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        let bw = ((badge.w - 14.0) * timer.progress()).max(0.0);
        if bw > 1.5 {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(badge.x + 7.0, badge.bottom() - 2.6, bw, 1.8), 0.9),
                    set_color(brush, col.with_alpha(0.88 * alpha)),
                );
            }
        }
        return Ok(true);
    }

    if let Some(ref act) = model.live_activity {
        let col = ColorRgba::from_hex(0x38BDF8, 1.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(badge, 10.5),
                set_color(brush, col.with_alpha(0.14 * alpha)),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: badge.x + 9.0, Y: badge.center_y() - 0.5 },
                    radiusX: 2.7,
                    radiusY: 2.7,
                },
                set_color(brush, col.with_alpha(0.96 * alpha)),
            );
        }
        let short = act.short_title();
        let right_reserve = if act.progress.is_some() { 32.0 } else { 6.0 };
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.98, 1.0, 0.94 * alpha),
            translucent,
            &short,
            &formats.tiny,
            RectF::new(badge.x + 15.0, badge.y, (badge.w - 15.0 - right_reserve).max(24.0), badge.h - 2.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if let Some(pct) = act.progress {
            let pct_s = format!("{pct}%");
            draw_text(
                dc,
                scratch,
                brush,
                col.with_alpha(0.95 * alpha),
                translucent,
                &pct_s,
                &formats.tiny,
                RectF::new(badge.right() - 32.0, badge.y, 26.0, badge.h - 2.0),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let bw = ((badge.w - 14.0) * (pct.min(100) as f32 / 100.0)).max(0.0);
            if bw > 1.5 {
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(RectF::new(badge.x + 7.0, badge.bottom() - 2.6, bw, 1.8), 0.9),
                        set_color(brush, col.with_alpha(0.90 * alpha)),
                    );
                }
            }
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
