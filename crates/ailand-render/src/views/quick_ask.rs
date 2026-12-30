//! Integrated in-island Quick Ask view (`IslandState::QuickAsk`): instant math/unit/currency
//! converter, lazy local app/file search, and streaming Gemini SSE. ZERO `dc.PushLayer` calls.

use ailand_core::{ColorRgba, QuickAskModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP;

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

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_quick_ask(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    f: &crate::d2d::TextFormats,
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

    // Input bar
    let inp_r = RectF::new(pill.x + 18.0, pill.y + 10.0, pill.w - 150.0, 30.0);
    let query_disp = if qa.query.is_empty() {
        "Pregunta a Gemini, calcula (15% de 200) o busca apps…".to_string()
    } else {
        format!("{}▏", qa.query)
    };
    draw_text(
        dc,
        scratch,
        brush,
        if qa.query.is_empty() { muted } else { prim },
        translucent,
        &query_disp,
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

    // Instant converter / math card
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
        draw_text(
            dc,
            scratch,
            brush,
            prim,
            translucent,
            &calc.headline,
            &f.title,
            RectF::new(cr.x + 14.0, cr.y + 4.0, cr.w - 140.0, 22.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            sec,
            translucent,
            &calc.detail,
            &f.tiny,
            RectF::new(cr.x + 14.0, cr.y + 26.0, cr.w - 28.0, 16.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            accent.with_alpha(a),
            translucent,
            "Enter / Ctrl+C",
            &f.tiny,
            RectF::new(cr.right() - 120.0, cr.y + 14.0, 106.0, 18.0),
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
    }

    // AI response OR local search hits OR helper hint
    if qa.ai_loading || !qa.ai_text.is_empty() || !qa.ai_error.is_empty() {
        let top_y = if qa.calc.is_some() { pill.y + 116.0 } else { pill.y + 59.0 };
        let body_r = RectF::new(pill.x + 16.0, top_y, pill.w - 32.0, pill.bottom() - top_y - 44.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(body_r, 12.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.05 * a)),
            );
        }
        let inner = RectF::new(body_r.x + 14.0, body_r.y + 10.0, body_r.w - 34.0, body_r.h - 20.0);
        let (msg, col) = if !qa.ai_error.is_empty() {
            (qa.ai_error.as_str(), ColorRgba::from_hex(0xF87171, 0.96 * a))
        } else if qa.ai_text.is_empty() {
            ("Pensando con Gemini…", sec)
        } else {
            (qa.ai_text.as_str(), prim)
        };
        let scroll = qa.ai_scroll.max(0.0);
        // Clip text cleanly to `inner` without PushLayer by pushing an axis-aligned clip rect.
        let clip_r = to_d2d_rect(inner);
        let text_r = RectF::new(inner.x, inner.y - scroll, inner.w, inner.h + scroll + 600.0);
        scratch.clear();
        scratch.extend(msg.encode_utf16());
        unsafe {
            dc.PushAxisAlignedClip(&clip_r, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
            let _ = f.label.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = f.label.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = f.label.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            dc.DrawText(
                scratch,
                &f.label,
                &to_d2d_rect(text_r),
                set_color(brush, col),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = f.label.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            dc.PopAxisAlignedClip();
        }
        // Subtle scrollbar thumb when scrolled or text is long
        let approx_lines = msg.chars().count() as f32 / 64.0 + msg.lines().count() as f32 * 0.5;
        let est_h = (approx_lines * 16.5).max(inner.h);
        if est_h > inner.h + 4.0 || scroll > 0.5 {
            let max_scroll = (est_h - inner.h).max(1.0);
            let thumb_h = ((inner.h / est_h) * inner.h).clamp(18.0, inner.h);
            let frac = (scroll / max_scroll).clamp(0.0, 1.0);
            let thumb_y = body_r.y + 8.0 + (inner.h - thumb_h) * frac;
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(body_r.right() - 7.0, thumb_y, 3.0, thumb_h), 1.5),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.28 * a)),
                );
            }
        }
    } else if !qa.local_hits.is_empty() {
        let max_rows = if qa.calc.is_some() { 4 } else { 5 };
        for (i, hit) in qa.local_hits.iter().take(max_rows).enumerate() {
            let hr = hit_row_rect(pill, qa.calc.is_some(), i);
            let sel = i == qa.selected_hit;
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(hr, 8.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if sel { 0.13 * a } else { 0.04 * a })),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim,
                translucent,
                &hit.name,
                &f.label,
                RectF::new(hr.x + 12.0, hr.y, hr.w - 110.0, hr.h),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc,
                scratch,
                brush,
                muted,
                translucent,
                &hit.subtitle,
                &f.tiny,
                RectF::new(hr.right() - 96.0, hr.y, 84.0, hr.h),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
        }
    } else if qa.calc.is_none() {
        let hint = if qa.gemini_configured {
            "Ejemplos: «100 usd a mxn», «15% de 450», «notepad», o pulsa Enter para Gemini."
        } else {
            "Ejemplos: «100 usd a mxn», «25 c a f», «calc». Configura Gemini API Key en Ajustes."
        };
        scratch.clear();
        scratch.extend(hint.encode_utf16());
        let hr = RectF::new(pill.x + 28.0, pill.y + 126.0, pill.w - 56.0, 52.0);
        unsafe {
            let _ = f.sub.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.sub.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = f.sub.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            dc.DrawText(
                scratch,
                &f.sub,
                &to_d2d_rect(hr),
                set_color(brush, muted),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = f.sub.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
    }

    // Footer status + Copy button
    draw_text(
        dc,
        scratch,
        brush,
        muted,
        translucent,
        &qa.status,
        &f.tiny,
        RectF::new(pill.x + 18.0, pill.bottom() - 35.0, pill.w - 118.0, 23.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    if qa.has_copyable_result() {
        let cp = copy_btn_rect(pill);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(cp, 8.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12 * a)),
            );
        }
        draw_text(dc, scratch, brush, prim, translucent, "Copiar", &f.tiny, cp, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}
