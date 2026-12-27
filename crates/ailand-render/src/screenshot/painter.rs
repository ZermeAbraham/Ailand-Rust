//! Direct2D painter for the 1:1 Screenshot Editor & floating Pin windows (zero `dc.PushLayer`).

use ailand_core::{ColorRgba, RectF, ShotCmd, ShotTool};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::D2dContext;

use super::{compute_toolbar_layout, ScreenshotViewState, ShotAction};

fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() },
        radiusX: rad,
        radiusY: rad,
    }
}

fn to_r(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

fn col(b: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { b.SetColor(&D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }); }
    b
}

#[allow(clippy::too_many_arguments)]
fn draw_txt(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    b: &ID2D1SolidColorBrush,
    c: ColorRgba,
    s: &str,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    r: RectF,
    center: bool,
) {
    scratch.clear();
    scratch.extend(s.encode_utf16());
    unsafe {
        let _ = fmt.SetTextAlignment(if center {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        dc.DrawText(
            scratch,
            fmt,
            &to_r(r),
            col(b, c),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn draw_cmd(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    b: &ID2D1SolidColorBrush,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    cmd: &ShotCmd,
) {
    unsafe {
        match cmd {
            ShotCmd::Pen { points, color, width } => {
                let c = ColorRgba::from_hex(*color, 0.98);
                for pair in points.windows(2) {
                    dc.DrawLine(
                        Vector2 { X: pair[0].0, Y: pair[0].1 },
                        Vector2 { X: pair[1].0, Y: pair[1].1 },
                        col(b, c),
                        *width,
                        None,
                    );
                }
            }
            ShotCmd::Highlight { points, color, width } => {
                let c = ColorRgba::from_hex(*color, 0.34);
                for pair in points.windows(2) {
                    dc.DrawLine(
                        Vector2 { X: pair[0].0, Y: pair[0].1 },
                        Vector2 { X: pair[1].0, Y: pair[1].1 },
                        col(b, c),
                        *width * 3.0,
                        None,
                    );
                }
            }
            ShotCmd::Rect { rect, color, width } => {
                dc.DrawRectangle(&to_r(*rect), col(b, ColorRgba::from_hex(*color, 0.96)), *width, None);
            }
            ShotCmd::Arrow { x0, y0, x1, y1, color, width } => {
                let c = ColorRgba::from_hex(*color, 0.98);
                dc.DrawLine(Vector2 { X: *x0, Y: *y0 }, Vector2 { X: *x1, Y: *y1 }, col(b, c), *width, None);
                let ang = (y1 - y0).atan2(x1 - x0);
                let len = (*width * 3.8).max(12.0);
                dc.DrawLine(
                    Vector2 { X: *x1, Y: *y1 },
                    Vector2 { X: x1 - len * (ang - 0.5).cos(), Y: y1 - len * (ang - 0.5).sin() },
                    col(b, c),
                    *width,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: *x1, Y: *y1 },
                    Vector2 { X: x1 - len * (ang + 0.5).cos(), Y: y1 - len * (ang + 0.5).sin() },
                    col(b, c),
                    *width,
                    None,
                );
            }
            ShotCmd::Blur { rect, block_size } => {
                // Visual mosaic preview without PushLayer
                let bs = (*block_size).max(8) as f32;
                let mut py = rect.y;
                let mut row = 0u32;
                while py < rect.bottom() {
                    let bh = bs.min(rect.bottom() - py);
                    let mut px = rect.x;
                    let mut col_i = 0u32;
                    while px < rect.right() {
                        let bw = bs.min(rect.right() - px);
                        let shade = if (row + col_i).is_multiple_of(2) { 0.42 } else { 0.58 };
                        dc.FillRectangle(
                            &to_r(RectF::new(px, py, bw, bh)),
                            col(b, ColorRgba::from_hex(0x1E222E, shade)),
                        );
                        px += bs;
                        col_i += 1;
                    }
                    py += bs;
                    row += 1;
                }
                dc.DrawRectangle(&to_r(*rect), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.35)), 1.0, None);
            }
            ShotCmd::Step { x, y, number, color, radius } => {
                let ell = D2D1_ELLIPSE { point: Vector2 { X: *x, Y: *y }, radiusX: *radius, radiusY: *radius };
                dc.FillEllipse(&ell, col(b, ColorRgba::from_hex(*color, 0.98)));
                dc.DrawEllipse(&ell, col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.95)), 1.4, None);
                draw_txt(
                    dc,
                    scratch,
                    b,
                    ColorRgba::new(1.0, 1.0, 1.0, 1.0),
                    &number.to_string(),
                    fmt,
                    RectF::new(x - radius, y - radius, radius * 2.0, radius * 2.0),
                    true,
                );
            }
            ShotCmd::Text { x, y, text, color, .. } => {
                draw_txt(
                    dc,
                    scratch,
                    b,
                    ColorRgba::from_hex(*color, 0.99),
                    text,
                    fmt,
                    RectF::new(*x, *y - 11.0, 380.0, 24.0),
                    false,
                );
            }
        }
    }
}

