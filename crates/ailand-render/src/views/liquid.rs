//! Full-pill ferrofluid / liquid fill renderer using Direct2D geometry intersection.
//! Strictly ZERO `dc.PushLayer` calls: clips an organic vertical-meniscus wave shape
//! against the pill's rounded rectangle geometry.

use ailand_core::{ColorRgba, RectF};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush, D2D1_COMBINE_MODE_INTERSECT,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows_numerics::Vector2;

use super::{rounded_rect, set_color};

/// Paints a smooth liquid fill from the left edge of `pill` to `pill.x + pill.w * level`.
/// `energy` (`0.0..=1.0`) scales the organic meniscus slosh amplitude so static idle settles cleanly.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_pill_liquid_fill(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    pill_radius: f32,
    level: f32,
    phase: f32,
    energy: f32,
    color: ColorRgba,
    base_alpha: f32,
) {
    let clamped = level.clamp(0.0, 1.0);
    if clamped <= 0.006 || pill.w <= 8.0 || pill.h <= 6.0 {
        return;
    }

    let fill_x = pill.x + pill.w * clamped;
    let amp = if clamped > 0.03 && clamped < 0.98 {
        (2.2 + energy.clamp(0.0, 1.0) * 3.8).min(pill.w * 0.05)
    } else {
        0.0
    };
    let s1 = phase.sin() * amp;
    let s2 = (phase * 1.45 + 1.6).sin() * amp;
    let top_y = pill.y;
    let bot_y = pill.bottom();
    let mid_y = pill.center_y();
    let q1_y = top_y + pill.h * 0.28;
    let q3_y = top_y + pill.h * 0.72;

    let Ok(pill_geom) = (unsafe {
        factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
            rect: super::to_d2d_rect(pill),
            radiusX: pill_radius,
            radiusY: pill_radius,
        })
    }) else {
        return;
    };

    let Ok(wave_geom) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    if let Ok(sink) = unsafe { wave_geom.Open() } {
        unsafe {
            sink.BeginFigure(
                Vector2 { X: pill.x - 2.0, Y: top_y - 1.0 },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLine(Vector2 { X: fill_x + s1 * 0.55, Y: top_y - 1.0 });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: fill_x + s1, Y: q1_y },
                point2: Vector2 { X: fill_x - s2, Y: mid_y },
                point3: Vector2 { X: fill_x + s1 * 0.45, Y: mid_y },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: fill_x + s2, Y: q3_y },
                point2: Vector2 { X: fill_x - s1 * 0.65, Y: bot_y + 1.0 },
                point3: Vector2 { X: fill_x + s2 * 0.35, Y: bot_y + 1.0 },
            });
            sink.AddLine(Vector2 { X: pill.x - 2.0, Y: bot_y + 1.0 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
        }
    } else {
        return;
    }

    let Ok(clipped) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    if let Ok(sink) = unsafe { clipped.Open() } {
        let ok = unsafe {
            pill_geom
                .CombineWithGeometry(&wave_geom, D2D1_COMBINE_MODE_INTERSECT, None, 0.25, &sink)
                .is_ok()
        };
        unsafe {
            let _ = sink.Close();
        }
        if !ok {
            return;
        }
    } else {
        return;
    }

    unsafe {
        // Subtle translucent liquid body
        dc.FillGeometry(
            &clipped,
            set_color(brush, color.with_alpha((0.28 * base_alpha).clamp(0.0, 0.65))),
            None,
        );
        // Inner denser base sheen along the lower portion of the pill for glass depth
        let lower_rect = RectF::new(pill.x, pill.y + pill.h * 0.56, pill.w * clamped, pill.h * 0.44);
        let lr_rad = pill_radius.min(lower_rect.h * 0.5);
        dc.FillRoundedRectangle(
            &rounded_rect(lower_rect, lr_rad),
            set_color(brush, color.with_alpha((0.12 * base_alpha).clamp(0.0, 0.35))),
        );
    }

    // Specular meniscus highlight riding the liquid crest
    if amp > 0.3 {
        if let Ok(crest) = unsafe { factory.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { crest.Open() } {
                unsafe {
                    sink.BeginFigure(
                        Vector2 { X: fill_x + s1 * 0.45, Y: top_y + 3.0 },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: Vector2 { X: fill_x + s1, Y: q1_y },
                        point2: Vector2 { X: fill_x - s2, Y: mid_y },
                        point3: Vector2 { X: fill_x + s1 * 0.45, Y: mid_y },
                    });
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: Vector2 { X: fill_x + s2, Y: q3_y },
                        point2: Vector2 { X: fill_x - s1 * 0.65, Y: bot_y - 3.0 },
                        point3: Vector2 { X: fill_x + s2 * 0.35, Y: bot_y - 3.0 },
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    dc.DrawGeometry(
                        &crest,
                        set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.38 * base_alpha)),
                        1.4,
                        None,
                    );
                }
            }
        }
        // Tiny luminous droplet accent near top/center crest
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: (fill_x + s1 * 0.45).clamp(pill.x + 6.0, pill.right() - 6.0), Y: mid_y },
                    radiusX: 2.0,
                    radiusY: 2.0,
                },
                set_color(brush, color.with_alpha(0.72 * base_alpha)),
            );
        }
    }
}
