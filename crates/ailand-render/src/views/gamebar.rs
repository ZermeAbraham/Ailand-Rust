//! Integrated 2-Tab Game Bar rendered INSIDE the main island (`IslandState::GameBar`).
//! Draws strictly relative to `pill` (never `(0,0)`) so spring morphs stay centered.
//! Cards strictly stay inside `[pill.x + 22, pill.right() - 22]` with smooth edge fade.
//! ZERO `dc.PushLayer` calls; covers cleared from `d2d.game_cover_cache` on exit.

use ailand_core::{ColorRgba, GameBarModel, GameBarTab, RectF, ThemeSpec, GAMEBAR_RADIUS};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;

use super::{draw_text, paint_rounded_bitmap, paint_soft_spot, rounded_rect, set_color, to_d2d_rect};

const CAROUSEL_INNER_PAD: f32 = 22.0;
const CAROUSEL_SPACING: f32 = 104.0;
const CAROUSEL_EDGE_FADE_PX: f32 = 28.0;
const CAROUSEL_MAX_DIST: f32 = 2.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameBarHit {
    Close,
    Tab(GameBarTab),
    ToggleTvMode,
    LaunchPlaynite,
    GameCard(usize),
}

pub fn gamebar_tab_rect(pill: RectF, tab: GameBarTab) -> RectF {
    match tab {
        GameBarTab::Utilities => RectF::new(pill.x + 56.0, pill.y + 14.0, 74.0, 26.0),
        GameBarTab::Games => RectF::new(pill.x + 138.0, pill.y + 14.0, 58.0, 26.0),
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
fn carousel_card_geom(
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
    for t in GameBarTab::ALL {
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
            let mut order: Vec<(usize, RectF, f32)> = (0..model.games.len())
                .filter_map(|i| {
                    let (card, _s, dist, _c, _f) = carousel_card_geom(pill, pos, pop, i)?;
                    Some((i, card, dist))
                })
                .collect();
            order.sort_by(|a, b| a.2.total_cmp(&b.2));
            for (i, card, _) in order {
                if card.contains(px, py) {
                    return Some(GameBarHit::GameCard(i));
                }
            }
        }
    }
    None
}

fn draw_tv_icon(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, c: ColorRgba) {
    let b = set_color(brush, c);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(RectF::new(cx - 22.0, cy - 14.0, 44.0, 26.0), 4.0), b, 2.2, None);
        dc.DrawLine(Vector2 { X: cx, Y: cy + 12.0 }, Vector2 { X: cx, Y: cy + 18.0 }, b, 2.2, None);
        dc.DrawLine(Vector2 { X: cx - 12.0, Y: cy + 19.0 }, Vector2 { X: cx + 12.0, Y: cy + 19.0 }, b, 2.2, None);
    }
}

