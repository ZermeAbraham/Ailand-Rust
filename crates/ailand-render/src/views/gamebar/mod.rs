//! Integrated 2-Tab Game Bar rendered INSIDE the main island (`IslandState::GameBar`),
//! plus optional `GameBarTab::Discord` when `mod_discord == true`.
//! Uses stack arrays (zero per-frame `Vec` allocation) and `BrushCache`.

mod cards;

use ailand_core::{ColorRgba, DiscordModel, GameBarHover, GameBarModel, GameBarTab, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::{BrushCache, CachedBitmap, TextFormats};
use crate::draw::{draw_text, rounded_rect, set_color, to_d2d_rect};

pub(super) const CAROUSEL_INNER_PAD: f32 = 22.0;
const CAROUSEL_SPACING: f32 = 104.0;
const CAROUSEL_EDGE_FADE_PX: f32 = 28.0;
const CAROUSEL_MAX_DIST: f32 = 2.25;
pub(super) const MAX_VISIBLE_CARDS: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameBarHit {
    Close,
    Tab(GameBarTab),
    ToggleTvMode,
    LaunchPlaynite,
    GameCard(usize),
    DiscordJoinLeave,
    DiscordMute,
    DiscordDeaf,
    DiscordCloseApp,
}

pub fn gamebar_tab_rect(pill: RectF, tab: GameBarTab) -> RectF {
    match tab {
        GameBarTab::Utilities => RectF::new(pill.x + 56.0, pill.y + 14.0, 74.0, 26.0),
        GameBarTab::Games => RectF::new(pill.x + 138.0, pill.y + 14.0, 58.0, 26.0),
        GameBarTab::Discord => RectF::new(pill.x + 204.0, pill.y + 14.0, 58.0, 26.0),
    }
}

pub fn gamebar_close_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 44.0, pill.y + 14.0, 26.0, 26.0)
}

pub fn gamebar_utility_rects(pill: RectF) -> (RectF, RectF) {
    let card_w = 264.0;
    let card_h = 152.0;
    let gap = 24.0;
    let start_x = pill.x + (pill.w - (card_w * 2.0 + gap)) * 0.5;
    let y = pill.y + 78.0;
    (
        RectF::new(start_x, y, card_w, card_h),
        RectF::new(start_x + card_w + gap, y, card_w, card_h),
    )
}

/// Shared carousel card geometry guaranteeing hit-testing and drawing stay strictly inside `pill`.
pub(super) fn carousel_card_geom(
    pill: RectF,
    pos: f32,
    pop: f32,
    index: usize,
) -> Option<(RectF, f32, f32, bool, f32)> {
    let offset = index as f32 - pos;
    let dist = offset.abs();
    if dist > CAROUSEL_MAX_DIST {
        return None;
    }
    let is_center = dist < 0.35;
    let lift = (1.0 - (dist / 1.3).min(1.0)) * 7.0;
    let scale = (1.0 / (1.0 + dist * 0.24)) * (if is_center { 0.96 + 0.06 * pop } else { 1.0 });
    let cw = 104.0 * scale;
    let ch = 142.0 * scale;
    let cx = pill.center_x() + offset * CAROUSEL_SPACING;
    let cy = (pill.y + 137.0 - lift).max(pill.y + 52.0 + ch * 0.5);
    let card = RectF::new(cx - cw * 0.5, cy - ch * 0.5, cw, ch);

    let inner_left = pill.x + CAROUSEL_INNER_PAD;
    let inner_right = pill.right() - CAROUSEL_INNER_PAD;
    if card.x < inner_left || card.right() > inner_right {
        return None;
    }
    let edge_margin = (card.x - inner_left).min(inner_right - card.right());
    let edge_fade = (edge_margin / CAROUSEL_EDGE_FADE_PX).clamp(0.0, 1.0);
    Some((card, scale, dist, is_center, edge_fade))
}

