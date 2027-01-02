//! Aeri-style word-by-word lyric sweep renderer using a single cached `IDWriteTextLayout`
//! and a cached horizontal `ID2D1LinearGradientBrush`. ZERO `dc.PushLayer` calls.

use ailand_core::{word_progress_at, ColorRgba, LyricLine, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, DWRITE_HIT_TEST_METRICS,
};
use windows_numerics::Vector2;

use crate::d2d::{fnv1a_64_str, BrushCache};
use crate::draw::set_color;

const SWEEP_LEAD_PX: f32 = 8.0;
const SWEEP_TRAIL_PX: f32 = 6.0;
const SWEEP_HIDE_MARGIN_PX: f32 = 18.0;

/// Single cached DirectWrite layout + precomputed horizontal word spans for the active verse.
pub(crate) struct LyricLayoutCache {
    key: (u64, usize, i32, u8),
    layout: IDWriteTextLayout,
    word_spans: Vec<(f32, f32)>,
}

fn ensure_layout<'a>(
    cache: &'a mut Option<LyricLayoutCache>,
    dwrite: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    line: &LyricLine,
    format: &IDWriteTextFormat,
    rect: RectF,
    style_id: u8,
) -> Option<&'a LyricLayoutCache> {
    let w_key = (rect.w * 10.0).round() as i32;
    let key = (fnv1a_64_str(&line.text), line.text.len(), w_key, style_id);
    let hit = matches!(
        cache,
        Some(c) if c.key == key && c.word_spans.len() == line.words.len()
    );
    if !hit {
        scratch.clear();
        scratch.extend(line.text.encode_utf16());
        let layout = unsafe { dwrite.CreateTextLayout(scratch, format, rect.w.max(1.0), rect.h.max(1.0)).ok()? };
        let mut word_spans = Vec::with_capacity(line.words.len());
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        for w in &line.words {
            let mut lx = 0.0f32;
            let mut ly = 0.0f32;
            let mut rx = 0.0f32;
            let mut ry = 0.0f32;
            let start_pos = w.utf16_start;
            let end_pos = w.utf16_start.saturating_add(w.utf16_len.saturating_sub(1));
            let ok_l = unsafe {
                layout.HitTestTextPosition(start_pos, false, &mut lx, &mut ly, &mut metrics)
            }
            .is_ok();
            let ok_r = unsafe {
                layout.HitTestTextPosition(end_pos, true, &mut rx, &mut ry, &mut metrics)
            }
            .is_ok();
            if ok_l && ok_r {
                word_spans.push((lx, rx.max(lx)));
            } else {
                word_spans.push((0.0, 0.0));
            }
        }
        *cache = Some(LyricLayoutCache { key, layout, word_spans });
    }
    cache.as_ref()
}

/// Renders a word-synced lyric line with a soft horizontal gradient sweep.
/// Returns `Ok(false)` if the line lacks word timings or layout fails so caller can fall back.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_word_swept_lyric(
    dc: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    solid_brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    cache: &mut Option<LyricLayoutCache>,
    scratch: &mut Vec<u16>,
    line: &LyricLine,
    pos_ms: u64,
    format: &IDWriteTextFormat,
    rect: RectF,
    accent_col: ColorRgba,
    translucent_shadow: bool,
    alpha: f32,
    style_id: u8,
    glow_behind: bool,
    clip_rect: RectF,
    clip_radius: f32,
) -> Result<bool> {
    if line.words.is_empty() || rect.w <= 4.0 || rect.h <= 4.0 || alpha <= 0.02 {
        return Ok(false);
    }
    let Some(sweep) = word_progress_at(line, pos_ms) else {
        return Ok(false);
    };
    let Some(cached) = ensure_layout(
        cache,
        dwrite,
        scratch,
        line,
        format,
        rect,
        style_id,
    ) else {
        return Ok(false);
    };
    let Some(&(first_lx, _)) = cached.word_spans.first() else {
        return Ok(false);
    };
    let Some(&(_, last_rx)) = cached.word_spans.last() else {
        return Ok(false);
    };
    let sweep_x = if sweep.line_done {
        last_rx + SWEEP_HIDE_MARGIN_PX
    } else if pos_ms < line.words[0].start_ms {
        first_lx - SWEEP_HIDE_MARGIN_PX
    } else {
        let (wx0, wx1) = cached.word_spans[sweep.word_idx];
        wx0 + (wx1 - wx0) * sweep.word_frac
    };

    if glow_behind && !sweep.line_done && pos_ms >= line.words[0].start_ms {
        let glow_cx = (rect.x + sweep_x).clamp(clip_rect.x + 8.0, clip_rect.right() - 8.0);
        brushes.fill_soft_spot(
            dc,
            clip_rect,
            clip_radius,
            glow_cx,
            rect.center_y(),
            26.0,
            11.0,
            accent_col,
            0.22 * alpha,
        )?;
    }

    if translucent_shadow {
        unsafe {
            dc.DrawTextLayout(
                Vector2 { X: rect.x, Y: rect.y + 0.75 },
                &cached.layout,
                set_color(solid_brush, ColorRgba::new(0.0, 0.0, 0.0, 0.34 * alpha)),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    let sweep_brush = brushes.get_or_create_lyric_sweep_brush(
        dc,
        accent_col,
        rect.x + sweep_x - SWEEP_LEAD_PX,
        rect.x + sweep_x + SWEEP_TRAIL_PX,
        rect.center_y(),
        alpha,
    )?;
    unsafe {
        dc.DrawTextLayout(
            Vector2 { X: rect.x, Y: rect.y },
            &cached.layout,
            sweep_brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
    Ok(true)
}
