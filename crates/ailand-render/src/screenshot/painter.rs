//! Direct2D painter for the 1:1 Screenshot Editor, window highlight, 11×11 magnifier /
//! `#RRGGBB` eyedropper, OCR mode, and floating Pin windows (zero `dc.PushLayer`).

use ailand_core::{ColorRgba, RectF, ShotCmd, ShotTool};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::D2dContext;
use crate::draw::{rounded_rect as rr, set_color as col, to_d2d_rect as to_r};

use super::{
    compute_preselect_bar, compute_toolbar_layout, MagnifierPatch, ScreenshotViewState, ShotAction,
};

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
    let align = if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING };
    let _ = crate::draw::draw_text(dc, scratch, b, c, false, s, fmt, r, align);
}

fn draw_outer_dim(dc: &ID2D1DeviceContext, b: &ID2D1SolidColorBrush, w: f32, h: f32, hole: RectF, dim: ColorRgba) {
    unsafe {
        dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, w, hole.y.max(0.0))), col(b, dim));
        dc.FillRectangle(&to_r(RectF::new(0.0, hole.bottom(), w, (h - hole.bottom()).max(0.0))), col(b, dim));
        dc.FillRectangle(&to_r(RectF::new(0.0, hole.y, hole.x.max(0.0), hole.h)), col(b, dim));
        dc.FillRectangle(&to_r(RectF::new(hole.right(), hole.y, (w - hole.right()).max(0.0), hole.h)), col(b, dim));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_magnifier(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    b: &ID2D1SolidColorBrush,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    mag: &MagnifierPatch,
    screen_w: f32,
    screen_h: f32,
    sel: Option<RectF>,
    accent: ColorRgba,
) {
    let cell = 8.0;
    let box_sz = 11.0 * cell;
    let panel_h = 24.0;
    let total_w = box_sz + 2.0;
    let total_h = box_sz + panel_h + 2.0;
    let (cx, cy) = mag.cursor_dip;
    let mut ox = cx + 20.0;
    let mut oy = cy + 20.0;
    if ox + total_w + 8.0 > screen_w { ox = cx - total_w - 20.0; }
    if oy + total_h + 8.0 > screen_h { oy = cy - total_h - 20.0; }
    ox = ox.max(6.0);
    oy = oy.max(6.0);

    let panel = RectF::new(ox, oy, total_w, total_h);
    unsafe {
        dc.FillRoundedRectangle(&rr(panel, 8.0), col(b, ColorRgba::from_hex(0x0B0D14, 0.94)));
        for row in 0..11usize {
            for col_i in 0..11usize {
                let rgb = mag.grid_rgb[row * 11 + col_i];
                let r = RectF::new(ox + 1.0 + col_i as f32 * cell, oy + 1.0 + row as f32 * cell, cell, cell);
                dc.FillRectangle(&to_r(r), col(b, ColorRgba::from_hex(rgb, 1.0)));
            }
        }
        let mid = RectF::new(ox + 1.0 + 5.0 * cell, oy + 1.0 + 5.0 * cell, cell, cell);
        dc.DrawRectangle(&to_r(mid), col(b, accent), 1.4, None);
        dc.DrawRoundedRectangle(&rr(panel, 8.0), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.30)), 1.0, None);

        let swatch = RectF::new(ox + 7.0, oy + box_sz + 7.0, 11.0, 11.0);
        dc.FillRoundedRectangle(&rr(swatch, 3.0), col(b, ColorRgba::from_hex(mag.center_rgb, 1.0)));
        dc.DrawRoundedRectangle(&rr(swatch, 3.0), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.45)), 0.8, None);
    }
    let info = match sel {
        Some(s) if s.w >= 4.0 && s.h >= 4.0 => format!("{}×{}", s.w.round() as i32, s.h.round() as i32),
        _ => mag.hex.clone(),
    };
    draw_txt(dc, scratch, b, ColorRgba::from_hex(0xFFFFFF, 0.98), &info, fmt, RectF::new(ox + 22.0, oy + box_sz + 1.0, total_w - 26.0, panel_h), false);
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
                    dc.DrawLine(Vector2 { X: pair[0].0, Y: pair[0].1 }, Vector2 { X: pair[1].0, Y: pair[1].1 }, col(b, c), *width, None);
                }
            }
            ShotCmd::Highlight { points, color, width } => {
                let c = ColorRgba::from_hex(*color, 0.34);
                for pair in points.windows(2) {
                    dc.DrawLine(Vector2 { X: pair[0].0, Y: pair[0].1 }, Vector2 { X: pair[1].0, Y: pair[1].1 }, col(b, c), *width * 3.0, None);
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
                dc.DrawLine(Vector2 { X: *x1, Y: *y1 }, Vector2 { X: x1 - len * (ang - 0.5).cos(), Y: y1 - len * (ang - 0.5).sin() }, col(b, c), *width, None);
                dc.DrawLine(Vector2 { X: *x1, Y: *y1 }, Vector2 { X: x1 - len * (ang + 0.5).cos(), Y: y1 - len * (ang + 0.5).sin() }, col(b, c), *width, None);
            }
            ShotCmd::Blur { rect, block_size } => {
                // Cap mosaic grid to <= ~144 rectangles so WARP stays silky smooth.
                let adaptive = ((rect.w.max(1.0) * rect.h.max(1.0)) / 144.0).sqrt();
                let bs = adaptive.max((*block_size).max(8) as f32).clamp(8.0, 28.0);
                let mut py = rect.y;
                let mut row = 0u32;
                while py < rect.bottom() {
                    let bh = bs.min(rect.bottom() - py);
                    let mut px = rect.x;
                    let mut col_i = 0u32;
                    while px < rect.right() {
                        let bw = bs.min(rect.right() - px);
                        let shade = if (row + col_i).is_multiple_of(2) { 0.42 } else { 0.58 };
                        dc.FillRectangle(&to_r(RectF::new(px, py, bw, bh)), col(b, ColorRgba::from_hex(0x1E222E, shade)));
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
                draw_txt(dc, scratch, b, ColorRgba::new(1.0, 1.0, 1.0, 1.0), &number.to_string(), fmt, RectF::new(x - radius, y - radius, radius * 2.0, radius * 2.0), true);
            }
            ShotCmd::Text { x, y, text, color, .. } => {
                draw_txt(dc, scratch, b, ColorRgba::from_hex(*color, 0.99), text, fmt, RectF::new(*x, *y - 11.0, 380.0, 24.0), false);
            }
        }
    }
}

