//! Right pane of Minimalist Home: open weather, shelf/gamebar pill, clipboard pill,
//! and recent clip toast pill. Uses `text_buf` to avoid per-frame `String` allocations.

use std::fmt::Write;

use ailand_core::{wmo_to_icon, ColorRgba, ExpandedAction, ExpandedButtons, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use crate::d2d::TextFormats;
use crate::draw::{draw_text, rounded_rect, set_color};
use crate::views::weather_icon::paint_weather_icon;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_home_right_pane(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    moon_geom: &ID2D1PathGeometry,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    btns: &ExpandedButtons,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    if model.effective_mod_weather() {
        if let Some(ref w) = model.weather {
            paint_weather_icon(
                dc,
                brush,
                moon_geom,
                btns.weather_box.x + 14.0,
                btns.weather_box.center_y(),
                9.5,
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
                &formats.weather_hero,
                RectF::new(btns.weather_box.x + 28.0, btns.weather_box.y, 56.0, btns.weather_box.h),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc,
                scratch,
                brush,
                sec_col,
                translucent,
                &w.city,
                &formats.tiny,
                RectF::new(
                    btns.weather_box.x + 88.0,
                    btns.weather_box.y,
                    (btns.weather_box.w - 90.0).max(24.0),
                    btns.weather_box.h,
                ),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
        } else {
            draw_text(
                dc,
                scratch,
                brush,
                sec_col,
                translucent,
                "Ver clima",
                &formats.label,
                btns.weather_box,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
    } else {
        draw_text(
            dc,
            scratch,
            brush,
            prim_col.with_alpha(0.92 * alpha),
            translucent,
            &model.clock_text,
            &formats.title,
            btns.weather_box,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    let show_top_pill = if model.media.has_media {
        model.settings.mod_shelf
    } else {
        model.settings.mod_gaming
    };
    if show_top_pill {
        let top_hov = model.hovered_action
            == Some(if model.media.has_media {
                ExpandedAction::HomeOpenShelf
            } else {
                ExpandedAction::OpenGameBar
            });
        text_buf.clear();
        if model.media.has_media {
            if model.shelf_items.is_empty() {
                text_buf.push_str("Estante");
            } else {
                let _ = write!(text_buf, "Estante · {}", model.shelf_items.len());
            }
        } else {
            text_buf.push_str("Game Bar");
        }
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(btns.right_pill_top, 14.0),
                set_color(
                    brush,
                    ColorRgba::new(1.0, 1.0, 1.0, if top_hov { 0.13 * alpha } else { 0.068 * alpha }),
                ),
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            prim_col.with_alpha(0.90 * alpha),
            false,
            text_buf,
            &formats.chip,
            RectF::new(
                btns.right_pill_top.x + 12.0,
                btns.right_pill_top.y,
                btns.right_pill_top.w - 24.0,
                btns.right_pill_top.h,
            ),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    if model.effective_mod_clipboard() {
        if model.media.has_media {
            if let Some(ref clip) = model.recent_clip {
                paint_recent_clip_pill(
                    dc,
                    brush,
                    scratch,
                    text_buf,
                    formats,
                    btns.right_pill_bottom,
                    &clip.preview_line(),
                    model.settings.mod_shelf,
                    alpha,
                    prim_col,
                    sec_col,
                );
            } else {
                let bot_hov = model.hovered_action == Some(ExpandedAction::HomeOpenClipboard);
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(btns.right_pill_bottom, 13.0),
                        set_color(
                            brush,
                            ColorRgba::new(1.0, 1.0, 1.0, if bot_hov { 0.13 * alpha } else { 0.068 * alpha }),
                        ),
                    );
                }
                text_buf.clear();
                if model.clipboard_items.is_empty() {
                    text_buf.push_str("Portapapeles");
                } else {
                    let _ = write!(text_buf, "Portapapeles · {}", model.clipboard_items.len());
                }
                draw_text(
                    dc,
                    scratch,
                    brush,
                    sec_col.with_alpha(0.82 * alpha),
                    false,
                    text_buf,
                    &formats.sub,
                    RectF::new(
                        btns.right_pill_bottom.x + 12.0,
                        btns.right_pill_bottom.y,
                        btns.right_pill_bottom.w - 24.0,
                        btns.right_pill_bottom.h,
                    ),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
            }
        } else {
            let bot_hov = model.hovered_action == Some(ExpandedAction::HomeOpenClipboard);
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(btns.right_pill_bottom, 13.0),
                    set_color(
                        brush,
                        ColorRgba::new(1.0, 1.0, 1.0, if bot_hov { 0.13 * alpha } else { 0.068 * alpha }),
                    ),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col.with_alpha(0.88 * alpha),
                false,
                "Portapapeles",
                &formats.chip,
                RectF::new(
                    btns.right_pill_bottom.x + 12.0,
                    btns.right_pill_bottom.y,
                    btns.right_pill_bottom.w - 24.0,
                    btns.right_pill_bottom.h,
                ),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
    }

    paint_home_audio_chips(dc, brush, scratch, text_buf, formats, btns, model, alpha, prim_col, sec_col);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_home_audio_chips(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    btns: &ExpandedButtons,
    model: &IslandModel,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) {
    let sa = &model.sys_audio;
    let (vol_r, br_opt, out_r) = btns.audio_chips(sa.brightness_pct.is_some());

    // Volume chip (hover+wheel adjusts volume, click toggles mute)
    let vol_hov = model.hovered_action == Some(ExpandedAction::HomeToggleVolMute);
    let vol_tint = if sa.muted {
        ColorRgba::from_hex(0xEF4444, if vol_hov { 0.28 } else { 0.16 } * alpha)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, if vol_hov { 0.15 } else { 0.075 } * alpha)
    };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(vol_r, 12.0), set_color(brush, vol_tint));
    }
    text_buf.clear();
    if sa.muted {
        text_buf.push_str("🔇 OFF");
    } else {
        let pct = (sa.volume.clamp(0.0, 1.0) * 100.0).round() as i32;
        let _ = write!(text_buf, "♪ {pct}%");
    }
    let _ = draw_text(
        dc,
        scratch,
        brush,
        if sa.muted { ColorRgba::from_hex(0xFCA5A5, alpha) } else { prim_col.with_alpha(0.92 * alpha) },
        false,
        text_buf,
        &formats.tiny,
        vol_r,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );

    // Optional brightness chip (laptops/monitors supporting PBT_POWERSETTINGCHANGE)
    if let (Some(br_r), Some(pct)) = (br_opt, sa.brightness_pct) {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(br_r, 12.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075 * alpha)),
            );
        }
        text_buf.clear();
        let _ = write!(text_buf, "☀ {pct}%");
        let _ = draw_text(
            dc,
            scratch,
            brush,
            sec_col.with_alpha(0.90 * alpha),
            false,
            text_buf,
            &formats.tiny,
            br_r,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
    }

    // Audio output chip (hover+wheel or click cycles output without closing Expanded)
    let out_hov = model.hovered_action == Some(ExpandedAction::HomeCycleAudioOut);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(out_r, 12.0),
            set_color(
                brush,
                ColorRgba::from_hex(0x38BDF8, if out_hov { 0.24 } else { 0.11 } * alpha),
            ),
        );
    }
    let short_out = if sa.device_name.is_empty() {
        "Salida"
    } else {
        match sa.device_icon {
            ailand_core::AudioDeviceIcon::Headphones => "Audíf.",
            ailand_core::AudioDeviceIcon::Tv => "TV/HDMI",
            ailand_core::AudioDeviceIcon::Speaker => "Bocinas",
        }
    };
    let _ = draw_text(
        dc,
        scratch,
        brush,
        prim_col.with_alpha(0.92 * alpha),
        false,
        short_out,
        &formats.tiny,
        out_r,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_recent_clip_pill(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    rect: RectF,
    preview: &str,
    show_shelf: bool,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
) {
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(rect, 13.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075 * alpha)),
        );
    }
    text_buf.clear();
    let _ = write!(text_buf, "Clip: {preview}");
    let text_right_pad = if show_shelf { 72.0 } else { 36.0 };
    let _ = draw_text(
        dc,
        scratch,
        brush,
        prim,
        false,
        text_buf,
        &formats.tiny,
        RectF::new(rect.x + 10.0, rect.y, (rect.w - text_right_pad).max(40.0), rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
    let close_r = RectF::new(rect.right() - 22.0, rect.center_y() - 9.0, 18.0, 18.0);
    if show_shelf {
        let shelf_r = RectF::new(close_r.x - 36.0, rect.center_y() - 9.0, 34.0, 18.0);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(shelf_r, 6.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)),
            );
        }
        let _ = draw_text(dc, scratch, brush, sec, false, "+Est", &formats.tiny, shelf_r, DWRITE_TEXT_ALIGNMENT_CENTER);
    }
    let _ = draw_text(dc, scratch, brush, sec, false, "×", &formats.sub, close_r, DWRITE_TEXT_ALIGNMENT_CENTER);
}