pub fn hit_test_gamebar_in_pill(
    pill: RectF,
    model: &GameBarModel,
    px: f32,
    py: f32,
) -> Option<GameBarHit> {
    if gamebar_close_rect(pill).contains(px, py) {
        return Some(GameBarHit::Close);
    }
    for &t in GameBarTab::visible_tabs(model.mod_discord_enabled) {
        if gamebar_tab_rect(pill, t).contains(px, py) {
            return Some(GameBarHit::Tab(t));
        }
    }
    match model.active_tab {
        GameBarTab::Utilities => {
            let (tv, pl) = gamebar_utility_rects(pill);
            if tv.contains(px, py) {
                return Some(GameBarHit::ToggleTvMode);
            }
            if pl.contains(px, py) {
                return Some(GameBarHit::LaunchPlaynite);
            }
        }
        GameBarTab::Games => {
            let pos = model.carousel_spring.value;
            let pop = model.focus_pop_spring.value;
            let mut slots: [Option<(usize, RectF, f32)>; MAX_VISIBLE_CARDS] =
                [None; MAX_VISIBLE_CARDS];
            let mut n = 0usize;
            for i in 0..model.games.len() {
                if n >= MAX_VISIBLE_CARDS {
                    break;
                }
                if let Some((card, _s, dist, _c, _f)) = carousel_card_geom(pill, pos, pop, i) {
                    slots[n] = Some((i, card, dist));
                    n += 1;
                }
            }
            slots[..n].sort_by(|a, b| a.unwrap().2.total_cmp(&b.unwrap().2));
            for slot in &slots[..n] {
                if let Some((i, card, _)) = *slot {
                    if card.contains(px, py) {
                        return Some(GameBarHit::GameCard(i));
                    }
                }
            }
        }
        GameBarTab::Discord => {
            let rects = super::discord::gamebar_discord_card_rects(pill);
            let hits = [
                GameBarHit::DiscordJoinLeave,
                GameBarHit::DiscordMute,
                GameBarHit::DiscordDeaf,
                GameBarHit::DiscordCloseApp,
            ];
            for (r, hit) in rects.into_iter().zip(hits) {
                if r.contains(px, py) {
                    return Some(hit);
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_gamebar(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &GameBarModel,
    discord: &DiscordModel,
    discord_target_guild: &str,
    discord_target_channel: &str,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
    cover_cache: &[CachedBitmap],
) -> Result<()> {
    let accent = if model.active_tab == GameBarTab::Games {
        model
            .games
            .get(model.selected_game)
            .and_then(|g| g.accent)
            .unwrap_or(theme.accent)
    } else {
        theme.accent
    };
    let prim = ColorRgba::from_hex(0xF6F6F9, 0.99 * alpha);
    let sec = ColorRgba::from_hex(0xB8BCC8, 0.85 * alpha);
    let muted = ColorRgba::from_hex(0x8A90A0, 0.78 * alpha);

    let _ = brushes.fill_soft_spot(
        dc,
        pill,
        pill_radius,
        pill.center_x(),
        pill.y + 138.0,
        240.0,
        112.0,
        accent,
        0.24 * alpha,
    );

    // Header: LB + dynamic tabs + RB
    let lb_r = RectF::new(pill.x + 20.0, pill.y + 18.0, 28.0, 18.0);
    let rb_x = if model.mod_discord_enabled { pill.x + 268.0 } else { pill.x + 204.0 };
    let rb_r = RectF::new(rb_x, pill.y + 18.0, 28.0, 18.0);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(lb_r, 5.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)));
        dc.FillRoundedRectangle(&rounded_rect(rb_r, 5.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)));
    }
    draw_text(dc, scratch, brush, sec, false, "LB", &f.tiny, lb_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, sec, false, "RB", &f.tiny, rb_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    for &t in GameBarTab::visible_tabs(model.mod_discord_enabled) {
        let r = gamebar_tab_rect(pill, t);
        let active = model.active_tab == t;
        let hov = model.hover_tab == Some(t);
        draw_text(
            dc,
            scratch,
            brush,
            if active || hov { prim } else { sec },
            translucent,
            t.label(),
            if active { &f.label } else { &f.chip },
            RectF::new(r.x, r.y, r.w, 20.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        if active {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: r.center_x(), Y: r.bottom() - 2.0 },
                        radiusX: 2.3,
                        radiusY: 2.3,
                    },
                    set_color(brush, prim),
                );
            }
        }
    }

    let badge = if model.game_name.is_empty() { "Game Bar" } else { &model.game_name };
    draw_text(dc, scratch, brush, muted, false, badge, &f.sub, RectF::new(pill.right() - 220.0, pill.y + 14.0, 108.0, 26.0), DWRITE_TEXT_ALIGNMENT_TRAILING)?;
    draw_text(dc, scratch, brush, prim, translucent, &model.clock_text, &f.clock, RectF::new(pill.right() - 104.0, pill.y + 14.0, 54.0, 26.0), DWRITE_TEXT_ALIGNMENT_TRAILING)?;
    let cls_r = gamebar_close_rect(pill);
    if model.hover_close {
        unsafe { dc.FillRoundedRectangle(&rounded_rect(cls_r, 13.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha))); }
    }
    draw_text(dc, scratch, brush, sec, false, "×", &f.clock, cls_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    unsafe {
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(pill.x + 22.0, pill.y + 48.0, pill.w - 44.0, 1.0)),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)),
        );
    }

    match model.active_tab {
        GameBarTab::Utilities => {
            cards::paint_utilities_tab(
                dc, brush, brushes, scratch, text_buf, f, pill, pill_radius, model, accent, alpha,
                prim, sec, translucent,
            )?;
        }
        GameBarTab::Games => {
            cards::paint_games_carousel(
                dc, brush, brushes, scratch, text_buf, f, pill, pill_radius, model, accent, alpha,
                prim, sec, translucent, cover_cache,
            )?;
        }
        GameBarTab::Discord => {
            let hover_idx = match model.hover_item {
                GameBarHover::Discord(i) => Some(i),
                _ => None,
            };
            super::discord::paint_gamebar_discord(
                dc, brush, scratch, text_buf, f, pill, discord, discord_target_guild,
                discord_target_channel, model.discord_focus, hover_idx, alpha, prim, sec,
            )?;
        }
    }

    let foot_txt = if !model.status_text.is_empty() {
        model.status_text.as_str()
    } else {
        "LB/RB Pestañas  ·  Stick / D-Pad Navegar  ·  RS Desplazar  ·  A Confirmar  ·  B / PS Cerrar"
    };
    draw_text(dc, scratch, brush, muted, false, foot_txt, &f.tiny, RectF::new(pill.x + 22.0, pill.bottom() - 26.0, pill.w - 44.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ailand_core::GAMEBAR_W;

    #[test]
    fn gamebar_discord_hit_test_matches_painted_cards() {
        let pill = RectF::new(0.0, 0.0, GAMEBAR_W, ailand_core::GAMEBAR_H);
        let mut model = GameBarModel::new();
        model.mod_discord_enabled = true;
        model.active_tab = GameBarTab::Discord;
        let rects = super::super::discord::gamebar_discord_card_rects(pill);
        let expected = [
            GameBarHit::DiscordJoinLeave,
            GameBarHit::DiscordMute,
            GameBarHit::DiscordDeaf,
            GameBarHit::DiscordCloseApp,
        ];
        for (r, exp) in rects.into_iter().zip(expected) {
            assert!(r.x >= pill.x && r.right() <= pill.right());
            assert!(r.y >= pill.y && r.bottom() <= pill.bottom());
            assert_eq!(hit_test_gamebar_in_pill(pill, &model, r.center_x(), r.center_y()), Some(exp));
        }
    }
}