pub fn paint_screenshot_frame(d2d: &mut D2dContext, st: &ScreenshotViewState<'_>) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let scratch = &mut d2d.utf16_scratch;
    let f = &d2d.formats;
    let bg_bmp = d2d.artwork_cache.as_ref().map(|cb| &cb.bmp);
    let dim = ColorRgba::new(0.0, 0.0, 0.0, 0.54);
    let accent = if st.ocr_mode { ColorRgba::from_hex(0x38BDF8, 1.0) } else { ColorRgba::from_hex(0xF45D8B, 1.0) };
    let prim = ColorRgba::from_hex(0xF6F7FA, 0.98);
    let muted = ColorRgba::from_hex(0x9AA2B5, 0.85);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        match st.selection {
            None => {
                if let Some(bmp) = bg_bmp {
                    dc.DrawBitmap(bmp, Some(&to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip))), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                } else {
                    dc.Clear(Some(&D2D1_COLOR_F { r: 0.06, g: 0.07, b: 0.10, a: 1.0 }));
                }
                if st.is_active_monitor {
                    // Subtle active-monitor border + dim so moving cursor immediately shows target screen.
                    if let Some(win_r) = st.hovered_window {
                        draw_outer_dim(dc, brush, st.width_dip, st.height_dip, win_r, dim.with_alpha(0.38));
                        dc.DrawRectangle(&to_r(win_r), col(brush, accent.with_alpha(0.65)), 1.6, None);
                    } else {
                        dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip)), col(brush, dim.with_alpha(0.28)));
                    }
                    let frame = RectF::new(1.5, 1.5, st.width_dip - 3.0, st.height_dip - 3.0);
                    dc.DrawRectangle(&to_r(frame), col(brush, accent), 3.0, None);

                    let bar = compute_preselect_bar(st.width_dip, st.ocr_mode, st.monitor_idx, st.monitor_count);
                    dc.FillRoundedRectangle(&rr(bar.container, 18.0), col(brush, ColorRgba::from_hex(0x0D111A, 0.92)));
                    dc.DrawRoundedRectangle(&rr(bar.container, 18.0), col(brush, accent.with_alpha(0.55)), 1.1, None);
                    for (act, lbl, r) in &bar.buttons {
                        let bg = match act {
                            ShotAction::ToggleOcrMode if st.ocr_mode => ColorRgba::from_hex(0x38BDF8, 0.36),
                            ShotAction::Cancel => ColorRgba::from_hex(0xEF4444, 0.25),
                            ShotAction::PickColor => accent.with_alpha(0.24),
                            _ => ColorRgba::new(1.0, 1.0, 1.0, 0.09),
                        };
                        dc.FillRoundedRectangle(&rr(*r, 11.0), col(brush, bg));
                        draw_txt(dc, scratch, brush, prim, lbl, &f.tiny, *r, true);
                    }
                    let hint = if st.ocr_mode {
                        "MODO OCR: clic captura esta pantalla para texto · Arrastra región · T volver · Esc cerrar"
                    } else {
                        "Clic: capturar esta pantalla · Shift+Clic: ventana · Arrastra: región · C: #HEX"
                    };
                    let hr = RectF::new(st.width_dip * 0.5 - 290.0, bar.container.bottom() + 6.0, 580.0, 20.0);
                    draw_txt(dc, scratch, brush, prim, hint, &f.tiny, hr, true);
                    if let Some(mag) = st.magnifier {
                        draw_magnifier(dc, scratch, brush, &f.tiny, mag, st.width_dip, st.height_dip, None, accent);
                    }
                } else {
                    // Inactive monitor gently dimmed; moving cursor onto it activates it instantly!
                    dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip)), col(brush, dim.with_alpha(0.58)));
                }
            }
            Some(sel) => {
                let zoom = st.editor.zoom.clamp(1.0, 4.0);
                let (pan_x, pan_y) = st.editor.pan;
                let has_xform = (zoom - 1.0).abs() > 0.001 || pan_x.abs() > 0.1 || pan_y.abs() > 0.1;
                dc.Clear(Some(&D2D1_COLOR_F { r: 0.04, g: 0.05, b: 0.07, a: 1.0 }));
                if has_xform {
                    let m = Matrix3x2 { M11: zoom, M12: 0.0, M21: 0.0, M22: zoom, M31: pan_x, M32: pan_y };
                    dc.SetTransform(&m);
                }
                if let Some(bmp) = bg_bmp {
                    dc.DrawBitmap(bmp, Some(&to_r(RectF::new(0.0, 0.0, st.width_dip, st.height_dip))), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                }
                draw_outer_dim(dc, brush, st.width_dip, st.height_dip, sel, dim);
                dc.DrawRectangle(&to_r(sel), col(brush, if st.ocr_mode { accent } else { ColorRgba::new(1.0, 1.0, 1.0, 0.90) }), 1.4 / zoom, None);
                for cmd in &st.editor.undo_stack { draw_cmd(dc, scratch, brush, &f.label, cmd); }
                if let Some(ref active) = st.editor.active_cmd { draw_cmd(dc, scratch, brush, &f.label, active); }
                if let Some((tx, ty, ref txt)) = st.editor.text_editing {
                    draw_txt(dc, scratch, brush, ColorRgba::from_hex(st.editor.active_color_hex(), 1.0), &format!("{txt}▏"), &f.label, RectF::new(tx, ty - 11.0, 380.0, 24.0), false);
                }
                if let Some(cr) = st.editor.crop_rect {
                    dc.DrawRectangle(&to_r(cr), col(brush, ColorRgba::from_hex(0x38BDF8, 0.98)), 1.6 / zoom, None);
                }
                if has_xform {
                    dc.SetTransform(&Matrix3x2::identity());
                }
                let dim_lbl = format!("{} × {}", sel.w.round() as i32, sel.h.round() as i32);
                let badge_x = (sel.x * zoom + pan_x).clamp(4.0, (st.width_dip - 92.0).max(4.0));
                let badge_y = (sel.y * zoom + pan_y - 24.0).clamp(4.0, (st.height_dip - 26.0).max(4.0));
                let badge = RectF::new(badge_x, badge_y, 86.0, 20.0);
                dc.FillRoundedRectangle(&rr(badge, 6.0), col(brush, ColorRgba::from_hex(0x10131C, 0.88)));
                draw_txt(dc, scratch, brush, prim, &dim_lbl, &f.tiny, badge, true);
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
                        if active { dc.DrawEllipse(&ell, col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.98)), 1.8, None); }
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
                if let Some(mag) = st.magnifier {
                    if sel.w < 12.0 || st.editor.active_cmd.is_some() {
                        draw_magnifier(dc, scratch, brush, &f.tiny, mag, st.width_dip, st.height_dip, Some(sel), accent);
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
    let bmp = d2d.artwork_cache.as_ref().map(|cb| &cb.bmp);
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
