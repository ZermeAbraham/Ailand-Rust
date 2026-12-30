//! Boxless `HubTab::Discord` (`524×198`) and optional `GameBarTab::Discord` views.
//! Shares 100% of `model.discord` state — 0 extra RAM or threads.

use std::fmt::Write;

use ailand_core::{
    ColorRgba, DiscordModel, DiscordStatus, DiscordTabLayout, ExpandedAction, IslandModel, RectF,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;

use super::{draw_text, rounded_rect, set_color};

const BLURPLE: u32 = 0x5865F2;
const GREEN_OK: u32 = 0x22C55E;
const RED_WARN: u32 = 0xEF4444;
const AMBER: u32 = 0xF59E0B;

fn status_dot_color(d: &DiscordModel, alpha: f32) -> ColorRgba {
    match &d.status {
        DiscordStatus::Connected if d.in_call => ColorRgba::from_hex(GREEN_OK, alpha),
        DiscordStatus::Connected => ColorRgba::from_hex(BLURPLE, alpha),
        DiscordStatus::Connecting => ColorRgba::from_hex(AMBER, alpha),
        DiscordStatus::NeedsAuth => ColorRgba::from_hex(AMBER, alpha),
        DiscordStatus::Error(_) => ColorRgba::from_hex(RED_WARN, alpha),
        DiscordStatus::Disconnected | DiscordStatus::DiscordClosed => {
            ColorRgba::from_hex(0x94A3B8, 0.72 * alpha)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_discord_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &TextFormats,
    pill: RectF,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
) -> Result<()> {
    let d = &model.discord;
    let lay = DiscordTabLayout::for_pill(pill);
    let dot_col = status_dot_color(d, alpha);

    // Header row: status dot + channel/status title + Refresh & Focus buttons
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: pill.x + 24.0, Y: pill.y + 58.0 },
                radiusX: 4.5,
                radiusY: 4.5,
            },
            set_color(brush, dot_col),
        );
    }
    let headline = if d.in_call && !d.channel_name.is_empty() {
        text_buf.clear();
        let _ = write!(text_buf, "🔊 {}", d.channel_name);
        text_buf.as_str()
    } else {
        d.status_label()
    };
    draw_text(
        dc,
        scratch,
        brush,
        prim,
        translucent,
        headline,
        &f.label,
        RectF::new(pill.x + 35.0, pill.y + 46.0, lay.refresh_btn.x - pill.x - 42.0, 24.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    for (rect, lbl, act) in [
        (lay.refresh_btn, "Actualizar", ExpandedAction::DiscordRefresh),
        (lay.focus_btn, "Abrir", ExpandedAction::DiscordLaunchOrFocus),
    ] {
        let hov = model.hovered_action == Some(act);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(rect, 8.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.16 } else { 0.08 } * alpha)),
            );
        }
        draw_text(dc, scratch, brush, prim, false, lbl, &f.tiny, rect, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    // Center zone: participants (in call) | quick-join channels | auth/launch CTA
    if d.in_call && !d.participants.is_empty() {
        let count = d.participants.len().min(5);
        let gap = 8.0;
        let cw = ((pill.w - 36.0 - gap * (count.saturating_sub(1)) as f32) / count as f32).clamp(62.0, 92.0);
        let mut cx = pill.x + 18.0;
        let cy = pill.y + 84.0;
        for p in d.participants.iter().take(count) {
            let chip = RectF::new(cx, cy, cw, 54.0);
            let ring_col = if p.speaking {
                ColorRgba::from_hex(GREEN_OK, 0.95 * alpha)
            } else {
                ColorRgba::new(1.0, 1.0, 1.0, 0.12 * alpha)
            };
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(chip, 11.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06 * alpha)));
                dc.DrawRoundedRectangle(&rounded_rect(chip, 11.0), set_color(brush, ring_col), if p.speaking { 1.6 } else { 0.8 }, None);
            }
            let mut init_buf = [0u8; 4];
            let init_str = p
                .name
                .chars()
                .next()
                .map(|c| {
                    let up = c.to_uppercase().next().unwrap_or(c);
                    up.encode_utf8(&mut init_buf) as &str
                })
                .unwrap_or("?");
            draw_text(dc, scratch, brush, prim, false, init_str, &f.title, RectF::new(chip.x, chip.y + 6.0, chip.w, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let flag = if p.deaf { " 🔇" } else if p.muted { " ·M" } else { "" };
            text_buf.clear();
            for ch in p.name.chars().take(10) {
                text_buf.push(ch);
            }
            text_buf.push_str(flag);
            draw_text(dc, scratch, brush, sec, false, text_buf, &f.tiny, RectF::new(chip.x + 4.0, chip.y + 30.0, chip.w - 8.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            cx += cw + gap;
        }
    } else if matches!(d.status, DiscordStatus::Connected) && !d.channels.is_empty() {
        let idx = d.selected_channel_idx.min(d.channels.len() - 1);
        let ch = &d.channels[idx];
        let multi = d.channels.len() > 1;
        if multi {
            for (btn, glyph, act) in [
                (lay.prev_chan_btn, "‹", ExpandedAction::DiscordPrevChannel),
                (lay.next_chan_btn, "›", ExpandedAction::DiscordNextChannel),
            ] {
                let hov = model.hovered_action == Some(act);
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(btn, 10.0),
                        set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.16 } else { 0.06 } * alpha)),
                    );
                }
                draw_text(dc, scratch, brush, if hov { prim } else { sec }, false, glyph, &f.title, btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
        }
        let card = lay.channel_card;
        let hov = model.hovered_action == Some(ExpandedAction::DiscordJoinChannel(0));
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(card, 12.0),
                set_color(brush, ColorRgba::from_hex(BLURPLE, if hov { 0.30 } else { 0.14 } * alpha)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(card, 12.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.24 } else { 0.12 } * alpha)),
                1.0,
                None,
            );
        }
        text_buf.clear();
        let _ = write!(text_buf, "🔊 {}", ch.channel_name);
        draw_text(
            dc,
            scratch,
            brush,
            prim,
            translucent,
            text_buf,
            &f.label,
            RectF::new(card.x + 12.0, card.y + 8.0, card.w - 24.0, 22.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        text_buf.clear();
        if multi {
            let _ = write!(text_buf, "{}  ·  {}/{}  ·  Rueda para cambiar", ch.guild_name, idx + 1, d.channels.len());
        } else {
            let _ = write!(text_buf, "{}  ·  Pulsa para unirte", ch.guild_name);
        }
        draw_text(
            dc,
            scratch,
            brush,
            sec,
            false,
            text_buf,
            &f.tiny,
            RectF::new(card.x + 12.0, card.y + 30.0, card.w - 24.0, 18.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    } else {
        let (cta_lbl, hint) = match &d.status {
            DiscordStatus::NeedsAuth => ("Autorizar Discord RPC", "Configura Client ID y Secret en Integraciones"),
            DiscordStatus::DiscordClosed => ("Abrir Discord minimizado", "Pulsa para iniciar Discord y conectar voz"),
            DiscordStatus::Connecting => ("Conectando…", "Estableciendo canal Named Pipe local"),
            _ if !d.status_hint.is_empty() => ("Conectar / Autorizar", d.status_hint.as_str()),
            _ => ("Autorizar Discord RPC", "0 hilos y 0 MB en reposo"),
        };
        let hov = model.hovered_action == Some(ExpandedAction::DiscordAuthorize);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(lay.center_cta_btn, 10.0),
                set_color(brush, ColorRgba::from_hex(BLURPLE, if hov { 0.62 } else { 0.42 } * alpha)),
            );
        }
        draw_text(dc, scratch, brush, prim, false, cta_lbl, &f.chip, lay.center_cta_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        draw_text(dc, scratch, brush, sec, false, hint, &f.tiny, RectF::new(pill.x + 18.0, lay.center_cta_btn.bottom() + 4.0, pill.w - 36.0, 16.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    // Bottom 4-button voice control bar
    let join_lbl = if d.in_call { "Colgar" } else { "Unirme" };
    let mute_lbl = if d.muted { "Mutear: Sí" } else { "Mutear" };
    let deaf_lbl = if d.deaf { "Sordo: Sí" } else { "Ensordecer" };
    let app_is_up = d.discord_running || d.in_call;
    let app_lbl = if app_is_up { "Cerrar App" } else { "Abrir App" };
    let btns = [
        (lay.join_leave_btn, join_lbl, ExpandedAction::DiscordJoinOrLeave, d.in_call, RED_WARN),
        (lay.mute_btn, mute_lbl, ExpandedAction::DiscordToggleMute, d.muted, RED_WARN),
        (lay.deaf_btn, deaf_lbl, ExpandedAction::DiscordToggleDeaf, d.deaf, RED_WARN),
        (lay.open_btn, app_lbl, ExpandedAction::DiscordCloseApp, app_is_up, RED_WARN),
    ];
    for (r, lbl, act, active, act_hex) in btns {
        let hov = model.hovered_action == Some(act);
        let bg = if active {
            ColorRgba::from_hex(act_hex, if hov { 0.56 } else { 0.40 } * alpha)
        } else {
            ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.16 } else { 0.08 } * alpha)
        };
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(r, 9.0), set_color(brush, bg));
        }
        draw_text(dc, scratch, brush, prim, false, lbl, &f.tiny, r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}

pub(super) fn gamebar_discord_card_rects(pill: RectF) -> [RectF; 4] {
    let card_w = 132.0;
    let card_h = 84.0;
    let gap = 12.0;
    let sx = pill.x + (pill.w - (card_w * 4.0 + gap * 3.0)) * 0.5;
    let y = pill.y + 144.0;
    [
        RectF::new(sx, y, card_w, card_h),
        RectF::new(sx + (card_w + gap), y, card_w, card_h),
        RectF::new(sx + 2.0 * (card_w + gap), y, card_w, card_h),
        RectF::new(sx + 3.0 * (card_w + gap), y, card_w, card_h),
    ]
}

/// Optional Game Bar `Discord` tab sharing the exact same `model.discord` state.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_gamebar_discord(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &TextFormats,
    pill: RectF,
    discord: &DiscordModel,
    target_guild: &str,
    target_channel: &str,
    focus_idx: usize,
    hover_idx: Option<usize>,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
) -> Result<()> {
    let title = if discord.in_call && !discord.channel_name.is_empty() {
        text_buf.clear();
        let _ = write!(text_buf, "🔊 {}", discord.channel_name);
        text_buf.as_str()
    } else if !target_guild.is_empty() && !target_channel.is_empty() {
        text_buf.clear();
        let _ = write!(text_buf, "Canal: {target_guild} · {target_channel}");
        text_buf.as_str()
    } else if !target_channel.is_empty() {
        text_buf.clear();
        let _ = write!(text_buf, "Canal: {target_channel}");
        text_buf.as_str()
    } else {
        discord.status_label()
    };
    draw_text(
        dc,
        scratch,
        brush,
        prim,
        false,
        title,
        &f.title,
        RectF::new(pill.x + 36.0, pill.y + 72.0, pill.w - 72.0, 26.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    let sub = if !discord.status_hint.is_empty() {
        discord.status_hint.as_str()
    } else if !discord.discord_running && !discord.in_call {
        "Discord cerrado · Pulsa Abrir y unir · Ctrl+Alt+D"
    } else {
        "Controles rápidos de voz · D-Pad + [A]"
    };
    draw_text(
        dc,
        scratch,
        brush,
        sec,
        false,
        sub,
        &f.sub,
        RectF::new(pill.x + 36.0, pill.y + 100.0, pill.w - 72.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let rects = gamebar_discord_card_rects(pill);
    let app_is_up = discord.discord_running || discord.in_call;
    let join_lbl = if discord.in_call {
        "Colgar"
    } else if app_is_up {
        "Unirme"
    } else {
        "Abrir y unir"
    };
    let cards = [
        (join_lbl, discord.in_call, RED_WARN),
        (if discord.muted { "Mic: Mute" } else { "Mic: Activo" }, discord.muted, RED_WARN),
        (if discord.deaf { "Audio: Sordo" } else { "Audio: Activo" }, discord.deaf, RED_WARN),
        (if app_is_up { "Cerrar App" } else { "Abrir App" }, app_is_up, RED_WARN),
    ];
    for (i, ((lbl, active, hex), r)) in cards.iter().zip(rects).enumerate() {
        let focused = focus_idx == i;
        let hovered = hover_idx == Some(i);
        let bg = if *active {
            ColorRgba::from_hex(*hex, if focused && hovered { 0.56 } else if focused || hovered { 0.46 } else { 0.30 } * alpha)
        } else {
            ColorRgba::from_hex(BLURPLE, if focused && hovered { 0.40 } else if focused || hovered { 0.30 } else { 0.14 } * alpha)
        };
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(r, 14.0), set_color(brush, bg));
            dc.DrawRoundedRectangle(
                &rounded_rect(r, 14.0),
                set_color(brush, if focused { prim } else if hovered { prim.with_alpha(0.60 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha) }),
                if focused { 1.8 } else if hovered { 1.3 } else { 0.9 },
                None,
            );
        }
        draw_text(dc, scratch, brush, prim, false, lbl, &f.chip, r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}
