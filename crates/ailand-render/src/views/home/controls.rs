//! Minimalist Home media transport buttons.

use ailand_core::{ColorRgba, ExpandedAction, RectF};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::Vector2;

use crate::draw::{rounded_rect, set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_minimal_media_btn(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    kind: ExpandedAction,
    is_playing: bool,
    hovered: bool,
    alpha: f32,
) {
    let is_play = kind == ExpandedAction::MediaPlayPause;
    if is_play {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: rect.center_x(), Y: rect.center_y() },
                    radiusX: rect.w * 0.5,
                    radiusY: rect.h * 0.5,
                },
                set_color(
                    brush,
                    ColorRgba::new(1.0, 1.0, 1.0, if hovered { 0.92 * alpha } else { 0.98 * alpha }),
                ),
            );
        }
    } else if hovered {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: rect.center_x(), Y: rect.center_y() },
                    radiusX: rect.w * 0.5,
                    radiusY: rect.h * 0.5,
                },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha)),
            );
        }
    }
    let fg = if is_play {
        set_color(brush, ColorRgba::new(0.05, 0.05, 0.07, alpha))
    } else {
        set_color(brush, ColorRgba::new(0.96, 0.97, 0.99, 0.94 * alpha))
    };
    let cx = rect.center_x();
    let cy = rect.center_y();
    unsafe {
        match kind {
            ExpandedAction::MediaPlayPause if is_playing => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 4.4, cy - 5.4, 2.8, 10.8), 1.0), fg);
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 1.6, cy - 5.4, 2.8, 10.8), 1.0), fg);
            }
            ExpandedAction::MediaPlayPause => {
                for k in 0..5 {
                    let t = k as f32 / 4.0;
                    let h = 11.2 * (1.0 - t * 0.80);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 3.6 + t * 7.2, cy - h * 0.5, 2.0, h)), fg);
                }
            }
            ExpandedAction::MediaPrev => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 5.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx + 3.0 - t * 5.2, cy - h * 0.5, 1.8, h)), fg);
                }
            }
            ExpandedAction::MediaNext => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 3.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 4.8 + t * 5.2, cy - h * 0.5, 1.8, h)), fg);
                }
            }
            _ => {}
        }
    }
}
