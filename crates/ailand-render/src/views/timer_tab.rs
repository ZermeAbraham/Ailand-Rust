//! Dynamic `HubTab::Timer` expanded view (visible ONLY while an Express Timer is active).
//! Uses the sleek glowing track bar with zero `dc.PushLayer` calls.

use ailand_core::{ColorRgba, ExpandedAction, IslandModel, RectF, TimerTabLayout};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER;

use crate::d2d::TextFormats;
use super::glow_bar::paint_glow_track_bar;
use super::{draw_text, rounded_rect, set_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_timer_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    pill: RectF,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let Some(ref timer) = model.express_timer else {
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            "Sin temporizador activo",
            &formats.label,
            RectF::new(pill.x + 24.0, pill.y + 70.0, pill.w - 48.0, 40.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        return Ok(());
    };

    let accent = if timer.paused {
        ColorRgba::from_hex(0x94A3B8, 1.0)
    } else {
        ColorRgba::from_hex(0xF59E0B, 1.0)
    };

    let card_r = RectF::new(pill.center_x() - 172.0, pill.y + 50.0, 344.0, 82.0);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(card_r, 18.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.055 * alpha)),
        );
        dc.DrawRoundedRectangle(
            &rounded_rect(card_r, 18.0),
            set_color(brush, accent.with_alpha(0.28 * alpha)),
            1.0,
            None,
        );
    }

    let time_str = timer.formatted();
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        &time_str,
        &formats.weather_hero,
        RectF::new(card_r.x, card_r.y + 8.0, card_r.w, 34.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let sub = if timer.paused {
        format!("{} · En pausa", timer.label)
    } else {
        timer.label.clone()
    };
    draw_text(
        dc,
        scratch,
        brush,
        if timer.paused { sec_col } else { accent.with_alpha(0.92 * alpha) },
        translucent,
        &sub,
        &formats.chip,
        RectF::new(card_r.x + 12.0, card_r.y + 40.0, card_r.w - 24.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let track = RectF::new(card_r.x + 24.0, card_r.bottom() - 16.0, card_r.w - 48.0, 5.5);
    paint_glow_track_bar(
        dc,
        brush,
        track,
        model.live_display_level,
        accent,
        if timer.paused { 0.0 } else { model.live_pulse },
        alpha,
        true,
    );

    let lay = TimerTabLayout::for_pill(pill);
    let pause_label = if timer.paused { "Reanudar" } else { "Pausar" };
    let btns = [
        (lay.pause_btn, ExpandedAction::TimerTogglePause, pause_label, accent),
        (lay.add_min_btn, ExpandedAction::TimerAddMinute, "+1 min", ColorRgba::from_hex(0x38BDF8, 1.0)),
        (lay.stop_btn, ExpandedAction::TimerStop, "Detener", ColorRgba::from_hex(0xEF4444, 1.0)),
    ];
    for (r, act, lbl, col) in btns {
        let hov = model.hovered_action == Some(act);
        let bg_a = if hov { 0.30 } else { 0.16 };
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(r, 10.0),
                set_color(brush, col.with_alpha(bg_a * alpha)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(r, 10.0),
                set_color(brush, col.with_alpha((if hov { 0.78 } else { 0.42 }) * alpha)),
                1.0,
                None,
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            false,
            lbl,
            &formats.chip,
            r,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}
