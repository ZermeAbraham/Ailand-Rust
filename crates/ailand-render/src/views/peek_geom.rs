//! Direct2D Bézier path builders for the OLED filament and ferrofluid liquid neck.

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory1, ID2D1PathGeometry, D2D1_QUADRATIC_BEZIER_SEGMENT,
};
use windows_numerics::Vector2;

pub(super) fn build_hourglass_neck(
    factory: &ID2D1Factory1,
    cx_top: f32,
    cx_bot: f32,
    y: f32,
    pill_w: f32,
    break_dist: f32,
    closed: bool,
) -> Option<ID2D1PathGeometry> {
    let p = (y / break_dist).clamp(0.0, 1.0);
    let top_hw = 30.0 * (1.0 - p * 0.42);
    let bot_hw = (pill_w * 0.34).min(34.0 * (1.0 - p * 0.32));
    let waist_hw = ((1.0 - p.powf(1.35)) * 19.0).max(0.4);
    let cx_mid = (cx_top + cx_bot) * 0.5;
    let mid_y = y * 0.48;
    let attach_y = y + 4.0;

    let geom = unsafe { factory.CreatePathGeometry().ok()? };
    let sink = unsafe { geom.Open().ok()? };
    unsafe {
        if closed {
            sink.BeginFigure(Vector2 { X: cx_top - top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_top - top_hw * 0.55, Y: mid_y * 0.5 },
                point2: Vector2 { X: cx_mid - waist_hw, Y: mid_y * 0.75 },
                point3: Vector2 { X: cx_mid - waist_hw, Y: mid_y },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid - waist_hw, Y: mid_y + (attach_y - mid_y) * 0.45 },
                point2: Vector2 { X: cx_bot - bot_hw * 0.75, Y: attach_y - 2.0 },
                point3: Vector2 { X: cx_bot - bot_hw, Y: attach_y },
            });
            sink.AddLine(Vector2 { X: cx_bot + bot_hw, Y: attach_y });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_bot + bot_hw * 0.75, Y: attach_y - 2.0 },
                point2: Vector2 { X: cx_mid + waist_hw, Y: mid_y + (attach_y - mid_y) * 0.45 },
                point3: Vector2 { X: cx_mid + waist_hw, Y: mid_y },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid + waist_hw, Y: mid_y * 0.75 },
                point2: Vector2 { X: cx_top + top_hw * 0.55, Y: mid_y * 0.5 },
                point3: Vector2 { X: cx_top + top_hw, Y: 0.0 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        } else {
            sink.BeginFigure(Vector2 { X: cx_top - top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_top - top_hw * 0.55, Y: mid_y * 0.5 },
                point2: Vector2 { X: cx_mid - waist_hw, Y: mid_y * 0.75 },
                point3: Vector2 { X: cx_mid - waist_hw, Y: mid_y },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid - waist_hw, Y: mid_y + (attach_y - mid_y) * 0.45 },
                point2: Vector2 { X: cx_bot - bot_hw * 0.75, Y: attach_y - 2.0 },
                point3: Vector2 { X: cx_bot - bot_hw, Y: attach_y },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);

            sink.BeginFigure(Vector2 { X: cx_top + top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_top + top_hw * 0.55, Y: mid_y * 0.5 },
                point2: Vector2 { X: cx_mid + waist_hw, Y: mid_y * 0.75 },
                point3: Vector2 { X: cx_mid + waist_hw, Y: mid_y },
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid + waist_hw, Y: mid_y + (attach_y - mid_y) * 0.45 },
                point2: Vector2 { X: cx_bot + bot_hw * 0.75, Y: attach_y - 2.0 },
                point3: Vector2 { X: cx_bot + bot_hw, Y: attach_y },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        let _ = sink.Close();
    }
    Some(geom.into())
}

pub(super) fn build_retract_neck(
    factory: &ID2D1Factory1,
    cx_top: f32,
    cx_bot: f32,
    y: f32,
    pill_w: f32,
    mag_dist: f32,
    closed: bool,
) -> Option<ID2D1PathGeometry> {
    let p = 1.0 - (y / mag_dist).clamp(0.0, 1.0);
    let top_hw = 26.0 * p + 6.0;
    let bot_hw = (pill_w * 0.35).min(24.0);
    let waist_hw = (p * 16.0).max(1.0);
    let cx_mid = (cx_top + cx_bot) * 0.5;
    let mid_y = y * 0.5;
    let attach_y = y + 4.0;

    let geom = unsafe { factory.CreatePathGeometry().ok()? };
    let sink = unsafe { geom.Open().ok()? };
    unsafe {
        if closed {
            sink.BeginFigure(Vector2 { X: cx_top - top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid - waist_hw, Y: mid_y },
                point2: Vector2 { X: cx_bot - bot_hw, Y: attach_y },
            });
            sink.AddLine(Vector2 { X: cx_bot + bot_hw, Y: attach_y });
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid + waist_hw, Y: mid_y },
                point2: Vector2 { X: cx_top + top_hw, Y: 0.0 },
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        } else {
            sink.BeginFigure(Vector2 { X: cx_top - top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid - waist_hw, Y: mid_y },
                point2: Vector2 { X: cx_bot - bot_hw, Y: attach_y },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);

            sink.BeginFigure(Vector2 { X: cx_top + top_hw, Y: 0.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { X: cx_mid + waist_hw, Y: mid_y },
                point2: Vector2 { X: cx_bot + bot_hw, Y: attach_y },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        let _ = sink.Close();
    }
    Some(geom.into())
}

pub(super) fn build_droplet(
    factory: &ID2D1Factory1,
    cx: f32,
    half_w: f32,
    bulge: f32,
) -> Option<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry().ok()? };
    let sink = unsafe { geom.Open().ok()? };
    unsafe {
        sink.BeginFigure(Vector2 { X: cx - half_w, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 { X: cx - half_w * 0.45, Y: 0.0 },
            point2: Vector2 { X: cx - half_w * 0.35, Y: bulge },
            point3: Vector2 { X: cx, Y: bulge },
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: Vector2 { X: cx + half_w * 0.35, Y: bulge },
            point2: Vector2 { X: cx + half_w * 0.45, Y: 0.0 },
            point3: Vector2 { X: cx + half_w, Y: 0.0 },
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
    }
    Some(geom.into())
}

pub(super) fn build_filament_curve(
    factory: &ID2D1Factory1,
    cx: f32,
    half_w: f32,
    droop: f32,
) -> Option<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry().ok()? };
    let sink = unsafe { geom.Open().ok()? };
    unsafe {
        sink.BeginFigure(Vector2 { X: cx - half_w, Y: 1.5 }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
            point1: Vector2 { X: cx, Y: 1.5 + droop * 1.3 },
            point2: Vector2 { X: cx + half_w, Y: 1.5 },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
    }
    Some(geom.into())
}
