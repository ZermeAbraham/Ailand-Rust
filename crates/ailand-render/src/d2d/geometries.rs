//! Cached Direct2D `ID2D1PathGeometry` and `ID2D1StrokeStyle` vector assets.
//! Created once per `SharedGraphics` device — zero per-frame geometry allocation.

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory1, ID2D1PathGeometry, ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows_numerics::Vector2;

#[derive(Clone)]
pub(crate) struct VectorAssets {
    pub round_stroke: ID2D1StrokeStyle,
    pub play_tri: ID2D1PathGeometry,
    pub prev_tri: ID2D1PathGeometry,
    pub next_tri: ID2D1PathGeometry,
    pub moon_crescent: ID2D1PathGeometry,
}

impl VectorAssets {
    pub fn new(factory: &ID2D1Factory1) -> Result<Self> {
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let round_stroke: ID2D1StrokeStyle =
            unsafe { windows::Win32::Graphics::Direct2D::ID2D1Factory::CreateStrokeStyle(factory, &stroke_props, None)? };
        let play_tri = build_triangle(factory, [(-3.6, -5.6), (5.0, 0.0), (-3.6, 5.6)])?;
        let prev_tri = build_triangle(factory, [(3.4, -4.4), (-3.2, 0.0), (3.4, 4.4)])?;
        let next_tri = build_triangle(factory, [(-3.4, -4.4), (3.2, 0.0), (-3.4, 4.4)])?;
        let moon_crescent = build_moon_crescent(factory)?;
        Ok(Self {
            round_stroke,
            play_tri,
            prev_tri,
            next_tri,
            moon_crescent,
        })
    }
}

fn build_triangle(factory: &ID2D1Factory1, pts: [(f32, f32); 3]) -> Result<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    unsafe {
        sink.BeginFigure(Vector2 { X: pts[0].0, Y: pts[0].1 }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(Vector2 { X: pts[1].0, Y: pts[1].1 });
        sink.AddLine(Vector2 { X: pts[2].0, Y: pts[2].1 });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(geom.into())
}

/// Unit-radius crescent moon built from the exact intersection of outer circle
/// `O1=(0,0), R=0.62` and inner cutout circle `O2=(0.32,-0.20), r_in=0.52`.
fn build_moon_crescent(factory: &ID2D1Factory1) -> Result<ID2D1PathGeometry> {
    let r_out: f32 = 0.62;
    let r_in: f32 = 0.52;
    let dx: f32 = 0.32;
    let dy: f32 = -0.20;
    let d = dx.hypot(dy);
    let ux = dx / d;
    let uy = dy / d;
    let vx = -uy;
    let vy = ux;
    let a = (r_out * r_out - r_in * r_in + d * d) / (2.0 * d);
    let h = (r_out * r_out - a * a).max(0.0).sqrt();
    let mx = a * ux;
    let my = a * uy;
    let p_cw = Vector2 { X: mx + h * vx, Y: my + h * vy };
    let p_ccw = Vector2 { X: mx - h * vx, Y: my - h * vy };

    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    unsafe {
        sink.BeginFigure(p_cw, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p_ccw,
            size: D2D_SIZE_F { width: r_out, height: r_out },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_LARGE,
        });
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p_cw,
            size: D2D_SIZE_F { width: r_in, height: r_in },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(geom.into())
}
