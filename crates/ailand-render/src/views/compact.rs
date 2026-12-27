//! Compact pill views: sleek idle clock + weather, and Nusa single-line lyrics.

use ailand_core::{wmo_to_icon, ColorRgba, IslandModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use super::weather::paint_weather_icon;
use super::{draw_text, paint_rounded_bitmap, rounded_rect, set_color};

/// Sleek idle compact pill: glowing accent gem + centered HH:MM clock + optional weather icon/temp.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_idle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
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
    let gx = pill.x + 16.0;
    let r_dot = 2.9 + hover * 0.5;
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: gx, Y: cy },
                radiusX: r_dot + 3.2,
                radiusY: r_dot + 3.2,
            },
            set_color(brush, accent_col.with_alpha((0.26 + hover * 0.22) * alpha)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: gx, Y: cy },
                radiusX: r_dot,
                radiusY: r_dot,
            },
            set_color(brush, accent_col.with_alpha(alpha)),
        );
    }

    let has_weather = model.settings.mod_weather && model.weather.is_some();
    if let Some(w) = model.weather.as_ref().filter(|_| has_weather) {
        let clock_rect = RectF::new(pill.x + 26.0, pill.y, pill.w - 78.0, pill.h);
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
            pill.right() - 42.0,
            cy,
            6.5,
            wmo_to_icon(w.code, w.is_day),
            alpha,
        );
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(0.92 * alpha),
            translucent,
            &model.weather_unit.format_short(w.temp_c),
            &formats.label,
            RectF::new(pill.right() - 32.0, pill.y, 24.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    } else {
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            &model.clock_text,
            &formats.clock,
            RectF::new(pill.x + 26.0, pill.y, pill.w - 40.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

/// Nusa-style single-line compact media pill: circular artwork + ONLY the lyric verse (no duplicate title!).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_media_nusa(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    // Ultra-subtle bass breathing accent line along bottom edge
    if model.settings.audio_reactive_waves && model.media.is_playing && model.aura_bass > 0.04 {
        let wave_w = (pill.w - 40.0) * (0.35 + 0.55 * model.aura_bass);
        let wave_r = RectF::new(pill.center_x() - wave_w * 0.5, pill.bottom() - 2.6, wave_w, 1.8);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(wave_r, 0.9),
                set_color(brush, accent_col.with_alpha(0.45 * model.aura_bass * alpha)),
            );
        }
    }

    let art_s = 26.0;
    let art_rect = RectF::new(pill.x + 8.0, pill.center_y() - art_s * 0.5, art_s, art_s);
    if let Some(bmp) = artwork {
        let _ = paint_rounded_bitmap(dc, bmp, art_rect, 13.0, alpha);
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

    let line = model.active_compact_lyric_line().unwrap_or_default();
    let tx = art_rect.right() + 10.0;
    let tw = (pill.right() - 16.0 - tx).max(40.0);
    draw_text(
        dc,
        scratch,
        brush,
        ColorRgba::new(1.0, 1.0, 1.0, 0.98 * alpha),
        translucent,
        &line,
        &formats.lyric,
        RectF::new(tx, pill.y + 1.0, tw, pill.h - 2.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )
}
