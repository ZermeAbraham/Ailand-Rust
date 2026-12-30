//! Minimalist Home media transport buttons using smooth `ID2D1PathGeometry` triangles.

use ailand_core::{ColorRgba, ExpandedAction, RectF};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::VectorAssets;
use crate::draw::{rounded_rect, set_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_minimal_media_btn(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    vectors: &VectorAssets,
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
    let xlate = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: cx, M32: cy };
    unsafe {
        match kind {
            ExpandedAction::MediaPlayPause if is_playing => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 4.4, cy - 5.4, 2.8, 10.8), 1.0), fg);
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 1.6, cy - 5.4, 2.8, 10.8), 1.0), fg);
            }
            ExpandedAction::MediaPlayPause => {
                let xform = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: cx + 0.6, M32: cy };
                dc.SetTransform(&xform);
                dc.FillGeometry(&vectors.play_tri, fg, None);
                dc.SetTransform(&Matrix3x2::identity());
            }
            ExpandedAction::MediaPrev => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 5.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                dc.SetTransform(&xlate);
                dc.FillGeometry(&vectors.prev_tri, fg, None);
                dc.SetTransform(&Matrix3x2::identity());
            }
            ExpandedAction::MediaNext => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 3.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                dc.SetTransform(&xlate);
                dc.FillGeometry(&vectors.next_tri, fg, None);
                dc.SetTransform(&Matrix3x2::identity());
            }
            _ => {}
        }
    }
}
