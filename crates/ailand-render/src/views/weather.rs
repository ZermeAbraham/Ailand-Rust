//! Boxless open Weather layout: hero | hairline | 6 hourly | hairline | 5 daily,
//! plus shared vector weather icons used by `compact` and `home`.

use std::fmt::Write;

use ailand_core::{
    wmo_to_icon, ColorRgba, ExpandedAction, IslandModel, RectF, WeatherLayout,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};

use super::weather_icon::paint_weather_icon;
use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_weather_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    moon_geom: &ID2D1PathGeometry,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let layout = WeatherLayout::for_pill(pill);

    // Subtle unit & refresh pills
    let u_hov = model.hovered_action == Some(ExpandedAction::WeatherToggleUnit);
    let r_hov = model.hovered_action == Some(ExpandedAction::WeatherRefresh);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(layout.unit_btn, 10.0),
            set_color(
                brush,
                ColorRgba::new(1.0, 1.0, 1.0, if u_hov { 0.13 * alpha } else { 0.065 * alpha }),
            ),
        );
        dc.FillRoundedRectangle(
            &rounded_rect(layout.refresh_btn, 10.0),
            set_color(
                brush,
                if r_hov {
                    accent_col.with_alpha(0.28 * alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha)
                },
            ),
        );
    }
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        false,
        model.weather_unit.label(),
        &formats.tiny,
        layout.unit_btn,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        if r_hov { prim_col } else { sec_col },
        false,
        "↻",
        &formats.label,
        layout.refresh_btn,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let Some(ref w) = model.weather else {
        let msg = if model.weather_loading {
            "Consultando Open-Meteo…"
        } else if let Some(ref err) = model.weather_error {
            err.as_str()
        } else {
            "Pulsa ↻ para cargar el clima local"
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            msg,
            &formats.label,
            RectF::new(
                layout.hero_rect.x,
                layout.hero_rect.y,
                layout.unit_btn.x - layout.hero_rect.x - 16.0,
                layout.hero_rect.h,
            ),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        return Ok(());
    };

    paint_weather_icon(
        dc,
        brush,
        moon_geom,
        layout.hero_rect.x + 22.0,
        layout.hero_rect.center_y(),
        16.0,
        wmo_to_icon(w.code, w.is_day),
        alpha,
    );
    text_buf.clear();
    let _ = write!(text_buf, "{}°", model.weather_unit.convert(w.temp_c));
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        text_buf,
        &formats.temp_big,
        RectF::new(layout.hero_rect.x + 48.0, layout.hero_rect.y, 68.0, layout.hero_rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let tx = layout.hero_rect.x + 114.0;
    let tw = (layout.unit_btn.x - 12.0 - tx).max(100.0);
    text_buf.clear();
    if w.offline {
        let _ = write!(text_buf, "{} (caché)", w.city);
    } else {
        text_buf.push_str(&w.city);
    }
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        text_buf,
        &formats.label,
        RectF::new(tx, layout.hero_rect.y + 6.0, tw, 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text_buf.clear();
    let _ = write!(
        text_buf,
        "{}  ·  Sens. {}°  ·  {}% hum  ·  {} km/h",
        w.condition,
        model.weather_unit.convert(w.feels_like_c),
        w.humidity,
        w.wind_kmh
    );
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        text_buf,
        &formats.tiny,
        RectF::new(tx, layout.hero_rect.y + 24.0, tw, 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    unsafe {
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(layout.hero_rect.x, layout.sep1_y, layout.hero_rect.w, 1.0)),
            set_color(brush, hairline),
        );
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(layout.hero_rect.x, layout.sep2_y, layout.hero_rect.w, 1.0)),
            set_color(brush, hairline),
        );
    }

    for (i, rect) in layout.hourly.iter().enumerate() {
        let Some(h) = w.hourly.get(i) else {
            break;
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            &h.hour,
            &formats.tiny,
            RectF::new(rect.x, rect.y, rect.w, 12.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        paint_weather_icon(
            dc,
            brush,
            moon_geom,
            rect.center_x(),
            rect.center_y() + 1.0,
            6.2,
            wmo_to_icon(h.code, h.is_day),
            alpha,
        );
        text_buf.clear();
        let _ = write!(text_buf, "{}°", model.weather_unit.convert(h.temp_c));
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            text_buf,
            &formats.tiny,
            RectF::new(rect.x, rect.bottom() - 13.0, rect.w, 12.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    for (i, rect) in layout.daily.iter().enumerate() {
        let Some(d) = w.daily.get(i) else {
            break;
        };
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &d.day,
            &formats.tiny,
            RectF::new(rect.x, rect.y + 1.0, rect.w, 14.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        text_buf.clear();
        let _ = write!(
            text_buf,
            "{}°/{}°  {}%",
            model.weather_unit.convert(d.max_c),
            model.weather_unit.convert(d.min_c),
            d.rain_prob
        );
        draw_text(
            dc,
            scratch,
            brush,
            if d.rain_prob >= 40 { ColorRgba::from_hex(0x7DD3FC, alpha) } else { sec_col },
            translucent,
            text_buf,
            &formats.tiny,
            RectF::new(rect.x, rect.y + 16.0, rect.w, 14.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}
