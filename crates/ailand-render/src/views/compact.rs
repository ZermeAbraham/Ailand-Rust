//! Compact pill views: sleek idle clock + weather, and Nusa single-line lyrics.

use std::fmt::Write;

use ailand_core::{
    compact_privacy_hit_rect, rounded_rect_contains, wmo_to_icon, ColorRgba, IslandModel, RectF,
    ThemeId, ThemeSpec,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1PathGeometry, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::{BrushCache, CachedBitmap};
use crate::draw::{paint_rounded_bitmap, paint_rounded_bitmap_cached};

use super::lyric_sweep::{draw_word_swept_lyric, LyricLayoutCache};
use super::weather_icon::paint_weather_icon;
use super::{draw_text, rounded_rect, set_color};

/// Sleek idle compact pill: full-pill live timer/activity, OR glowing gem + clock + weather.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_idle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    moon_geom: &ID2D1PathGeometry,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    hover: f32,
    alpha: f32,
) -> Result<()> {
    let cy = pill.center_y();
    let has_live = model.express_timer.is_some() || model.live_activity.is_some();
    if has_live {
        let priv_dot = compact_privacy_hit_rect(pill, true, &model.privacy);
        let right_reserve = if priv_dot.is_some() { 26.0 } else { 0.0 };
        let _ = super::live_badge::paint_compact_full_live(
            dc,
            brush,
            scratch,
            formats,
            pill,
            right_reserve,
            model,
            translucent,
            alpha,
        )?;
        if let Some(dot_r) = priv_dot {
            let hovered = model
                .cursor_dip
                .is_some_and(|(cx, cpy)| rounded_rect_contains(dot_r, 11.0, cx, cpy));
            super::privacy::paint_compact_media_privacy_dot(dc, brush, dot_r, model, hovered, alpha);
        }
        return Ok(());
    }

    let priv_badge = compact_privacy_hit_rect(pill, false, &model.privacy);
    if let Some(badge) = priv_badge {
        let hovered = model
            .cursor_dip
            .is_some_and(|(cx, cpy)| rounded_rect_contains(badge, 11.0, cx, cpy));
        super::privacy::paint_compact_privacy_badge(
            dc,
            brush,
            scratch,
            formats,
            badge,
            model,
            translucent,
            hovered,
            alpha,
        )?;
    } else {
        let gx = pill.x + 16.0;
        let r_dot = 2.9 + hover * 0.5;
        let (dot_col, halo_col) = if model.effective_theme_id() == ThemeId::OledPure {
            (accent_col.with_alpha(alpha), accent_col.with_alpha((0.26 + hover * 0.22) * alpha))
        } else {
            (
                ColorRgba::new(0.92, 0.94, 0.98, 0.86 * alpha),
                ColorRgba::new(1.0, 1.0, 1.0, (0.16 + hover * 0.14) * alpha),
            )
        };
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: gx, Y: cy },
                    radiusX: r_dot + 3.2,
                    radiusY: r_dot + 3.2,
                },
                set_color(brush, halo_col),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: gx, Y: cy },
                    radiusX: r_dot,
                    radiusY: r_dot,
                },
                set_color(brush, dot_col),
            );
        }
    }

    let left_anchor = priv_badge;
    let has_weather = model.settings.mod_weather && model.weather.is_some();
    if let Some(w) = model.weather.as_ref().filter(|_| has_weather) {
        let clock_x = left_anchor.map_or(pill.x + 24.0, |b| b.right() + 3.0);
        let clock_w = (pill.right() - 62.0 - clock_x).max(40.0);
        let clock_rect = RectF::new(clock_x, pill.y, clock_w, pill.h);
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            &model.clock_text,
            &formats.clock,
            clock_rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        paint_weather_icon(
            dc,
            brush,
            moon_geom,
            pill.right() - 52.0,
            cy,
            6.5,
            wmo_to_icon(w.code, w.is_day),
            alpha,
        );
        text_buf.clear();
        let _ = write!(text_buf, "{}°", model.weather_unit.convert(w.temp_c));
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(0.92 * alpha),
            translucent,
            text_buf,
            &formats.label,
            RectF::new(pill.right() - 42.0, pill.y, 34.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    } else {
        let clock_x = left_anchor.map_or(pill.x + 26.0, |b| b.right() + 3.0);
        let clock_w = (pill.right() - 12.0 - clock_x).max(40.0);
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            &model.clock_text,
            &formats.clock,
            RectF::new(clock_x, pill.y, clock_w, pill.h),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

/// Nusa-style single-line compact media pill: circular artwork + ONLY the lyric verse (no duplicate title!).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_media_nusa(
    dc: &ID2D1DeviceContext,
    dwrite: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    lyric_cache: &mut Option<LyricLayoutCache>,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&CachedBitmap>,
) -> Result<()> {
    let art_s = 26.0;
    let art_rect = RectF::new(pill.x + 8.0, pill.center_y() - art_s * 0.5, art_s, art_s);
    if let Some(cb) = artwork {
        if let Some(ref bb) = cb.brush {
            paint_rounded_bitmap_cached(dc, &cb.bmp, bb, art_rect, 13.0, alpha);
        } else {
            let _ = paint_rounded_bitmap(dc, &cb.bmp, art_rect, 13.0, alpha);
        }
    } else {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(art_rect, 13.0),
                set_color(brush, accent_col.with_alpha(0.32 * alpha)),
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(alpha),
            false,
            "♪",
            &formats.label,
            art_rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    let priv_dot = compact_privacy_hit_rect(pill, true, &model.privacy);
    let right_pad = if priv_dot.is_some() { 34.0 } else { 16.0 };
    let line = model.active_compact_lyric_line().unwrap_or_default();
    let f = model.lyric_fade.clamp(0.0, 1.0);
    let ease_out = 1.0 - (1.0 - f).powi(3);
    let text_alpha = (0.25 + 0.75 * ease_out) * 0.98 * alpha;
    let y_settle = (1.0 - ease_out) * 2.5;
    let tx = art_rect.right() + 10.0;
    let tw = (pill.right() - right_pad - tx).max(40.0);
    let text_rect = RectF::new(tx, pill.y + 1.0 + y_settle, tw, pill.h - 2.0);
    let mut swept = false;
    if !model.is_eco_mode() {
        if let Some(active_line) = model.active_compact_lyric_ref() {
            if !active_line.words.is_empty() {
                swept = draw_word_swept_lyric(
                    dc,
                    dwrite,
                    brush,
                    brushes,
                    lyric_cache,
                    scratch,
                    active_line,
                    model.lyric_position_ms(),
                    &formats.lyric.leading,
                    text_rect,
                    accent_col,
                    translucent,
                    text_alpha,
                    0,
                    false,
                    pill,
                    pill.h * 0.5,
                )?;
            }
        }
    }
    if !swept {
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(1.0, 1.0, 1.0, text_alpha),
            translucent,
            &line,
            &formats.lyric,
            text_rect,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }
    if let Some(dot_r) = priv_dot {
        let hovered = model
            .cursor_dip
            .is_some_and(|(cx, cpy)| rounded_rect_contains(dot_r, 11.0, cx, cpy));
        super::privacy::paint_compact_media_privacy_dot(dc, brush, dot_r, model, hovered, alpha);
    }
    Ok(())
}
