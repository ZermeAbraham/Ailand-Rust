//! Zero-`PushLayer` Direct2D overlay painter for screenshot selection, lightweight annotations,
//! and quick action bar (`Rect`, `Flecha`, `Resaltar`, `OCR`, `Estante`, `Copiar`, `Guardar`).

use ailand_core::{ColorRgba, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows_numerics::Vector2;

use crate::d2d::D2dContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotTool {
    Select,
    Rect,
    Arrow,
    Highlight,
}

#[derive(Debug, Clone, Copy)]
pub struct ShotAnnotation {
    pub tool: ShotTool,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotAction {
    Tool(ShotTool),
    Ocr,
    ToShelf,
    Copy,
    Save,
    Cancel,
}

pub struct ScreenshotViewState<'a> {
    pub width_dip: f32,
    pub height_dip: f32,
    pub selection: Option<RectF>,
    pub tool: ShotTool,
    pub annotations: &'a [ShotAnnotation],
    pub active_ann: Option<ShotAnnotation>,
}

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

pub fn toolbar_buttons(sel: RectF, screen_w: f32, screen_h: f32) -> [(ShotAction, &'static str, RectF); 8] {
    let items: [(ShotAction, &str, f32); 8] = [
        (ShotAction::Tool(ShotTool::Rect), "Rect", 46.0),
        (ShotAction::Tool(ShotTool::Arrow), "Flecha", 54.0),
        (ShotAction::Tool(ShotTool::Highlight), "Resaltar", 60.0),
        (ShotAction::Ocr, "OCR", 44.0),
        (ShotAction::ToShelf, "Estante", 56.0),
        (ShotAction::Copy, "Copiar", 54.0),
        (ShotAction::Save, "Guardar", 58.0),
        (ShotAction::Cancel, "×", 30.0),
    ];
    let gap = 5.0;
    let total_w: f32 = items.iter().map(|i| i.2).sum::<f32>() + gap * 7.0 + 16.0;
    let bar_h = 34.0;
    let bar_x = (sel.center_x() - total_w * 0.5).clamp(8.0, (screen_w - total_w - 8.0).max(8.0));
    let bar_y = if sel.bottom() + bar_h + 14.0 <= screen_h {
        sel.bottom() + 8.0
    } else {
        (sel.y - bar_h - 8.0).max(8.0)
    };
    let mut cx = bar_x + 8.0;
    let mut out = [(ShotAction::Cancel, "", RectF::empty()); 8];
    for (idx, (act, lbl, w)) in items.into_iter().enumerate() {
        out[idx] = (act, lbl, RectF::new(cx, bar_y + 4.0, w, 26.0));
        cx += w + gap;
    }
    out
}

pub fn hit_test_screenshot_toolbar(st: &ScreenshotViewState<'_>, px: f32, py: f32) -> Option<ShotAction> {
    let sel = st.selection?;
    if sel.w < 12.0 || sel.h < 12.0 {
        return None;
    }
    for (act, _lbl, r) in toolbar_buttons(sel, st.width_dip, st.height_dip) {
        if r.contains(px, py) {
            return Some(act);
        }
    }
    None
}

fn draw_annotation(dc: &ID2D1DeviceContext, b: &ID2D1SolidColorBrush, ann: ShotAnnotation) {
    let x0 = ann.x0.min(ann.x1);
    let y0 = ann.y0.min(ann.y1);
    let w = (ann.x1 - ann.x0).abs();
    let h = (ann.y1 - ann.y0).abs();
    unsafe {
        match ann.tool {
            ShotTool::Rect => {
                dc.DrawRoundedRectangle(
                    &rr(RectF::new(x0, y0, w, h), 3.0),
                    col(b, ColorRgba::from_hex(0xEF4444, 0.95)),
                    2.6,
                    None,
                );
            }
            ShotTool::Highlight => {
                dc.FillRectangle(
                    &to_r(RectF::new(x0, y0, w, h)),
                    col(b, ColorRgba::from_hex(0xFACC15, 0.36)),
                );
            }
            ShotTool::Arrow => {
                let p0 = Vector2 { X: ann.x0, Y: ann.y0 };
                let p1 = Vector2 { X: ann.x1, Y: ann.y1 };
                let brush = col(b, ColorRgba::from_hex(0x38BDF8, 0.98));
                dc.DrawLine(p0, p1, brush, 2.8, None);
                let ang = (ann.y1 - ann.y0).atan2(ann.x1 - ann.x0);
                let len = 12.0f32;
                for s in [0.55f32, -0.55f32] {
                    let hx = ann.x1 - len * (ang + s).cos();
                    let hy = ann.y1 - len * (ang + s).sin();
                    dc.DrawLine(p1, Vector2 { X: hx, Y: hy }, brush, 2.6, None);
                }
            }
            ShotTool::Select => {}
        }
    }
}

pub fn paint_screenshot_frame(
    d2d: &mut D2dContext,
    st: &ScreenshotViewState<'_>,
) -> Result<()> {
    let dc = &d2d.dc;
    let b = &d2d.solid_brush;
    let f = &d2d.formats;
    let scratch = &mut d2d.utf16_scratch;
    let bg_bmp = d2d.artwork_cache.as_ref().map(|(_, bmp)| bmp);
    let full = RectF::new(0.0, 0.0, st.width_dip, st.height_dip);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        if let Some(bmp) = bg_bmp {
            dc.DrawBitmap(bmp, Some(&to_r(full)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        } else {
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.05, g: 0.06, b: 0.08, a: 1.0 }));
        }

        let dim = ColorRgba::new(0.0, 0.0, 0.0, 0.48);
        if let Some(sel) = st.selection.filter(|s| s.w >= 4.0 && s.h >= 4.0) {
            // 4 outer dim rectangles — ZERO PushLayer!
            dc.FillRectangle(&to_r(RectF::new(0.0, 0.0, st.width_dip, sel.y)), col(b, dim));
            dc.FillRectangle(&to_r(RectF::new(0.0, sel.bottom(), st.width_dip, (st.height_dip - sel.bottom()).max(0.0))), col(b, dim));
            dc.FillRectangle(&to_r(RectF::new(0.0, sel.y, sel.x, sel.h)), col(b, dim));
            dc.FillRectangle(&to_r(RectF::new(sel.right(), sel.y, (st.width_dip - sel.right()).max(0.0), sel.h)), col(b, dim));

            for &ann in st.annotations {
                draw_annotation(dc, b, ann);
            }
            if let Some(cur) = st.active_ann {
                draw_annotation(dc, b, cur);
            }

            dc.DrawRectangle(&to_r(sel), col(b, ColorRgba::from_hex(0x38BDF8, 0.96)), 1.8, None);

            // Dimensions badge
            let dim_txt = format!("{} × {} px", sel.w.round() as i32, sel.h.round() as i32);
            let badge_y = if sel.y >= 28.0 { sel.y - 24.0 } else { sel.y + 6.0 };
            let badge = RectF::new(sel.x, badge_y, 92.0, 20.0);
            dc.FillRoundedRectangle(&rr(badge, 6.0), col(b, ColorRgba::from_hex(0x0E1118, 0.88)));
            scratch.clear();
            scratch.extend(dim_txt.encode_utf16());
            let _ = f.tiny.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.tiny.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            dc.DrawText(scratch, &f.tiny, &to_r(badge), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.95)), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);

            // Floating toolbar
            if sel.w >= 12.0 && sel.h >= 12.0 {
                let btns = toolbar_buttons(sel, st.width_dip, st.height_dip);
                let bar_r = RectF::new(
                    btns[0].2.x - 8.0,
                    btns[0].2.y - 4.0,
                    btns[7].2.right() - btns[0].2.x + 16.0,
                    34.0,
                );
                dc.FillRoundedRectangle(&rr(bar_r, 10.0), col(b, ColorRgba::from_hex(0x10131C, 0.94)));
                dc.DrawRoundedRectangle(&rr(bar_r, 10.0), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.16)), 0.9, None);
                for (act, lbl, r) in btns {
                    let active = matches!(act, ShotAction::Tool(t) if t == st.tool);
                    if active {
                        dc.FillRoundedRectangle(&rr(r, 7.0), col(b, ColorRgba::from_hex(0x38BDF8, 0.34)));
                    } else if act == ShotAction::Ocr {
                        dc.FillRoundedRectangle(&rr(r, 7.0), col(b, ColorRgba::from_hex(0x34D399, 0.25)));
                    } else if act == ShotAction::Cancel {
                        dc.FillRoundedRectangle(&rr(r, 7.0), col(b, ColorRgba::from_hex(0xEF4444, 0.24)));
                    }
                    scratch.clear();
                    scratch.extend(lbl.encode_utf16());
                    dc.DrawText(scratch, &f.tiny, &to_r(r), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.96)), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
        } else {
            dc.FillRectangle(&to_r(full), col(b, dim));
            let hint_r = RectF::new(full.center_x() - 180.0, 28.0, 360.0, 32.0);
            dc.FillRoundedRectangle(&rr(hint_r, 16.0), col(b, ColorRgba::from_hex(0x10131C, 0.90)));
            scratch.clear();
            scratch.extend("Arrastra para capturar · Esc para cancelar".encode_utf16());
            let _ = f.chip.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.chip.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            dc.DrawText(scratch, &f.chip, &to_r(hint_r), col(b, ColorRgba::new(1.0, 1.0, 1.0, 0.94)), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }

        dc.EndDraw(None, None)
    }
}
