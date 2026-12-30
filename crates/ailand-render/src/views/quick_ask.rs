//! Integrated in-island Quick Ask view (`IslandState::QuickAsk`): instant math/unit/currency
//! converter, lazy local app/file search, and streaming Gemini SSE.
//! Uses real `IDWriteTextLayout` metrics (zero hardcoded 600 px cap, zero format mutation,
//! ZERO `dc.PushLayer` calls).

use std::fmt::Write;

use ailand_core::{ColorRgba, QuickAskModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::D2dContext;
use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAskHitAction {
    Close,
    AskGemini,
    CopyResult,
    OpenLocal(usize),
}

fn close_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 40.0, pill.y + 12.0, 26.0, 26.0)
}

fn ask_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 122.0, pill.y + 14.0, 74.0, 22.0)
}

fn copy_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 88.0, pill.bottom() - 35.0, 70.0, 23.0)
}

fn hit_row_rect(pill: RectF, has_calc: bool, idx: usize) -> RectF {
    let base_y = if has_calc { pill.y + 116.0 } else { pill.y + 62.0 };
    RectF::new(pill.x + 16.0, base_y + idx as f32 * 36.0, pill.w - 32.0, 32.0)
}

pub fn hit_test_quick_ask_in_pill(
    pill: RectF,
    qa: &QuickAskModel,
    px: f32,
    py: f32,
) -> Option<QuickAskHitAction> {
    if close_rect(pill).contains(px, py) {
        return Some(QuickAskHitAction::Close);
    }
    if ask_btn_rect(pill).contains(px, py) {
        return Some(QuickAskHitAction::AskGemini);
    }
    if qa.has_copyable_result() && copy_btn_rect(pill).contains(px, py) {
        return Some(QuickAskHitAction::CopyResult);
    }
    if qa.ai_text.is_empty() && !qa.ai_loading && qa.ai_error.is_empty() {
        let max_rows = if qa.calc.is_some() { 4 } else { 5 };
        for i in 0..qa.local_hits.len().min(max_rows) {
            if hit_row_rect(pill, qa.calc.is_some(), i).contains(px, py) {
                return Some(QuickAskHitAction::OpenLocal(i));
            }
        }
    }
    None
}

