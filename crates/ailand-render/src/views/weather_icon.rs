//! Shared vector weather icons used by `compact`, `home`, and `weather`.

use ailand_core::{ColorRgba, RectF, WeatherIcon};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::Vector2;

use super::{rounded_rect, set_color};

pub(super) fn paint_weather_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    icon: WeatherIcon,
    alpha: f32,
) {
    let sun_col = ColorRgba::from_hex(0xFBBF24, alpha);
    let moon_col = ColorRgba::from_hex(0xC7D2FE, alpha);
    let cloud_col = ColorRgba::from_hex(0xE2E8F0, 0.92 * alpha);
    let rain_col = ColorRgba::from_hex(0x38BDF8, 0.95 * alpha);

    match icon {
        WeatherIcon::Sun => {
            let b = set_color(brush, sun_col);
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r * 0.46,
                        radiusY: r * 0.46,
                    },
                    b,
                );
                for k in 0..8 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                    dc.DrawLine(
                        Vector2 { X: cx + ang.cos() * r * 0.65, Y: cy + ang.sin() * r * 0.65 },
                        Vector2 { X: cx + ang.cos() * r * 0.94, Y: cy + ang.sin() * r * 0.94 },
                        b,
                        (r * 0.14).max(1.1),
                        None,
                    );
                }
            }
        }
        WeatherIcon::Moon => unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r * 0.62,
                    radiusY: r * 0.62,
                },
                set_color(brush, moon_col),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx + r * 0.28, Y: cy - r * 0.18 },
                    radiusX: r * 0.48,
                    radiusY: r * 0.48,
                },
                set_color(brush, ColorRgba::new(0.05, 0.06, 0.10, 0.88 * alpha)),
            );
        },
        WeatherIcon::Partly => {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - r * 0.28, Y: cy - r * 0.22 },
                        radiusX: r * 0.36,
                        radiusY: r * 0.36,
                    },
                    set_color(brush, sun_col),
                );
            }
            paint_cloud_puff(dc, brush, cx + r * 0.10, cy + r * 0.16, r * 0.72, cloud_col);
        }
        WeatherIcon::Cloud => paint_cloud_puff(dc, brush, cx, cy + r * 0.08, r * 0.85, cloud_col),
        WeatherIcon::Rain => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.08, r * 0.78, cloud_col);
            let rb = set_color(brush, rain_col);
            for dx in [-0.32f32, 0.0, 0.32] {
                let x = cx + dx * r;
                unsafe {
                    dc.DrawLine(
                        Vector2 { X: x, Y: cy + r * 0.38 },
                        Vector2 { X: x - r * 0.12, Y: cy + r * 0.76 },
                        rb,
                        (r * 0.13).max(1.1),
                        None,
                    );
                }
            }
        }
        WeatherIcon::Storm => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.10, r * 0.78, cloud_col);
            let bolt = set_color(brush, sun_col);
            unsafe {
                dc.DrawLine(
                    Vector2 { X: cx + r * 0.08, Y: cy + r * 0.26 },
                    Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 },
                    Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 },
                    Vector2 { X: cx - r * 0.10, Y: cy + r * 0.88 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
            }
        }
    }
}

fn paint_cloud_puff(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(cx - r * 0.72, cy - r * 0.12, r * 1.44, r * 0.56), r * 0.28),
            b,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx - r * 0.22, Y: cy - r * 0.14 },
                radiusX: r * 0.40,
                radiusY: r * 0.36,
            },
            b,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx + r * 0.26, Y: cy - r * 0.04 },
                radiusX: r * 0.30,
                radiusY: r * 0.28,
            },
            b,
        );
    }
}