fn draw_playnite_icon(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, c: ColorRgba) {
    let b = set_color(brush, c);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(RectF::new(cx - 20.0, cy - 12.0, 40.0, 24.0), 11.0), b, 2.2, None);
        dc.DrawLine(Vector2 { X: cx - 12.0, Y: cy }, Vector2 { X: cx - 5.0, Y: cy }, b, 2.0, None);
        dc.DrawLine(Vector2 { X: cx - 8.5, Y: cy - 3.5 }, Vector2 { X: cx - 8.5, Y: cy + 3.5 }, b, 2.0, None);
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 8.0, Y: cy - 2.5 }, radiusX: 2.0, radiusY: 2.0 }, b);
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 12.0, Y: cy + 2.0 }, radiusX: 2.0, radiusY: 2.0 }, b);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_gamebar(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    f: &TextFormats,
    pill: RectF,
    model: &GameBarModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
    cover_cache: &[(u64, ID2D1Bitmap1)],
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

    let _ = paint_soft_spot(
        dc,
        pill,
        GAMEBAR_RADIUS,
        pill.center_x(),
        pill.y + 138.0,
        240.0,
        112.0,
        accent,
        0.24 * alpha,
    );

    // Header: LB + 2 borderless tabs (Utilidades | Juegos) + RB + badge + clock + close
    let lb_r = RectF::new(pill.x + 20.0, pill.y + 18.0, 28.0, 18.0);
    let rb_r = RectF::new(pill.x + 204.0, pill.y + 18.0, 28.0, 18.0);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(lb_r, 5.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)));
        dc.FillRoundedRectangle(&rounded_rect(rb_r, 5.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)));
    }
    draw_text(dc, scratch, brush, sec, false, "LB", &f.tiny, lb_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, sec, false, "RB", &f.tiny, rb_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    for t in GameBarTab::ALL {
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
            let (tv_r, pl_r) = gamebar_utility_rects(pill);
            let pop = model.focus_pop_spring.value;
            let tv_focused = model.utility_focus == 0;
            let pl_focused = model.utility_focus == 1;

            let tv_draw = if tv_focused {
                let d = 3.0 * pop;
                RectF::new(tv_r.x - d, tv_r.y - d, tv_r.w + d * 2.0, tv_r.h + d * 2.0)
            } else {
                tv_r
            };
            if tv_focused {
                let _ = paint_soft_spot(dc, pill, GAMEBAR_RADIUS, tv_draw.center_x(), tv_draw.center_y(), 160.0, 95.0, accent, 0.25 * alpha);
            }
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(tv_draw, 18.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, (if tv_focused { 0.10 } else { 0.05 }) * alpha)));
                dc.DrawRoundedRectangle(&rounded_rect(tv_draw, 18.0), set_color(brush, if tv_focused { prim.with_alpha(0.75 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha) }), if tv_focused { 1.6 } else { 0.8 }, None);
            }
            draw_tv_icon(dc, brush, tv_draw.center_x(), tv_draw.y + 52.0, if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, alpha) } else { prim });
            draw_text(dc, scratch, brush, prim, translucent, "Modo TV", &f.title, RectF::new(tv_draw.x + 12.0, tv_draw.y + 84.0, tv_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let tv_label = if model.tv_profile_label.trim().is_empty() { "perfil TV" } else { model.tv_profile_label.trim() };
            let tv_sub = if model.tv_mode_active { format!("Activo · {tv_label}") } else { format!("Cambiar a {tv_label}") };
            draw_text(dc, scratch, brush, if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, 0.95 * alpha) } else { sec }, false, &tv_sub, &f.sub, RectF::new(tv_draw.x + 12.0, tv_draw.y + 109.0, tv_draw.w - 24.0, 20.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;

            let pl_draw = if pl_focused {
                let d = 3.0 * pop;
                RectF::new(pl_r.x - d, pl_r.y - d, pl_r.w + d * 2.0, pl_r.h + d * 2.0)
            } else {
                pl_r
            };
            if pl_focused {
                let _ = paint_soft_spot(dc, pill, GAMEBAR_RADIUS, pl_draw.center_x(), pl_draw.center_y(), 160.0, 95.0, accent, 0.25 * alpha);
            }
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(pl_draw, 18.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, (if pl_focused { 0.10 } else { 0.05 }) * alpha)));
                dc.DrawRoundedRectangle(&rounded_rect(pl_draw, 18.0), set_color(brush, if pl_focused { prim.with_alpha(0.75 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha) }), if pl_focused { 1.6 } else { 0.8 }, None);
            }
            draw_playnite_icon(dc, brush, pl_draw.center_x(), pl_draw.y + 52.0, prim);
            draw_text(dc, scratch, brush, prim, translucent, "Playnite", &f.title, RectF::new(pl_draw.x + 12.0, pl_draw.y + 84.0, pl_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let pl_sub = if model.playnite_available { "Abrir biblioteca completa" } else { "No detectado en LOCALAPPDATA" };
            draw_text(dc, scratch, brush, sec, false, pl_sub, &f.sub, RectF::new(pl_draw.x + 12.0, pl_draw.y + 109.0, pl_draw.w - 24.0, 20.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }
        GameBarTab::Games => {
            if model.games.is_empty() {
                draw_text(
                    dc,
                    scratch,
                    brush,
                    sec,
                    translucent,
                    "No se detectaron juegos de Steam/Epic. Abre Playnite desde Utilidades.",
                    &f.label,
                    RectF::new(pill.x + 40.0, pill.y + 96.0, pill.w - 80.0, 120.0),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?;
            } else {
                let pos = model.carousel_spring.value;
                let pop = model.focus_pop_spring.value;

                let mut order: Vec<(usize, RectF, f32, f32, bool, f32)> = (0..model.games.len())
                    .filter_map(|i| {
                        let (card, scale, dist, is_center, fade) =
                            carousel_card_geom(pill, pos, pop, i)?;
                        Some((i, card, scale, dist, is_center, fade))
                    })
                    .collect();
                order.sort_by(|a, b| b.3.total_cmp(&a.3));

                for (i, card, scale, dist, is_center, edge_fade) in order {
                    let g = &model.games[i];
                    let opacity = (1.0 - dist * 0.24).clamp(0.32, 1.0) * edge_fade * alpha;
                    if opacity <= 0.02 {
                        continue;
                    }

                    if is_center {
                        let c_acc = g.accent.unwrap_or(accent);
                        let _ = paint_soft_spot(
                            dc,
                            pill,
                            GAMEBAR_RADIUS,
                            card.center_x(),
                            card.center_y() + 4.0,
                            card.w * 0.92,
                            card.h * 0.68,
                            c_acc,
                            0.36 * alpha,
                        );
                    }

                    let bmp_opt = g
                        .cover
                        .as_ref()
                        .and_then(|art| cover_cache.iter().find(|(id, _)| *id == art.id))
                        .map(|(_, b)| b);
                    if let Some(bmp) = bmp_opt {
                        let _ = paint_rounded_bitmap(dc, bmp, card, 13.0 * scale, opacity);
                    } else {
                        let card_col = g
                            .accent
                            .unwrap_or(ColorRgba::from_hex(0x272A36, 1.0))
                            .with_alpha(0.36 * opacity);
                        unsafe {
                            dc.FillRoundedRectangle(
                                &rounded_rect(card, 13.0 * scale),
                                set_color(brush, card_col),
                            );
                        }
                        draw_text(
                            dc,
                            scratch,
                            brush,
                            prim.with_alpha(opacity),
                            false,
                            &g.title,
                            &f.chip,
                            RectF::new(card.x + 8.0, card.y + 8.0, card.w - 16.0, card.h - 16.0),
                            DWRITE_TEXT_ALIGNMENT_CENTER,
                        )?;
                    }

                    unsafe {
                        dc.DrawRoundedRectangle(
                            &rounded_rect(card, 13.0 * scale),
                            set_color(
                                brush,
                                if is_center {
                                    prim.with_alpha(0.92 * opacity)
                                } else {
                                    ColorRgba::new(1.0, 1.0, 1.0, 0.14 * opacity)
                                },
                            ),
                            if is_center { 1.8 } else { 0.8 },
                            None,
                        );
                    }
                }

                if let Some(sel) = model.games.get(model.selected_game) {
                    draw_text(dc, scratch, brush, prim, translucent, &sel.title, &f.title, RectF::new(pill.x + 40.0, pill.y + 216.0, pill.w - 80.0, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
                    let meta = format!("{}  ·  {}  ·  [A] Jugar", sel.playtime_label(), sel.store.to_ascii_uppercase());
                    draw_text(dc, scratch, brush, sec, false, &meta, &f.sub, RectF::new(pill.x + 40.0, pill.y + 236.0, pill.w - 80.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
                }
            }
        }
    }

    let foot_txt = if !model.status_text.is_empty() {
        model.status_text.as_str()
    } else {
        "LB/RB Pestañas  ·  Stick / D-Pad Navegar  ·  RS Desplazar  ·  A Confirmar  ·  B / PS Cerrar"
    };
    draw_text(dc, scratch, brush, muted, false, foot_txt, &f.tiny, RectF::new(pill.x + 22.0, pill.bottom() - 26.0, pill.w - 44.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)
}
