//! Zero-`PushLayer` Direct2D painter for the lazy floating Quick Ask window (0 MB when closed).

use ailand_core::{theme_spec, ColorRgba, QuickCalcResult, RectF, ThemeId};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_WRAP,
};

use crate::d2d::D2dContext;

pub const QUICK_ASK_W: f32 = 560.0;
pub const QUICK_ASK_H: f32 = 340.0;
pub const QUICK_ASK_RADIUS: f32 = 18.0;

#[derive(Debug, Clone)]
pub struct QuickAskHitItem {
    pub name: String,
    pub subtitle: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct QuickAskViewState<'a> {
    pub theme: ThemeId,
    pub query: &'a str,
    pub calc: Option<&'a QuickCalcResult>,
    pub local_hits: &'a [QuickAskHitItem],
    pub selected_hit: usize,
    pub ai_text: &'a str,
    pub ai_loading: bool,
    pub ai_error: &'a str,
    pub status: &'a str,
    pub gemini_configured: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAskAction {
    Close,
    AskGemini,
    CopyResult,
    OpenLocal(usize),
}

pub fn quick_ask_close_rect() -> RectF {
    RectF::new(QUICK_ASK_W - 40.0, 14.0, 26.0, 26.0)
}

pub fn quick_ask_ask_btn() -> RectF {
    RectF::new(QUICK_ASK_W - 124.0, 16.0, 76.0, 22.0)
}

pub fn quick_ask_copy_btn() -> RectF {
    RectF::new(QUICK_ASK_W - 88.0, QUICK_ASK_H - 36.0, 70.0, 24.0)
}

pub fn quick_ask_hit_rect(idx: usize) -> RectF {
    RectF::new(16.0, 118.0 + idx as f32 * 36.0, QUICK_ASK_W - 32.0, 32.0)
}

pub fn hit_test_quick_ask(st: &QuickAskViewState<'_>, px: f32, py: f32) -> Option<QuickAskAction> {
    if quick_ask_close_rect().contains(px, py) {
        return Some(QuickAskAction::Close);
    }
    if quick_ask_ask_btn().contains(px, py) {
        return Some(QuickAskAction::AskGemini);
    }
    if (!st.ai_text.is_empty() || st.calc.is_some()) && quick_ask_copy_btn().contains(px, py) {
        return Some(QuickAskAction::CopyResult);
    }
    if st.ai_text.is_empty() && !st.ai_loading && st.ai_error.is_empty() {
        for i in 0..st.local_hits.len().min(4) {
            if quick_ask_hit_rect(i).contains(px, py) {
                return Some(QuickAskAction::OpenLocal(i));
            }
        }
    }
    None
}

fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() },
        radiusX: rad,
        radiusY: rad,
    }
}

fn col(brush: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { brush.SetColor(&D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }); }
    brush
}

#[allow(clippy::too_many_arguments)]
fn draw_txt(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    c: ColorRgba,
    s: &str,
    fmt: &IDWriteTextFormat,
    r: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
    wrap: bool,
) {
    scratch.clear();
    scratch.extend(s.encode_utf16());
    unsafe {
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(if wrap {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        });
        if wrap {
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        }
        dc.DrawText(
            scratch,
            fmt,
            &D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() },
            col(brush, c),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        if wrap {
            let _ = fmt.SetWordWrapping(windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_NO_WRAP);
        }
    }
}