pub(super) fn paint_quick_ask(
    d2d: &mut D2dContext,
    pill: RectF,
    qa: &QuickAskModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let a = alpha.clamp(0.0, 1.0);
    let prim = theme.text_primary.with_alpha(theme.text_primary.a * a);
    let sec = theme.text_secondary.with_alpha(theme.text_secondary.a * a);
    let muted = ColorRgba::from_hex(0x8E96A8, 0.80 * a);
    let accent = theme.accent;

    let inp_r = RectF::new(pill.x + 18.0, pill.y + 10.0, pill.w - 150.0, 30.0);
    let query_disp = if qa.query.is_empty() {
        "Pregunta (@clip @ocr), timer (10m café) o comando (hdr/tv/mute)…"
    } else {
        d2d.text_scratch.clear();
        let _ = write!(&mut d2d.text_scratch, "{}▏", qa.query);
        d2d.text_scratch.as_str()
    };
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let f = &d2d.formats;
    let scratch = &mut d2d.utf16_scratch;
    draw_text(
        dc,
        scratch,
        brush,
        if qa.query.is_empty() { muted } else { prim },
        translucent,
        query_disp,
        &f.clock,
        inp_r,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let ask_r = ask_btn_rect(pill);
    let cls_r = close_rect(pill);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(ask_r, 8.0),
            set_color(brush, accent.with_alpha(0.32 * a)),
        );
        dc.FillRoundedRectangle(
            &rounded_rect(cls_r, 13.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.09 * a)),
        );
        dc.FillRectangle(
            &D2D_RECT_F {
                left: pill.x + 16.0,
                top: pill.y + 49.0,
                right: pill.right() - 16.0,
                bottom: pill.y + 50.0,
            },
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * a)),
        );
    }
    draw_text(dc, scratch, brush, prim, translucent, "Gemini", &f.tiny, ask_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, sec, translucent, "×", &f.clock, cls_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    if let Some(ref calc) = qa.calc {
        let cr = RectF::new(pill.x + 16.0, pill.y + 59.0, pill.w - 32.0, 48.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(cr, 11.0),
                set_color(brush, accent.with_alpha(0.16 * a)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(cr, 11.0),
                set_color(brush, accent.with_alpha(0.45 * a)),
                0.9,
                None,
            );
        }
        draw_text(dc, scratch, brush, prim, translucent, &calc.headline, &f.title, RectF::new(cr.x + 14.0, cr.y + 4.0, cr.w - 140.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
        draw_text(dc, scratch, brush, sec, translucent, &calc.detail, &f.tiny, RectF::new(cr.x + 14.0, cr.y + 26.0, cr.w - 28.0, 16.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
        draw_text(dc, scratch, brush, accent.with_alpha(a), translucent, "Enter / Ctrl+C", &f.tiny, RectF::new(cr.right() - 120.0, cr.y + 14.0, 106.0, 18.0), DWRITE_TEXT_ALIGNMENT_TRAILING)?;
    }

    if qa.ai_loading || !qa.ai_text.is_empty() || !qa.ai_error.is_empty() {
        let top_y = if qa.calc.is_some() { pill.y + 116.0 } else { pill.y + 59.0 };
        let body_r = RectF::new(pill.x + 16.0, top_y, pill.w - 32.0, pill.bottom() - top_y - 44.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(body_r, 12.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.05 * a)),
            );
        }
        let inner = RectF::new(body_r.x + 14.0, body_r.y + 10.0, (body_r.w - 34.0).max(16.0), (body_r.h - 20.0).max(16.0));
        let (msg, col) = if !qa.ai_error.is_empty() {
            (qa.ai_error.as_str(), ColorRgba::from_hex(0xF87171, 0.96 * a))
        } else if qa.ai_text.is_empty() {
            ("Pensando con Gemini…", sec)
        } else {
            (qa.ai_text.as_str(), prim)
        };
        let cached = d2d
            .get_or_create_qa_body_layout(msg, inner.w)
            .map(|(l, h)| (l.clone(), h));
        if let Some((layout, raw_h)) = cached {
            let content_h = raw_h.max(inner.h);
            let max_scroll = (content_h - inner.h).max(0.0);
            let scroll = qa.ai_scroll.clamp(0.0, max_scroll);
            let clip_r = to_d2d_rect(inner);
            unsafe {
                d2d.dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_ALIASED);
                d2d.dc.DrawTextLayout(
                    Vector2 { X: inner.x, Y: inner.y - scroll },
                    &layout,
                    set_color(&d2d.solid_brush, col),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                d2d.dc.PopAxisAlignedClip();
            }
            if max_scroll > 2.0 {
                let thumb_h = ((inner.h / content_h) * inner.h).clamp(18.0, inner.h);
                let frac = (scroll / max_scroll).clamp(0.0, 1.0);
                let thumb_y = body_r.y + 8.0 + (inner.h - thumb_h) * frac;
                unsafe {
                    d2d.dc.FillRoundedRectangle(
                        &rounded_rect(RectF::new(body_r.right() - 7.0, thumb_y, 3.0, thumb_h), 1.5),
                        set_color(&d2d.solid_brush, ColorRgba::new(1.0, 1.0, 1.0, 0.28 * a)),
                    );
                }
            }
        }
    } else if !qa.local_hits.is_empty() {
        let max_rows = if qa.calc.is_some() { 4 } else { 5 };
        for (i, hit) in qa.local_hits.iter().take(max_rows).enumerate() {
            let hr = hit_row_rect(pill, qa.calc.is_some(), i);
            let sel = i == qa.selected_hit;
            unsafe {
                d2d.dc.FillRoundedRectangle(
                    &rounded_rect(hr, 8.0),
                    set_color(&d2d.solid_brush, ColorRgba::new(1.0, 1.0, 1.0, if sel { 0.13 * a } else { 0.04 * a })),
                );
            }
            draw_text(&d2d.dc, &mut d2d.utf16_scratch, &d2d.solid_brush, prim, translucent, &hit.name, &d2d.formats.label, RectF::new(hr.x + 12.0, hr.y, hr.w - 110.0, hr.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;
            draw_text(&d2d.dc, &mut d2d.utf16_scratch, &d2d.solid_brush, muted, translucent, &hit.subtitle, &d2d.formats.tiny, RectF::new(hr.right() - 96.0, hr.y, 84.0, hr.h), DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        }
    } else if qa.calc.is_none() {
        let hint = if qa.gemini_configured {
            "Ejemplos: «@clip resume esto», «@ocr explica», «10m café», «hdr», «tv», «mute», «sleep» o busca apps fuzzy."
        } else {
            "Ejemplos: «10m café», «100 usd a mxn», «hdr», «mute», «color», «pin», «clip», «sleep» o apps."
        };
        d2d.utf16_scratch.clear();
        d2d.utf16_scratch.extend(hint.encode_utf16());
        let hr = RectF::new(pill.x + 28.0, pill.y + 126.0, (pill.w - 56.0).max(16.0), 52.0);
        if let Ok(layout) = unsafe { d2d.shared.dwrite.CreateTextLayout(&d2d.utf16_scratch, &d2d.formats.sub_wrap_center, hr.w, hr.h) } {
            unsafe {
                d2d.dc.DrawTextLayout(
                    Vector2 { X: hr.x, Y: hr.y },
                    &layout,
                    set_color(&d2d.solid_brush, muted),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    }

    draw_text(&d2d.dc, &mut d2d.utf16_scratch, &d2d.solid_brush, muted, translucent, &qa.status, &d2d.formats.tiny, RectF::new(pill.x + 18.0, pill.bottom() - 35.0, pill.w - 118.0, 23.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    if qa.has_copyable_result() {
        let cp = copy_btn_rect(pill);
        unsafe {
            d2d.dc.FillRoundedRectangle(
                &rounded_rect(cp, 8.0),
                set_color(&d2d.solid_brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12 * a)),
            );
        }
        draw_text(&d2d.dc, &mut d2d.utf16_scratch, &d2d.solid_brush, prim, translucent, "Copiar", &d2d.formats.tiny, cp, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}
