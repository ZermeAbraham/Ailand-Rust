//! Boxless Minimalist Home Split Canvas matching Python `MinimalHubWidget` (NO grey card boxes!).

mod controls;
mod media;
mod progress_trail;
mod widgets;

use std::fmt::Write;

use ailand_core::{ColorRgba, ExpandedButtons, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;

use crate::d2d::{BrushCache, CachedBitmap, TextFormats, VectorAssets};
use crate::draw::{draw_text, set_color, to_d2d_rect};
use crate::views::lyric_sweep::LyricLayoutCache;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_home_boxless(
    dc: &ID2D1DeviceContext,
    dwrite: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    lyric_cache: &mut Option<LyricLayoutCache>,
    vectors: &VectorAssets,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
    artwork: Option<&CachedBitmap>,
) -> Result<()> {
    let btns = ExpandedButtons::for_pill(pill);

    // Single subtle vertical hairline divider separating left & right open panes
    unsafe {
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(
                btns.divider_x,
                btns.divider_top,
                1.0,
                btns.divider_bottom - btns.divider_top,
            )),
            set_color(brush, hairline),
        );
    }

    if model.media.has_media {
        media::paint_home_media(
            dc,
            dwrite,
            brush,
            brushes,
            lyric_cache,
            vectors,
            scratch,
            text_buf,
            formats,
            pill,
            pill_radius,
            &btns,
            model,
            accent_col,
            translucent,
            alpha,
            prim_col,
            sec_col,
            artwork,
        )?;
    } else {
        paint_home_idle_left(
            dc,
            brush,
            scratch,
            text_buf,
            formats,
            pill,
            &btns,
            model,
            translucent,
            alpha,
            prim_col,
            sec_col,
        )?;
    }

    widgets::paint_home_right_pane(
        dc,
        brush,
        &vectors.moon_crescent,
        scratch,
        text_buf,
        formats,
        &btns,
        model,
        translucent,
        alpha,
        prim_col,
        sec_col,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_home_idle_left(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    btns: &ExpandedButtons,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        &model.clock_text,
        &formats.idle_clock,
        RectF::new(pill.x + 20.0, pill.y + 62.0, 160.0, 36.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text_buf.clear();
    let status = if model.media.has_media { "Pausado" } else { "Sin reproducción" };
    let _ = write!(text_buf, "{status} · {}", model.theme.label());
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        text_buf,
        &formats.sub,
        RectF::new(pill.x + 20.0, pill.y + 98.0, 240.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    if model.effective_mod_clipboard() {
        if let Some(ref clip) = model.recent_clip {
            let idle_clip = RectF::new(
                pill.x + 18.0,
                pill.bottom() - 48.0,
                btns.divider_x - 16.0 - (pill.x + 18.0),
                26.0,
            );
            widgets::paint_recent_clip_pill(
                dc,
                brush,
                scratch,
                text_buf,
                formats,
                idle_clip,
                &clip.preview_line(),
                model.settings.mod_shelf,
                alpha,
                prim_col,
                sec_col,
            );
        }
    }
    Ok(())
}