pub fn paint_quick_ask_frame(d2d: &mut D2dContext, st: &QuickAskViewState<'_>) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let scratch = &mut d2d.utf16_scratch;
    let f = &d2d.formats;
    let spec = theme_spec(st.theme);
    let accent = spec.accent;
    let prim = ColorRgba::from_hex(0xF6F7FA, 0.98);
    let sec = ColorRgba::from_hex(0xBCC2D0, 0.86);
    let muted = ColorRgba::from_hex(0x8890A2, 0.78);
    let full = RectF::new(0.0, 0.0, QUICK_ASK_W, QUICK_ASK_H);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        dc.FillRoundedRectangle(
            &rr(full, QUICK_ASK_RADIUS),
            col(brush, ColorRgba::from_hex(0x10131C, 0.92)),
        );
        dc.DrawRoundedRectangle(
            &rr(RectF::new(0.5, 0.5, QUICK_ASK_W - 1.0, QUICK_ASK_H - 1.0), QUICK_ASK_RADIUS - 0.5),
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.16)),
            1.0,
            None,
        );
    }

    // Input bar
    let inp_r = RectF::new(16.0, 12.0, QUICK_ASK_W - 148.0, 32.0);
    let query_disp = if st.query.is_empty() {
        "Pregunta a Gemini, calcula (15% de 200) o busca apps…"
    } else {
        st.query
    };
    let q_col = if st.query.is_empty() { muted } else { prim };
    draw_txt(dc, scratch, brush, q_col, query_disp, &f.clock, inp_r, DWRITE_TEXT_ALIGNMENT_LEADING, false);

    let ask_r = quick_ask_ask_btn();
    let cls_r = quick_ask_close_rect();
    unsafe {
        dc.FillRoundedRectangle(&rr(ask_r, 8.0), col(brush, accent.with_alpha(0.32)));
        dc.FillRoundedRectangle(&rr(cls_r, 13.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08)));
        dc.FillRectangle(
            &D2D_RECT_F { left: 16.0, top: 52.0, right: QUICK_ASK_W - 16.0, bottom: 53.0 },
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10)),
        );
    }
    draw_txt(dc, scratch, brush, prim, "Gemini", &f.tiny, ask_r, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    draw_txt(dc, scratch, brush, sec, "×", &f.clock, cls_r, DWRITE_TEXT_ALIGNMENT_CENTER, false);

    // Instant converter / math card
    if let Some(calc) = st.calc {
        let cr = RectF::new(16.0, 62.0, QUICK_ASK_W - 32.0, 48.0);
        unsafe {
            dc.FillRoundedRectangle(&rr(cr, 11.0), col(brush, accent.with_alpha(0.16)));
            dc.DrawRoundedRectangle(&rr(cr, 11.0), col(brush, accent.with_alpha(0.45)), 0.9, None);
        }
        draw_txt(dc, scratch, brush, prim, &calc.headline, &f.title, RectF::new(cr.x + 14.0, cr.y + 4.0, 320.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING, false);
        draw_txt(dc, scratch, brush, sec, &calc.detail, &f.tiny, RectF::new(cr.x + 14.0, cr.y + 26.0, cr.w - 28.0, 16.0), DWRITE_TEXT_ALIGNMENT_LEADING, false);
        draw_txt(dc, scratch, brush, accent, "Enter / Ctrl+C", &f.tiny, RectF::new(cr.right() - 120.0, cr.y + 14.0, 106.0, 18.0), DWRITE_TEXT_ALIGNMENT_TRAILING, false);
    }

    // Either AI response area OR local search results
    if st.ai_loading || !st.ai_text.is_empty() || !st.ai_error.is_empty() {
        let top_y = if st.calc.is_some() { 118.0 } else { 62.0 };
        let body_r = RectF::new(16.0, top_y, QUICK_ASK_W - 32.0, QUICK_ASK_H - top_y - 44.0);
        unsafe {
            dc.FillRoundedRectangle(&rr(body_r, 12.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.05)));
        }
        let inner = RectF::new(body_r.x + 14.0, body_r.y + 12.0, body_r.w - 28.0, body_r.h - 24.0);
        if !st.ai_error.is_empty() {
            draw_txt(dc, scratch, brush, ColorRgba::from_hex(0xF87171, 0.96), st.ai_error, &f.label, inner, DWRITE_TEXT_ALIGNMENT_LEADING, true);
        } else if st.ai_text.is_empty() {
            draw_txt(dc, scratch, brush, sec, "Pensando con Gemini…", &f.label, inner, DWRITE_TEXT_ALIGNMENT_LEADING, false);
        } else {
            draw_txt(dc, scratch, brush, prim, st.ai_text, &f.label, inner, DWRITE_TEXT_ALIGNMENT_LEADING, true);
        }
    } else if !st.local_hits.is_empty() {
        for (i, hit) in st.local_hits.iter().take(4).enumerate() {
            let hr = quick_ask_hit_rect(i);
            let sel = i == st.selected_hit;
            unsafe {
                dc.FillRoundedRectangle(
                    &rr(hr, 8.0),
                    col(brush, ColorRgba::new(1.0, 1.0, 1.0, if sel { 0.12 } else { 0.04 })),
                );
            }
            draw_txt(dc, scratch, brush, prim, &hit.name, &f.label, RectF::new(hr.x + 12.0, hr.y, hr.w - 110.0, hr.h), DWRITE_TEXT_ALIGNMENT_LEADING, false);
            draw_txt(dc, scratch, brush, muted, &hit.subtitle, &f.tiny, RectF::new(hr.right() - 96.0, hr.y, 84.0, hr.h), DWRITE_TEXT_ALIGNMENT_TRAILING, false);
        }
    } else if st.calc.is_none() {
        let hint = if st.gemini_configured {
            "Ejemplos: «100 usd a mxn», «15% de 450», «notepad», o pulsa Enter para Gemini."
        } else {
            "Ejemplos: «100 usd a mxn», «25 c a f», «calc». Configura Gemini API Key en Ajustes."
        };
        draw_txt(dc, scratch, brush, muted, hint, &f.sub, RectF::new(20.0, 130.0, QUICK_ASK_W - 40.0, 48.0), DWRITE_TEXT_ALIGNMENT_CENTER, true);
    }

    // Footer status + Copy button
    draw_txt(dc, scratch, brush, muted, st.status, &f.tiny, RectF::new(18.0, QUICK_ASK_H - 36.0, QUICK_ASK_W - 120.0, 24.0), DWRITE_TEXT_ALIGNMENT_LEADING, false);
    if !st.ai_text.is_empty() || st.calc.is_some() {
        let cp = quick_ask_copy_btn();
        unsafe { dc.FillRoundedRectangle(&rr(cp, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12))); }
        draw_txt(dc, scratch, brush, prim, "Copiar", &f.tiny, cp, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    }

    unsafe { dc.EndDraw(None, None) }
}
