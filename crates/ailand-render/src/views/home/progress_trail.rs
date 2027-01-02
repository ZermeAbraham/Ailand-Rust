//! ColorOS-style luminous progress bar adapted for Ailand's cached Direct2D context:
//! inactive pill track + 6-stop asymmetric Gaussian radial glow + knobless pastel->white pill.
//! 0 per-frame allocations, 0 `dc.PushLayer` calls, 3 draw calls per frame.

use ailand_core::{ColorRgba, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows_numerics::Vector2;

use crate::d2d::BrushCache;
use crate::draw::{rounded_rect, set_color};

/// Converts any accent color to a soft pastel RGB (`S ∈ [0.45, 0.70]`, `L ∈ [0.65, 0.78]`).
fn pastel_accent_rgb(c: ColorRgba) -> (f32, f32, f32) {
    let (r, g, b) = (c.r.clamp(0.0, 1.0), c.g.clamp(0.0, 1.0), c.b.clamp(0.0, 1.0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) * 0.5;
    let (h, s) = if d <= 1e-5 {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
        let h = if (max - r).abs() <= 1e-5 {
            ((g - b) / d).rem_euclid(6.0)
        } else if (max - g).abs() <= 1e-5 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h / 6.0, s)
    };
    let s = s.clamp(0.45, 0.70);
    let l = l.clamp(0.65, 0.78);
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 { p + (q - p) * 6.0 * t }
        else if t < 0.5 { q }
        else if t < 2.0 / 3.0 { p + (q - p) * (2.0 / 3.0 - t) * 6.0 }
        else { p }
    };
    (hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

/// Paints the Home media seek bar using the 3-draw-call ColorOS design.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_coloros_seek_bar(
    dc: &ID2D1DeviceContext,
    solid_brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    seek_bar: RectF,
    prog: f32,
    accent_col: ColorRgba,
    hovered: bool,
    eco_mode: bool,
    alpha: f32,
) -> Result<()> {
    let p = prog.clamp(0.0, 1.0);
    let x = seek_bar.x;
    let width = seek_bar.w;
    let height = if hovered { 5.2 } else { 4.6 };
    let radius = height * 0.5;
    let center_y = seek_bar.y + 2.8;
    let top = center_y - radius;

    // 1. Pista inactiva
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(x, top, width, height), radius),
            set_color(solid_brush, ColorRgba::new(1.0, 1.0, 1.0, 0.16 * alpha)),
        );
    }

    let active_w = width * p;
    if active_w <= 0.5 {
        return Ok(());
    }

    let accent_rgb = pastel_accent_rgb(accent_col);
    let tip_x = x + active_w;

    // 2. Halo neblinoso asimétrico (un solo FillEllipse descentrado)
    let tail_len = (active_w * 0.85).clamp(20.0, 110.0);
    let right_bleed = (tail_len * 0.18).clamp(8.0, 18.0);
    let rx = (tail_len + right_bleed) * 0.5;
    let ry = (height * 4.4).clamp(18.0, 26.0);
    let cx = tip_x + right_bleed - rx;

    let origin_x = tip_x - radius;
    let offset_x = (origin_x - cx).clamp(-rx * 0.75, rx * 0.75);
    let glow_alpha = (active_w / 28.0).clamp(0.0, 1.0) * alpha * if eco_mode { 0.65 } else { 1.0 };

    let glow_brush = brushes.get_or_create_coloros_glow_brush(
        dc,
        accent_rgb,
        Vector2 { X: cx, Y: center_y },
        rx,
        ry,
        Vector2 { X: offset_x, Y: 0.0 },
        glow_alpha,
    )?;
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: center_y },
                radiusX: rx,
                radiusY: ry,
            },
            glow_brush,
        );
    }

    // 3. Barra activa tipo píldora (sin punto/thumb)
    let fill_w = active_w.max(height).min(width);
    let fill_brush = brushes.get_or_create_coloros_fill_brush(
        dc,
        accent_rgb,
        x,
        x + fill_w,
        center_y,
        alpha,
    )?;
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(x, top, fill_w, height), radius),
            fill_brush,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb_to_sl(r: f32, g: f32, b: f32) -> (f32, f32) {
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        let s = if d <= 1e-5 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5) };
        (s, l)
    }

    #[test]
    fn pastel_accent_clamps_saturation_and_lightness() {
        for sample in [
            ColorRgba::new(0.05, 0.05, 0.05, 1.0), // dark neutral
            ColorRgba::new(1.0, 0.0, 0.0, 1.0),    // vivid pure red
            ColorRgba::new(0.2, 0.9, 0.95, 1.0),   // bright cyan
            ColorRgba::new(0.95, 0.95, 0.95, 1.0), // near white
        ] {
            let (r, g, b) = pastel_accent_rgb(sample);
            let (s, l) = rgb_to_sl(r, g, b);
            assert!((0.44..=0.71).contains(&s), "s={s} for {sample:?}");
            assert!((0.64..=0.79).contains(&l), "l={l} for {sample:?}");
        }
    }
}
