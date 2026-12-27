//! Boxless Minimalist Home Split Canvas matching Python `MinimalHubWidget` (NO grey card boxes!).

use ailand_core::{wmo_to_icon, ColorRgba, ExpandedAction, ExpandedButtons, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use super::weather::paint_weather_icon;
use super::{
    draw_text, paint_rounded_bitmap, paint_soft_spot, rounded_rect, set_color, to_d2d_rect,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_home_boxless(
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
    artwork: Option<&ID2D1Bitmap1>,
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
        // Soft atmospheric aura glow directly behind the album cover (NO grey card!)
        paint_soft_spot(
            dc,
            pill,
            24.0,
            btns.cover_rect.center_x(),
            btns.cover_rect.center_y(),
            66.0,
            66.0,
            accent_col,
            0.34 * alpha,
        )?;
        if let Some(bmp) = artwork {
            let _ = paint_rounded_bitmap(dc, bmp, btns.cover_rect, 12.0, alpha);
        } else {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(btns.cover_rect, 12.0),
                    set_color(brush, accent_col.with_alpha(0.28 * alpha)),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col,
                false,
                "♪",
                &formats.title,
                btns.cover_rect,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }

        let tx = btns.seek_bar.x;
        let tw = btns.seek_bar.w;
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.media.title,
            &formats.song_title,
            RectF::new(tx, btns.cover_rect.y + 1.0, tw, 21.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let sub = if !model.media.artist.is_empty() {
            model.media.artist.as_str()
        } else {
            "Música"
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            sub,
            &formats.sub,
            RectF::new(tx, btns.cover_rect.y + 21.0, tw, 17.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        // Sleek interactive thin progress slider with white circular knob
        let pos_ms = model.effective_position_ms();
        let prog = if model.media.duration_ms > 0 {
            (pos_ms as f32 / model.media.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let track_y = btns.seek_bar.center_y() - 1.0;
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(tx, track_y, tw, 2.2), 1.1),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.18 * alpha)),
            );
            let fill_w = (tw * prog).max(0.0);
            if fill_w > 1.0 {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(tx, track_y, fill_w, 2.2), 1.1),
                    set_color(brush, prim_col),
                );
            }
            let kx = tx + fill_w;
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: kx, Y: track_y + 1.1 },
                    radiusX: 3.6,
                    radiusY: 3.6,
                },
                set_color(brush, prim_col),
            );
        }

        // Borderless Prev/Next + High-contrast solid white circular Play/Pause
        paint_minimal_media_btn(
            dc,
            brush,
            btns.media_prev,
            ExpandedAction::MediaPrev,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaPrev),
            alpha,
        );
        paint_minimal_media_btn(
            dc,
            brush,
            btns.media_play,
            ExpandedAction::MediaPlayPause,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaPlayPause),
            alpha,
        );
        paint_minimal_media_btn(
            dc,
            brush,
            btns.media_next,
            ExpandedAction::MediaNext,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaNext),
            alpha,
        );
    } else {
        // Idle left pane: large crisp clock + subtle weather & optional recent clip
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
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            &format!(
                "{} · {}",
                if model.media.has_media { "Pausado" } else { "Sin reproducción" },
                model.theme.label()
            ),
            &formats.sub,
            RectF::new(pill.x + 20.0, pill.y + 98.0, 240.0, 20.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if let Some(ref clip) = model.recent_clip {
            let idle_clip = RectF::new(
                pill.x + 18.0,
                pill.bottom() - 48.0,
                btns.divider_x - 16.0 - (pill.x + 18.0),
                26.0,
            );
            paint_recent_clip_pill(
                dc,
                brush,
                scratch,
                formats,
                idle_clip,
                &clip.preview_line(),
                alpha,
                prim_col,
                sec_col,
            );
        }
    }

    // Right pane: Open weather (only when mod_weather is enabled) + quick pills
    if model.settings.mod_weather {
        if let Some(ref w) = model.weather {
            paint_weather_icon(
                dc,
                brush,
                btns.weather_box.x + 14.0,
                btns.weather_box.center_y(),
                9.5,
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
                &formats.weather_hero,
                RectF::new(btns.weather_box.x + 32.0, btns.weather_box.y, 56.0, btns.weather_box.h),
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
                    btns.weather_box.x + 78.0,
                    btns.weather_box.y,
                    btns.weather_box.w - 80.0,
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

    let show_top_pill = !model.media.has_media || model.settings.mod_shelf;
    if show_top_pill {
        let top_hov = model.hovered_action
            == Some(if model.media.has_media {
                ExpandedAction::HomeOpenShelf
            } else {
                ExpandedAction::OpenGameBar
            });
        let top_label = if model.media.has_media {
            if model.shelf_items.is_empty() {
                "Estante".to_string()
            } else {
                format!("Estante · {}", model.shelf_items.len())
            }
        } else {
            "Game Bar".to_string()
        };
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
            &top_label,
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

    if model.settings.mod_clipboard {
        if model.media.has_media {
            if let Some(ref clip) = model.recent_clip {
                paint_recent_clip_pill(
                    dc,
                    brush,
                    scratch,
                    formats,
                    btns.right_pill_bottom,
                    &clip.preview_line(),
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
                            ColorRgba::new(
                                1.0,
                                1.0,
                                1.0,
                                if bot_hov { 0.13 * alpha } else { 0.068 * alpha },
                            ),
                        ),
                    );
                }
                let clip_lbl = if model.clipboard_items.is_empty() {
                    "Portapapeles".to_string()
                } else {
                    format!("Portapapeles · {}", model.clipboard_items.len())
                };
                draw_text(
                    dc,
                    scratch,
                    brush,
                    sec_col.with_alpha(0.82 * alpha),
                    false,
                    &clip_lbl,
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
                        ColorRgba::new(
                            1.0,
                            1.0,
                            1.0,
                            if bot_hov { 0.13 * alpha } else { 0.068 * alpha },
                        ),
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

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_recent_clip_pill(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    rect: RectF,
    preview: &str,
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
    let _ = draw_text(
        dc,
        scratch,
        brush,
        prim,
        false,
        &format!("Clip: {preview}"),
        &formats.tiny,
        RectF::new(rect.x + 10.0, rect.y, rect.w - 72.0, rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
    let close_r = RectF::new(rect.right() - 22.0, rect.center_y() - 9.0, 18.0, 18.0);
    let shelf_r = RectF::new(close_r.x - 36.0, rect.center_y() - 9.0, 34.0, 18.0);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(shelf_r, 6.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)),
        );
    }
    let _ = draw_text(
        dc,
        scratch,
        brush,
        sec,
        false,
        "+Est",
        &formats.tiny,
        shelf_r,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );
    let _ = draw_text(
        dc,
        scratch,
        brush,
        sec,
        false,
        "×",
        &formats.sub,
        close_r,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_minimal_media_btn(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    kind: ExpandedAction,
    is_playing: bool,
    hovered: bool,
    alpha: f32,
) {
    let is_play = kind == ExpandedAction::MediaPlayPause;
    if is_play {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: rect.center_x(), Y: rect.center_y() },
                    radiusX: rect.w * 0.5,
                    radiusY: rect.h * 0.5,
                },
                set_color(
                    brush,
                    ColorRgba::new(1.0, 1.0, 1.0, if hovered { 0.92 * alpha } else { 0.98 * alpha }),
                ),
            );
        }
    } else if hovered {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: rect.center_x(), Y: rect.center_y() },
                    radiusX: rect.w * 0.5,
                    radiusY: rect.h * 0.5,
                },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha)),
            );
        }
    }
    let fg = if is_play {
        set_color(brush, ColorRgba::new(0.05, 0.05, 0.07, alpha))
    } else {
        set_color(brush, ColorRgba::new(0.96, 0.97, 0.99, 0.94 * alpha))
    };
    let cx = rect.center_x();
    let cy = rect.center_y();
    unsafe {
        match kind {
            ExpandedAction::MediaPlayPause if is_playing => {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 4.4, cy - 5.4, 2.8, 10.8), 1.0),
                    fg,
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx + 1.6, cy - 5.4, 2.8, 10.8), 1.0),
                    fg,
                );
            }
            ExpandedAction::MediaPlayPause => {
                for k in 0..5 {
                    let t = k as f32 / 4.0;
                    let h = 11.2 * (1.0 - t * 0.80);
                    dc.FillRectangle(
                        &to_d2d_rect(RectF::new(cx - 3.6 + t * 7.2, cy - h * 0.5, 2.0, h)),
                        fg,
                    );
                }
            }
            ExpandedAction::MediaPrev => {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 5.0, cy - 4.5, 2.0, 9.0), 0.8),
                    fg,
                );
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(
                        &to_d2d_rect(RectF::new(cx + 3.0 - t * 5.2, cy - h * 0.5, 1.8, h)),
                        fg,
                    );
                }
            }
            ExpandedAction::MediaNext => {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx + 3.0, cy - 4.5, 2.0, 9.0), 0.8),
                    fg,
                );
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(
                        &to_d2d_rect(RectF::new(cx - 4.8 + t * 5.2, cy - h * 0.5, 1.8, h)),
                        fg,
                    );
                }
            }
            _ => {}
        }
    }
}
