//! Left pane of Minimalist Home: active media (cover, aura, multi-session switcher, seek bar
//! with mm:ss, controls, inline expanded lyrics + offset) or idle clock.

use std::fmt::Write;

use ailand_core::{ColorRgba, ExpandedAction, ExpandedButtons, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::{BrushCache, CachedBitmap, TextFormats};
use crate::draw::{draw_text, paint_rounded_bitmap, paint_rounded_bitmap_cached, rounded_rect, set_color};

use super::controls::paint_minimal_media_btn;
use super::widgets::paint_recent_clip_pill;

fn fmt_mm_ss(out: &mut String, ms: u64) {
    out.clear();
    let total_sec = ms / 1000;
    let mins = total_sec / 60;
    let secs = total_sec % 60;
    let _ = write!(out, "{mins}:{secs:02}");
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_home_media(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    btns: &ExpandedButtons,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
    artwork: Option<&CachedBitmap>,
) -> Result<()> {
    // Expanded lyrics mode replaces the cover/seek area completely (zero overlap).
    if model.lyrics_expanded {
        let lx = pill.x + 18.0;
        let lw = (btns.divider_x - 16.0 - lx).max(120.0);

        // Tiny 18x18 artwork badge (NO large cover behind lyrics)
        let mini_r = RectF::new(lx, pill.y + 47.0, 18.0, 18.0);
        if let Some(cb) = artwork {
            if let Some(ref bb) = cb.brush {
                paint_rounded_bitmap_cached(dc, &cb.bmp, bb, mini_r, 5.0, alpha);
            } else {
                let _ = paint_rounded_bitmap(dc, &cb.bmp, mini_r, 5.0, alpha);
            }
        } else {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(mini_r, 5.0),
                    set_color(brush, accent_col.with_alpha(0.28 * alpha)),
                );
            }
            draw_text(dc, scratch, brush, prim_col, false, "♪", &formats.tiny, mini_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }

        text_buf.clear();
        let _ = write!(text_buf, "{} · {:+.1}s", model.media.title, model.lyric_offset_ms as f32 / 1000.0);
        let title_x = mini_r.right() + 6.0;
        draw_text(
            dc, scratch, brush, sec_col, false, text_buf, &formats.tiny,
            RectF::new(title_x, btns.lyrics_back_btn.y, (btns.lyrics_back_btn.x - 8.0 - title_x).max(48.0), btns.lyrics_back_btn.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let back_hov = model.hovered_action == Some(ExpandedAction::MediaToggleLyricsView);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(btns.lyrics_back_btn, 7.0),
                set_color(brush, accent_col.with_alpha(if back_hov { 0.44 } else { 0.24 } * alpha)),
            );
        }
        draw_text(dc, scratch, brush, prim_col, false, "Volver", &formats.tiny, btns.lyrics_back_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;

        // Subtle hairline separating lyrics header from centered viewport
        unsafe {
            dc.FillRectangle(
                &crate::draw::to_d2d_rect(RectF::new(lx, pill.y + 71.0, lw, 1.0)),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)),
            );
        }

        let (prev_l, cur_l, next_l) = model.surrounding_lyric_lines();
        if prev_l.is_some() || cur_l.is_some() || next_l.is_some() {
            if let Some(ref p) = prev_l {
                draw_text(dc, scratch, brush, sec_col.with_alpha(0.54 * alpha), translucent, p, &formats.tiny, RectF::new(lx + 4.0, pill.y + 77.0, lw - 8.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            if let Some(ref c) = cur_l {
                let cur_box = RectF::new(lx, pill.y + 99.0, lw, 26.0);
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(cur_box, 8.0),
                        set_color(brush, accent_col.with_alpha(0.16 * alpha)),
                    );
                }
                draw_text(dc, scratch, brush, prim_col, translucent, c, &formats.label, RectF::new(lx + 8.0, pill.y + 99.0, lw - 16.0, 26.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            if let Some(ref n) = next_l {
                draw_text(dc, scratch, brush, sec_col.with_alpha(0.68 * alpha), translucent, n, &formats.sub, RectF::new(lx + 4.0, pill.y + 130.0, lw - 8.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
        } else {
            draw_text(dc, scratch, brush, sec_col, translucent, "Sin letras sincronizadas para esta pista", &formats.sub, RectF::new(lx + 4.0, pill.y + 99.0, lw - 8.0, 26.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }

        for (delta, r) in btns.lyric_offset_btns {
            let hov = model.hovered_action == Some(ExpandedAction::MediaLyricOffset(delta));
            let lbl = match delta { -500 => "−0.5s", -100 => "−0.1s", 0 => "0s", 100 => "+0.1s", _ => "+0.5s" };
            let active = delta == 0 && model.lyric_offset_ms == 0;
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(r, 7.0),
                    set_color(brush, if active { accent_col.with_alpha(0.30 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.18 } else { 0.07 } * alpha) }),
                );
            }
            draw_text(dc, scratch, brush, if hov || active { prim_col } else { sec_col }, false, lbl, &formats.tiny, r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }
        return Ok(());
    }

    // Soft atmospheric aura glow directly behind album cover (NO grey card!)
    brushes.fill_soft_spot(
        dc, pill, 24.0, btns.cover_rect.center_x(), btns.cover_rect.center_y(), 66.0, 66.0, accent_col, 0.34 * alpha,
    )?;

    if let Some(cb) = artwork {
        if let Some(ref bb) = cb.brush {
            paint_rounded_bitmap_cached(dc, &cb.bmp, bb, btns.cover_rect, 12.0, alpha);
        } else {
            let _ = paint_rounded_bitmap(dc, &cb.bmp, btns.cover_rect, 12.0, alpha);
        }
    } else {
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(btns.cover_rect, 12.0), set_color(brush, accent_col.with_alpha(0.28 * alpha)));
        }
        draw_text(dc, scratch, brush, prim_col, false, "♪", &formats.title, btns.cover_rect, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    let tx = btns.seek_bar.x;
    let tw = btns.seek_bar.w;

    let has_multi_sess = model.media.session_count > 1;
    let title_w = if has_multi_sess {
        (btns.source_pill.x - 6.0 - tx).max(40.0)
    } else {
        tw
    };
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        &model.media.title,
        &formats.song_title,
        RectF::new(tx, btns.cover_rect.y, title_w, 20.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    if has_multi_sess {
        let hov = model.hovered_action == Some(ExpandedAction::MediaNextSession);
        text_buf.clear();
        let _ = write!(
            text_buf,
            "{}/{}",
            model.media.active_session_idx + 1,
            model.media.session_count
        );
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(btns.source_pill, 7.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.20 } else { 0.09 } * alpha)),
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            if hov { prim_col } else { sec_col },
            false,
            text_buf,
            &formats.tiny,
            btns.source_pill,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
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
        RectF::new(tx, btns.cover_rect.y + 20.0, tw, 17.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    // Sleek interactive thin progress slider with white circular knob + mm:ss timestamps
    let pos_ms = model.effective_position_ms();
    let dur_ms = model.media.duration_ms;
    let prog = if dur_ms > 0 {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let track_y = btns.seek_bar.y + 3.0;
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
                radiusX: 3.4,
                radiusY: 3.4,
            },
            set_color(brush, prim_col),
        );
    }

    if dur_ms > 0 {
        let ts_y = track_y + 4.0;
        fmt_mm_ss(text_buf, pos_ms.min(dur_ms));
        draw_text(
            dc,
            scratch,
            brush,
            sec_col.with_alpha(0.75 * alpha),
            false,
            text_buf,
            &formats.tiny,
            RectF::new(tx, ts_y, 44.0, 11.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        fmt_mm_ss(text_buf, dur_ms);
        draw_text(
            dc,
            scratch,
            brush,
            sec_col.with_alpha(0.75 * alpha),
            false,
            text_buf,
            &formats.tiny,
            RectF::new(tx + tw - 44.0, ts_y, 44.0, 11.0),
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
    }

    // Borderless Prev/Next + solid white Play/Pause + compact Lyrics toggle (no crowded vol -/+)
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

    let lyr_hov = model.hovered_action == Some(ExpandedAction::MediaToggleLyricsView);
    let has_lyr = !model.media.lyrics.is_empty();
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(btns.lyrics_btn, 8.0),
            set_color(
                brush,
                if has_lyr {
                    accent_col.with_alpha(if lyr_hov { 0.36 } else { 0.18 } * alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, if lyr_hov { 0.16 } else { 0.06 } * alpha)
                },
            ),
        );
    }
    draw_text(
        dc,
        scratch,
        brush,
        if lyr_hov || has_lyr { prim_col } else { sec_col },
        false,
        "♪ Letra",
        &formats.tiny,
        btns.lyrics_btn,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_home_idle_left(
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
            text_buf,
            formats,
            idle_clip,
            &clip.preview_line(),
            alpha,
            prim_col,
            sec_col,
        );
    }
    Ok(())
}
