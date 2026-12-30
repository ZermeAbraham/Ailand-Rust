//! Direct2D command painter for the 1:1 Screenshot Editor.
//! Matches `bake.rs` font/anchor/scale parity, uses `ID2D1PathGeometry` with round stroke
//! for `Pen`/`Highlight`, and renders real live pixelation for `Blur`.

use ailand_core::{ColorRgba, MediaArtwork, RectF, ShotCmd};
use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows_numerics::Vector2;

use crate::draw::{set_color as col, to_d2d_rect as to_r};

fn draw_polyline_geometry(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    stroke: &ID2D1StrokeStyle,
    b: &ID2D1SolidColorBrush,
    points: &[(f32, f32)],
    color: ColorRgba,
    width: f32,
) {
    if points.is_empty() {
        return;
    }
    if points.len() == 1 {
        let r = (width * 0.5).max(1.0);
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: points[0].0, Y: points[0].1 },
                    radiusX: r,
                    radiusY: r,
                },
                col(b, color),
            );
        }
        return;
    }
    let Ok(geom) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geom.Open() }) else {
        return;
    };
    unsafe {
        sink.BeginFigure(Vector2 { X: points[0].0, Y: points[0].1 }, D2D1_FIGURE_BEGIN_HOLLOW);
        for &(px, py) in &points[1..] {
            sink.AddLine(Vector2 { X: px, Y: py });
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            dc.DrawGeometry(&geom, col(b, color), width, Some(stroke));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_live_pixelation(
    dc: &ID2D1DeviceContext,
    b: &ID2D1SolidColorBrush,
    bg_art: Option<&MediaArtwork>,
    screen_w: f32,
    screen_h: f32,
    rect: RectF,
    block_size: u32,
) {
    let adaptive = ((rect.w.max(1.0) * rect.h.max(1.0)) / 256.0).sqrt();
    let bs = adaptive.max(block_size.max(8) as f32).clamp(8.0, 32.0);
    let sx = bg_art.map_or(1.0, |a| a.width as f32 / screen_w.max(1.0));
    let sy = bg_art.map_or(1.0, |a| a.height as f32 / screen_h.max(1.0));

    let mut py = rect.y;
    while py < rect.bottom() {
        let bh = bs.min(rect.bottom() - py);
        let mut px = rect.x;
        while px < rect.right() {
            let bw = bs.min(rect.right() - px);
            let cell_col = if let Some(art) = bg_art {
                sample_avg_rgb(art, px * sx, py * sy, bw * sx, bh * sy)
            } else {
                ColorRgba::from_hex(0x1E222E, 0.72)
            };
            unsafe {
                dc.FillRectangle(&to_r(RectF::new(px, py, bw, bh)), col(b, cell_col));
            }
            px += bs;
        }
        py += bs;
    }
    unsafe {
        dc.DrawRectangle(&to_r(rect), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.35)), 1.0, None);
    }
}

fn sample_avg_rgb(art: &MediaArtwork, x: f32, y: f32, w: f32, h: f32) -> ColorRgba {
    let aw = art.width as i32;
    let ah = art.height as i32;
    if aw <= 0 || ah <= 0 {
        return ColorRgba::from_hex(0x1E222E, 0.72);
    }
    let x0 = (x.floor() as i32).clamp(0, aw - 1);
    let y0 = (y.floor() as i32).clamp(0, ah - 1);
    let x1 = ((x + w).ceil() as i32).clamp(x0 + 1, aw);
    let y1 = ((y + h).ceil() as i32).clamp(y0 + 1, ah);
    let step_x = ((x1 - x0) / 4).max(1);
    let step_y = ((y1 - y0) / 4).max(1);
    let mut sb = 0u32;
    let mut sg = 0u32;
    let mut sr = 0u32;
    let mut cnt = 0u32;
    let mut sy = y0;
    while sy < y1 {
        let mut sx = x0;
        while sx < x1 {
            let off = ((sy as usize) * (aw as usize) + (sx as usize)) * 4;
            if off + 2 < art.pbgra.len() {
                sb += art.pbgra[off] as u32;
                sg += art.pbgra[off + 1] as u32;
                sr += art.pbgra[off + 2] as u32;
                cnt += 1;
            }
            sx += step_x;
        }
        sy += step_y;
    }
    if cnt == 0 {
        return ColorRgba::from_hex(0x1E222E, 0.72);
    }
    ColorRgba::new(
        sr as f32 / (cnt as f32 * 255.0),
        sg as f32 / (cnt as f32 * 255.0),
        sb as f32 / (cnt as f32 * 255.0),
        1.0,
    )
}

