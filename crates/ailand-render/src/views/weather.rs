//! Boxless open Weather layout: hero | hairline | 6 hourly | hairline | 5 daily,
//! plus shared vector weather icons used by `compact` and `home`.

use ailand_core::{
    wmo_to_icon, ColorRgba, ExpandedAction, IslandModel, RectF, WeatherIcon, WeatherLayout,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_weather_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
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
        &format!("°{}", model.weather_unit.as_str()),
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
        layout.hero_rect.x + 22.0,
        layout.hero_rect.center_y(),
        16.0,
        wmo_to_icon(w.code, w.is_day),
        alpha,
    );
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        &model.weather_unit.format_short(w.temp_c),
        &formats.temp_big,
        RectF::new(layout.hero_rect.x + 48.0, layout.hero_rect.y, 68.0, layout.hero_rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let tx = layout.hero_rect.x + 114.0;
    let tw = (layout.unit_btn.x - 12.0 - tx).max(100.0);
    let city_line = if w.offline { format!("{} (caché)", w.city) } else { w.city.clone() };
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        &city_line,
        &formats.label,
        RectF::new(tx, layout.hero_rect.y + 6.0, tw, 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let detail = format!(
        "{}  ·  Sens. {}  ·  {}% hum  ·  {} km/h",
        w.condition,
        model.weather_unit.format_short(w.feels_like_c),
        w.humidity,
        w.wind_kmh
    );
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        &detail,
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
            rect.center_x(),
            rect.center_y() + 1.0,
            6.2,
            wmo_to_icon(h.code, h.is_day),
            alpha,
        );
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.weather_unit.format_short(h.temp_c),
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
        let hi_lo = format!(
            "{}/{}",
            model.weather_unit.format_short(d.max_c),
            model.weather_unit.format_short(d.min_c)
        );
        draw_text(
            dc,
            scratch,
            brush,
            if d.rain_prob >= 40 { ColorRgba::from_hex(0x7DD3FC, alpha) } else { sec_col },
            translucent,
            &format!("{hi_lo}  {}%", d.rain_prob),
            &formats.tiny,
            RectF::new(rect.x, rect.y + 16.0, rect.w, 14.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

pub(super) fn paint_weather_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    icon: WeatherIcon,
    alpha: f32,
) {
    let sun_col = ColorRgba::from_hex(0xFBBF24, alpha);
    let moon_col = ColorRgba::from_hex(0xC7D2FE, alpha);
    let cloud_col = ColorRgba::from_hex(0xE2E8F0, 0.92 * alpha);
    let rain_col = ColorRgba::from_hex(0x38BDF8, 0.95 * alpha);

    match icon {
        WeatherIcon::Sun => {
            let b = set_color(brush, sun_col);
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r * 0.46,
                        radiusY: r * 0.46,
                    },
                    b,
                );
                for k in 0..8 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                    dc.DrawLine(
                        Vector2 { X: cx + ang.cos() * r * 0.65, Y: cy + ang.sin() * r * 0.65 },
                        Vector2 { X: cx + ang.cos() * r * 0.94, Y: cy + ang.sin() * r * 0.94 },
                        b,
                        (r * 0.14).max(1.1),
                        None,
                    );
                }
            }
        }
        WeatherIcon::Moon => unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r * 0.62,
                    radiusY: r * 0.62,
                },
                set_color(brush, moon_col),
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx + r * 0.28, Y: cy - r * 0.18 },
                    radiusX: r * 0.48,
                    radiusY: r * 0.48,
                },
                set_color(brush, ColorRgba::new(0.05, 0.06, 0.10, 0.88 * alpha)),
            );
        },
        WeatherIcon::Partly => {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - r * 0.28, Y: cy - r * 0.22 },
                        radiusX: r * 0.36,
                        radiusY: r * 0.36,
                    },
                    set_color(brush, sun_col),
                );
            }
            paint_cloud_puff(dc, brush, cx + r * 0.10, cy + r * 0.16, r * 0.72, cloud_col);
        }
        WeatherIcon::Cloud => paint_cloud_puff(dc, brush, cx, cy + r * 0.08, r * 0.85, cloud_col),
        WeatherIcon::Rain => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.08, r * 0.78, cloud_col);
            let rb = set_color(brush, rain_col);
            for dx in [-0.32f32, 0.0, 0.32] {
                let x = cx + dx * r;
                unsafe {
                    dc.DrawLine(
                        Vector2 { X: x, Y: cy + r * 0.38 },
                        Vector2 { X: x - r * 0.12, Y: cy + r * 0.76 },
                        rb,
                        (r * 0.13).max(1.1),
                        None,
                    );
                }
            }
        }
        WeatherIcon::Storm => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.10, r * 0.78, cloud_col);
            let bolt = set_color(brush, sun_col);
            unsafe {
                dc.DrawLine(
                    Vector2 { X: cx + r * 0.08, Y: cy + r * 0.26 },
                    Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 },
                    Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 },
                    Vector2 { X: cx - r * 0.10, Y: cy + r * 0.88 },
                    bolt,
                    (r * 0.16).max(1.3),
                    None,
                );
            }
        }
    }
}

fn paint_cloud_puff(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(cx - r * 0.72, cy - r * 0.12, r * 1.44, r * 0.56), r * 0.28),
            b,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx - r * 0.22, Y: cy - r * 0.14 },
                radiusX: r * 0.40,
                radiusY: r * 0.36,
            },
            b,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx + r * 0.26, Y: cy - r * 0.04 },
                radiusX: r * 0.30,
                radiusY: r * 0.28,
            },
            b,
        );
    }
}