pub fn paint_screenshot_frame(d2d: &mut D2dContext, st: &ScreenshotViewState<'_>) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let scratch = &mut d2d.utf16_scratch;
    let f = &d2d.formats;
    let bg_bmp = d2d.artwork_cache.as_ref().map(|(_, bmp)| bmp);
    let dim = ColorRgba::new(0.0, 0.0, 0.0, 0.56);
    let accent = ColorRgba::from_hex(0xF45D8B, 1.0);
    let prim = ColorRgba::from_hex(0xF6F7FA, 0.98);
    let muted = ColorRgba::from_hex(0x9AA2B5, 0.85);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        if let Some(bmp) = bg_bmp {
            let dest = to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip));
            dc.DrawBitmap(bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        } else {
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.06, g: 0.07, b: 0.10, a: 1.0 }));
        }

        match st.selection {
            None => {
                dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip)), col(brush, dim));
                let hint_r = RectF::new(st.width_dip * 0.5 - 220.0, 28.0, 440.0, 34.0);
                dc.FillRoundedRectangle(&rr(hint_r, 17.0), col(brush, ColorRgba::from_hex(0x10131C, 0.88)));
                draw_txt(dc, scratch, brush, prim, "Arrastra para seleccionar área · Esc para cancelar", &f.chip, hint_r, true);
            }
            Some(sel) => {
                // 4 outer dim rects — ZERO PushLayer!
                dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, st.width_dip, sel.y)), col(brush, dim));
                dc.FillRectangle(&to_r(RectF::new(0.0, sel.bottom(), st.width_dip, (st.height_dip - sel.bottom()).max(0.0))), col(brush, dim));
                dc.FillRectangle(&to_r(RectF::new(0.0, sel.y, sel.x, sel.h)), col(brush, dim));
                dc.FillRectangle(&to_r(RectF::new(sel.right(), sel.y, (st.width_dip - sel.right()).max(0.0), sel.h)), col(brush, dim));
                dc.DrawRectangle(&to_r(sel), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.90)), 1.3, None);

                let dim_lbl = format!("{} × {}", sel.w.round() as i32, sel.h.round() as i32);
                let badge = RectF::new(sel.x, (sel.y - 24.0).max(4.0), 86.0, 20.0);
                dc.FillRoundedRectangle(&rr(badge, 6.0), col(brush, ColorRgba::from_hex(0x10131C, 0.88)));
                draw_txt(dc, scratch, brush, prim, &dim_lbl, &f.tiny, badge, true);

                for cmd in &st.editor.undo_stack {
                    draw_cmd(dc, scratch, brush, &f.label, cmd);
                }
                if let Some(ref active) = st.editor.active_cmd {
                    draw_cmd(dc, scratch, brush, &f.label, active);
                }
                if let Some((tx, ty, ref txt)) = st.editor.text_editing {
                    let preview = format!("{txt}▏");
                    draw_txt(dc, scratch, brush, ColorRgba::from_hex(st.editor.active_color_hex(), 1.0), &preview, &f.label, RectF::new(tx, ty - 11.0, 380.0, 24.0), false);
                }
                if let Some(cr) = st.editor.crop_rect {
                    dc.DrawRectangle(&to_r(cr), col(brush, ColorRgba::from_hex(0x38BDF8, 0.98)), 1.6, None);
                }

                if sel.w >= 12.0 && sel.h >= 12.0 {
                    let tb = compute_toolbar_layout(sel, st.width_dip, st.height_dip, st.editor);
                    dc.FillRoundedRectangle(&rr(tb.container, 12.0), col(brush, ColorRgba::from_hex(0x10131C, 0.94)));
                    dc.DrawRoundedRectangle(&rr(tb.container, 12.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.16)), 0.9, None);

                    for (act, lbl, r) in &tb.row1_tools {
                        let active = *act == ShotAction::Tool(st.editor.tool);
                        dc.FillRoundedRectangle(&rr(*r, 7.0), col(brush, if active { accent.with_alpha(0.36) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.06) }));
                        draw_txt(dc, scratch, brush, prim, lbl, &f.tiny, *r, true);
                    }
                    if let Some(ar) = tb.apply_crop {
                        dc.FillRoundedRectangle(&rr(ar, 7.0), col(brush, ColorRgba::from_hex(0x38BDF8, 0.36)));
                        draw_txt(dc, scratch, brush, prim, "Aplicar crop", &f.tiny, ar, true);
                    }
                    for (i, (_, lbl, r)) in tb.strokes.iter().enumerate() {
                        let active = i == st.editor.stroke_idx;
                        dc.FillRoundedRectangle(&rr(*r, 6.0), col(brush, if active { ColorRgba::new(1.0, 1.0, 1.0, 0.24) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.06) }));
                        draw_txt(dc, scratch, brush, prim, lbl, &f.tiny, *r, true);
                    }
                    for (i, (_, hex, r)) in tb.colors.iter().enumerate() {
                        let active = i == st.editor.color_idx;
                        let ell = D2D1_ELLIPSE { point: Vector2 { X: r.center_x(), Y: r.center_y() }, radiusX: 8.0, radiusY: 8.0 };
                        dc.FillEllipse(&ell, col(brush, ColorRgba::from_hex(*hex, 1.0)));
                        if active {
                            dc.DrawEllipse(&ell, col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.98)), 1.8, None);
                        }
                    }
                    for (act, lbl, r, enabled) in &tb.row2 {
                        let bg = match act {
                            ShotAction::Save => accent.with_alpha(0.38),
                            ShotAction::Ocr => ColorRgba::from_hex(0x38BDF8, 0.30),
                            ShotAction::Cancel => ColorRgba::from_hex(0xEF4444, 0.28),
                            _ => ColorRgba::new(1.0, 1.0, 1.0, if *enabled { 0.08 } else { 0.03 }),
                        };
                        dc.FillRoundedRectangle(&rr(*r, 7.0), col(brush, bg));
                        draw_txt(dc, scratch, brush, if *enabled { prim } else { muted }, lbl, &f.tiny, *r, true);
                    }
                    if !st.status.is_empty() && st.editor.tool != ShotTool::Select {
                        let sr = RectF::new(tb.container.x, (tb.container.bottom() + 4.0).min(st.height_dip - 22.0), tb.container.w, 18.0);
                        draw_txt(dc, scratch, brush, prim, st.status, &f.tiny, sr, true);
                    }
                }
            }
        }
        dc.EndDraw(None, None)
    }
}

pub fn paint_pin_frame(d2d: &mut D2dContext, w_dip: f32, h_dip: f32) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let bmp = d2d.artwork_cache.as_ref().map(|(_, b)| b);
    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        if let Some(b) = bmp {
            dc.DrawBitmap(b, Some(&to_r(RectF::new(0.0, 0.0, w_dip, h_dip))), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        } else {
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.08, g: 0.09, b: 0.12, a: 1.0 }));
        }
        dc.DrawRectangle(&to_r(RectF::new(0.5, 0.5, w_dip - 1.0, h_dip - 1.0)), col(brush, ColorRgba::from_hex(0xF45D8B, 0.85)), 1.4, None);
        dc.EndDraw(None, None)
    }
}