/// Renders `ShotCmd::Text` with exact 1:1 font, anchor (`left=x, top=y`), and shadow parity
/// against `bake.rs`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_shot_text(
    dc: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    b: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    text: &str,
    color: u32,
    size: f32,
    bound_w: f32,
    bound_h: f32,
) {
    if text.is_empty() {
        return;
    }
    let Ok(fmt) = (unsafe {
        dwrite.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size.clamp(10.0, 96.0),
            w!(""),
        )
    }) else {
        return;
    };
    scratch.clear();
    scratch.extend(text.encode_utf16());
    unsafe {
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let shadow_r = to_r(RectF::new(x + 1.0, y + 1.0, (bound_w - x - 1.0).max(16.0), (bound_h - y - 1.0).max(16.0)));
        let main_r = to_r(RectF::new(x, y, (bound_w - x).max(16.0), (bound_h - y).max(16.0)));
        dc.DrawText(
            scratch,
            &fmt,
            &shadow_r,
            col(b, ColorRgba::new(0.0, 0.0, 0.0, 0.72)),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        dc.DrawText(
            scratch,
            &fmt,
            &main_r,
            col(b, ColorRgba::from_hex(color, 1.0)),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_cmd(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    dwrite: &IDWriteFactory,
    stroke: &ID2D1StrokeStyle,
    scratch: &mut Vec<u16>,
    b: &ID2D1SolidColorBrush,
    bg_art: Option<&MediaArtwork>,
    screen_w: f32,
    screen_h: f32,
    cmd: &ShotCmd,
) {
    unsafe {
        match cmd {
            ShotCmd::Pen { points, color, width } => {
                draw_polyline_geometry(dc, factory, stroke, b, points, ColorRgba::from_hex(*color, 0.98), *width);
            }
            ShotCmd::Highlight { points, color, width } => {
                draw_polyline_geometry(dc, factory, stroke, b, points, ColorRgba::from_hex(*color, 0.34), *width * 3.0);
            }
            ShotCmd::Rect { rect, color, width } => {
                dc.DrawRectangle(&to_r(*rect), col(b, ColorRgba::from_hex(*color, 0.96)), *width, None);
            }
            ShotCmd::Arrow { x0, y0, x1, y1, color, width } => {
                let c = ColorRgba::from_hex(*color, 0.98);
                dc.DrawLine(Vector2 { X: *x0, Y: *y0 }, Vector2 { X: *x1, Y: *y1 }, col(b, c), *width, Some(stroke));
                let ang = (y1 - y0).atan2(x1 - x0);
                let len = (*width * 3.8).max(12.0);
                dc.DrawLine(Vector2 { X: *x1, Y: *y1 }, Vector2 { X: x1 - len * (ang - 0.5).cos(), Y: y1 - len * (ang - 0.5).sin() }, col(b, c), *width, Some(stroke));
                dc.DrawLine(Vector2 { X: *x1, Y: *y1 }, Vector2 { X: x1 - len * (ang + 0.5).cos(), Y: y1 - len * (ang + 0.5).sin() }, col(b, c), *width, Some(stroke));
            }
            ShotCmd::Blur { rect, block_size } => {
                draw_live_pixelation(dc, b, bg_art, screen_w, screen_h, *rect, *block_size);
            }
            ShotCmd::Step { x, y, number, color, radius } => {
                let ell = D2D1_ELLIPSE { point: Vector2 { X: *x, Y: *y }, radiusX: *radius, radiusY: *radius };
                dc.FillEllipse(&ell, col(b, ColorRgba::from_hex(*color, 0.98)));
                dc.DrawEllipse(&ell, col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.95)), 1.4, None);
                let font_sz = (radius * 1.15).clamp(11.0, 96.0);
                if let Ok(fmt) = dwrite.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_sz,
                    w!(""),
                ) {
                    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    scratch.clear();
                    scratch.extend(number.to_string().encode_utf16());
                    dc.DrawText(
                        scratch,
                        &fmt,
                        &to_r(RectF::new(x - radius, y - radius, radius * 2.0, radius * 2.0)),
                        col(b, ColorRgba::new(1.0, 1.0, 1.0, 1.0)),
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            ShotCmd::Text { x, y, text, color, size } => {
                draw_shot_text(dc, dwrite, scratch, b, *x, *y, text, *color, *size, screen_w, screen_h);
            }
        }
    }
}
