//! Minimized Orb mode renderer (extended with album art & reactive aura in Phase B).

use ailand_core::{ColorRgba, RectF};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::Vector2;

use super::set_color;

pub(super) fn paint_orb(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    accent_col: ColorRgba,
    hover: f32,
) {
    let center = Vector2 { X: pill.center_x(), Y: pill.center_y() };
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 11.5 + hover * 1.2,
                radiusY: 11.5 + hover * 1.2,
            },
            set_color(brush, accent_col.with_alpha(0.40 + hover * 0.28)),
            1.8,
            None,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 5.0 + hover * 1.0,
                radiusY: 5.0 + hover * 1.0,
            },
            set_color(brush, accent_col),
        );
    }
}
