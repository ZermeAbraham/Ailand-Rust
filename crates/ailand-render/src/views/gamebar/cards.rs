//! Game Bar utility cards (`Modo TV`, `Playnite`) and zero-alloc Games carousel.

use std::fmt::Write;

use ailand_core::{ColorRgba, GameBarHover, GameBarModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER;
use windows_numerics::Vector2;

use crate::d2d::{BrushCache, CachedBitmap, TextFormats};
use crate::draw::{
    draw_text, paint_rounded_bitmap, paint_rounded_bitmap_cached, rounded_rect, set_color,
};

use super::{carousel_card_geom, gamebar_utility_rects, MAX_VISIBLE_CARDS};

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
pub(super) fn paint_utilities_tab(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &GameBarModel,
    accent: ColorRgba,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
    translucent: bool,
) -> Result<()> {
    let (tv_r, pl_r) = gamebar_utility_rects(pill);
    let pop = model.focus_pop_spring.value;
    let tv_focused = model.utility_focus == 0;
    let pl_focused = model.utility_focus == 1;
    let tv_hovered = model.hover_item == GameBarHover::Utility(0);
    let pl_hovered = model.hover_item == GameBarHover::Utility(1);

    let tv_draw = if tv_focused {
        let d = 3.0 * pop;
        RectF::new(tv_r.x - d, tv_r.y - d, tv_r.w + d * 2.0, tv_r.h + d * 2.0)
    } else {
        tv_r
    };
    if tv_focused {
        let _ = brushes.fill_soft_spot(
            dc, pill, pill_radius, tv_draw.center_x(), tv_draw.center_y(), 160.0, 95.0, accent,
            0.25 * alpha,
        );
    }
    unsafe {
        let fill_a = if tv_focused && tv_hovered { 0.14 } else if tv_focused || tv_hovered { 0.10 } else { 0.05 };
        dc.FillRoundedRectangle(
            &rounded_rect(tv_draw, 18.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, fill_a * alpha)),
        );
        dc.DrawRoundedRectangle(
            &rounded_rect(tv_draw, 18.0),
            set_color(
                brush,
                if tv_focused { prim.with_alpha(0.75 * alpha) } else if tv_hovered { prim.with_alpha(0.45 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha) },
            ),
            if tv_focused { 1.6 } else if tv_hovered { 1.2 } else { 0.8 },
            None,
        );
    }
    draw_tv_icon(dc, brush, tv_draw.center_x(), tv_draw.y + 52.0, if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, alpha) } else { prim });
    draw_text(dc, scratch, brush, prim, translucent, "Modo TV", &f.title, RectF::new(tv_draw.x + 12.0, tv_draw.y + 84.0, tv_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    let tv_label = if model.tv_profile_label.trim().is_empty() { "perfil TV" } else { model.tv_profile_label.trim() };
    text_buf.clear();
    if model.tv_mode_active {
        let _ = write!(text_buf, "Activo · {tv_label}");
    } else {
        let _ = write!(text_buf, "Cambiar a {tv_label}");
    }
    draw_text(
        dc,
        scratch,
        brush,
        if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, 0.95 * alpha) } else { sec },
        false,
        text_buf,
        &f.sub,
        RectF::new(tv_draw.x + 12.0, tv_draw.y + 109.0, tv_draw.w - 24.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let pl_draw = if pl_focused {
        let d = 3.0 * pop;
        RectF::new(pl_r.x - d, pl_r.y - d, pl_r.w + d * 2.0, pl_r.h + d * 2.0)
    } else {
        pl_r
    };
    if pl_focused {
        let _ = brushes.fill_soft_spot(
            dc, pill, pill_radius, pl_draw.center_x(), pl_draw.center_y(), 160.0, 95.0, accent,
            0.25 * alpha,
        );
    }
    unsafe {
        let fill_a = if pl_focused && pl_hovered { 0.14 } else if pl_focused || pl_hovered { 0.10 } else { 0.05 };
        dc.FillRoundedRectangle(
            &rounded_rect(pl_draw, 18.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, fill_a * alpha)),
        );
        dc.DrawRoundedRectangle(
            &rounded_rect(pl_draw, 18.0),
            set_color(
                brush,
                if pl_focused { prim.with_alpha(0.75 * alpha) } else if pl_hovered { prim.with_alpha(0.45 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha) },
            ),
            if pl_focused { 1.6 } else if pl_hovered { 1.2 } else { 0.8 },
            None,
        );
    }
    draw_playnite_icon(dc, brush, pl_draw.center_x(), pl_draw.y + 52.0, prim);
    draw_text(dc, scratch, brush, prim, translucent, "Playnite", &f.title, RectF::new(pl_draw.x + 12.0, pl_draw.y + 84.0, pl_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    let pl_sub = if model.playnite_available { "Abrir biblioteca completa" } else { "No detectado en LOCALAPPDATA" };
    draw_text(dc, scratch, brush, sec, false, pl_sub, &f.sub, RectF::new(pl_draw.x + 12.0, pl_draw.y + 109.0, pl_draw.w - 24.0, 20.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    Ok(())
}

type CarouselSlot = (usize, RectF, f32, f32, bool, f32);

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_games_carousel(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &GameBarModel,
    accent: ColorRgba,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
    translucent: bool,
    cover_cache: &[CachedBitmap],
) -> Result<()> {
    if model.games.is_empty() {
        return draw_text(
            dc,
            scratch,
            brush,
            sec,
            translucent,
            "No se detectaron juegos de Steam/Epic. Abre Playnite desde Utilidades.",
            &f.label,
            RectF::new(pill.x + 40.0, pill.y + 96.0, pill.w - 80.0, 120.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
    }

    let pos = model.carousel_spring.value;
    let pop = model.focus_pop_spring.value;

    let mut slots: [Option<CarouselSlot>; MAX_VISIBLE_CARDS] = [None; MAX_VISIBLE_CARDS];
    let mut n = 0usize;
    for i in 0..model.games.len() {
        if n >= MAX_VISIBLE_CARDS {
            break;
        }
        if let Some((card, scale, dist, is_center, fade)) = carousel_card_geom(pill, pos, pop, i) {
            slots[n] = Some((i, card, scale, dist, is_center, fade));
            n += 1;
        }
    }
    slots[..n].sort_by(|a, b| b.unwrap().3.total_cmp(&a.unwrap().3));

    for slot in &slots[..n] {
        let Some((i, card, scale, dist, is_center, edge_fade)) = *slot else { continue };
        let g = &model.games[i];
        let is_hovered = model.hover_item == GameBarHover::Game(i);
        let opacity = ((1.0 - dist * 0.24).clamp(0.32, 1.0) + if is_hovered { 0.14 } else { 0.0 }).clamp(0.0, 1.0) * edge_fade * alpha;
        if opacity <= 0.02 {
            continue;
        }

        if is_center {
            let c_acc = g.accent.unwrap_or(accent);
            let _ = brushes.fill_soft_spot(
                dc, pill, pill_radius, card.center_x(), card.center_y() + 4.0,
                card.w * 0.92, card.h * 0.68, c_acc, 0.36 * alpha,
            );
        }

        let cb_opt = g
            .cover
            .as_ref()
            .and_then(|art| cover_cache.iter().find(|cb| cb.id == art.id));
        if let Some(cb) = cb_opt {
            if let Some(ref bb) = cb.brush {
                paint_rounded_bitmap_cached(dc, &cb.bmp, bb, card, 13.0 * scale, opacity);
            } else {
                let _ = paint_rounded_bitmap(dc, &cb.bmp, card, 13.0 * scale, opacity);
            }
        } else {
            let card_col = g
                .accent
                .unwrap_or(ColorRgba::from_hex(0x272A36, 1.0))
                .with_alpha(0.36 * opacity);
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(card, 13.0 * scale), set_color(brush, card_col));
            }
            draw_text(
                dc, scratch, brush, prim.with_alpha(opacity), false, &g.title, &f.chip,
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
                    } else if is_hovered {
                        prim.with_alpha(0.68 * opacity)
                    } else {
                        ColorRgba::new(1.0, 1.0, 1.0, 0.14 * opacity)
                    },
                ),
                if is_center { 1.8 } else if is_hovered { 1.4 } else { 0.8 },
                None,
            );
        }
    }

    if let Some(sel) = model.games.get(model.selected_game) {
        draw_text(dc, scratch, brush, prim, translucent, &sel.title, &f.title, RectF::new(pill.x + 40.0, pill.y + 216.0, pill.w - 80.0, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        text_buf.clear();
        let _ = write!(text_buf, "{}  ·  {}  ·  [A] Jugar", sel.playtime_label(), sel.store.to_ascii_uppercase());
        draw_text(dc, scratch, brush, sec, false, text_buf, &f.sub, RectF::new(pill.x + 40.0, pill.y + 236.0, pill.w - 80.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}
