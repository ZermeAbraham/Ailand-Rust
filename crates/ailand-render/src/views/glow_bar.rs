//! Premium glowing horizontal track bar with luminous orb tip.
//! Strictly ZERO `dc.PushLayer` calls and zero path geometry allocations.

use ailand_core::{ColorRgba, RectF};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::Vector2;

use super::{rounded_rect, set_color};

/// Paints a sleek pill track with a glowing filled bar and a luminous white orb knob.
/// `pulse` (`0.0..=1.0`) softly expands the knob aura during active changes and settles to `0.0`.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_glow_track_bar(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    track: RectF,
    level: f32,
    color: ColorRgba,
    pulse: f32,
    alpha: f32,
    show_knob: bool,
) {
    let clamped = level.clamp(0.0, 1.0);
    let r = track.h * 0.5;
    let p = pulse.clamp(0.0, 1.0);

    unsafe {
        // Dark translucent recessed background track
        dc.FillRoundedRectangle(
            &rounded_rect(track, r),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha)),
        );
    }

    let fill_w = (track.w * clamped).max(if clamped > 0.002 { track.h } else { 0.0 });
    if fill_w > 0.5 {
        let fill_rect = RectF::new(track.x, track.y, fill_w.min(track.w), track.h);
        let glow_pad = 1.6 + p * 0.9;
        let glow_rect = RectF::new(
            fill_rect.x - glow_pad * 0.4,
            fill_rect.y - glow_pad,
            fill_rect.w + glow_pad * 0.8,
            fill_rect.h + glow_pad * 2.0,
        );
        unsafe {
            // Soft outer colored bloom hugging the filled bar
            dc.FillRoundedRectangle(
                &rounded_rect(glow_rect, r + glow_pad),
                set_color(brush, color.with_alpha((0.24 + p * 0.12) * alpha)),
            );
            // Primary vivid accent bar
            dc.FillRoundedRectangle(
                &rounded_rect(fill_rect, r),
                set_color(brush, color.with_alpha(0.96 * alpha)),
            );
            // Subtle glossy top highlight inside the filled bar
            if fill_rect.h >= 4.0 && fill_rect.w > r * 2.0 {
                let sheen = RectF::new(
                    fill_rect.x + 2.0,
                    fill_rect.y + 1.0,
                    (fill_rect.w - 4.0).max(2.0),
                    (fill_rect.h * 0.34).max(1.2),
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(sheen, sheen.h * 0.5),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.28 * alpha)),
                );
            }
        }
    }

    if show_knob {
        let cx = (track.x + track.w * clamped).clamp(track.x + r, track.right() - r);
        let cy = track.center_y();
        let outer_r = (track.h * 1.9 + p * 3.0).clamp(9.0, 15.0);
        let mid_r = (track.h * 1.15 + p * 1.5).clamp(5.8, 9.5);
        let core_r = (track.h * 0.70 + p * 0.5).clamp(3.2, 5.2);
        let aura_col = if clamped <= 0.004 {
            color.with_alpha((0.18 + p * 0.10) * alpha)
        } else {
            color.with_alpha((0.26 + p * 0.14) * alpha)
        };
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: outer_r, radiusY: outer_r },
                set_color(brush, aura_col),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: mid_r, radiusY: mid_r },
                set_color(brush, ColorRgba::new(1.0, 0.94, 0.96, (0.38 + p * 0.16) * alpha)),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: core_r, radiusY: core_r },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.99 * alpha)),
            );
        }
    }
}
