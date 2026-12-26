//! Lightweight 2-Tab Game Bar painter (`Utilidades`: Modo TV + Playnite | `Juegos`: Animated Cover Carousel).
//! ZERO `PushLayer` calls; 0 MB retained when Game Bar closes.

use ailand_core::{
    theme_spec, ColorRgba, GameBarModel, GameBarTab, RectF, ThemeId, GAMEBAR_H, GAMEBAR_RADIUS,
    GAMEBAR_W,
};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::D2dContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameBarHit {
    Close,
    Tab(GameBarTab),
    ToggleTvMode,
    LaunchPlaynite,
    GameCard(usize),
}

#[inline]
fn d2d_c(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[inline]
fn d2d_r(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

#[inline]
fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: d2d_r(r), radiusX: rad, radiusY: rad }
}

#[inline]
fn col(b: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { b.SetColor(&d2d_c(c)); }
    b
}

#[allow(clippy::too_many_arguments)]
fn text(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    c: ColorRgba,
    s: &str,
    fmt: &IDWriteTextFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) {
    scratch.clear();
    scratch.extend(s.encode_utf16());
    unsafe {
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        dc.DrawText(
            scratch,
            fmt,
            &d2d_r(rect),
            col(brush, c),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_glow(
    dc: &ID2D1DeviceContext,
    bounds: RectF,
    radius: f32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    color: ColorRgba,
    peak: f32,
) {
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: d2d_c(color.with_alpha(peak)) },
        D2D1_GRADIENT_STOP { position: 0.45, color: d2d_c(color.with_alpha(peak * 0.42)) },
        D2D1_GRADIENT_STOP { position: 1.0, color: d2d_c(color.with_alpha(0.0)) },
    ];
    let Ok(sc) = (unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )
    }) else {
        return;
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: cx, Y: cy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: rx.max(10.0),
        radiusY: ry.max(10.0),
    };
    let bp = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
    let Ok(rb): Result<ID2D1RadialGradientBrush> =
        (unsafe { dc.CreateRadialGradientBrush(&props, Some(&bp), &sc) })
    else {
        return;
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(bounds, radius), &rb);
    }
}

fn paint_rounded_bmp(
    dc: &ID2D1DeviceContext,
    bmp: &ID2D1Bitmap1,
    dest: RectF,
    radius: f32,
    opacity: f32,
) {
    let sz = unsafe { bmp.GetSize() };
    if sz.width < 1.0 || sz.height < 1.0 {
        return;
    }
    let transform = Matrix3x2 {
        M11: dest.w / sz.width,
        M12: 0.0,
        M21: 0.0,
        M22: dest.h / sz.height,
        M31: dest.x,
        M32: dest.y,
    };
    let bb = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    let bp = D2D1_BRUSH_PROPERTIES { opacity: opacity.clamp(0.0, 1.0), transform };
    let Ok(base) = bmp.cast::<ID2D1Bitmap>() else {
        return;
    };
    if let Ok(br) = unsafe { dc.CreateBitmapBrush(&base, Some(&bb), Some(&bp)) } {
        unsafe { dc.FillRoundedRectangle(&rr(dest, radius), &br); }
    }
}

pub fn gamebar_tab_rect(tab: GameBarTab) -> RectF {
    match tab {
        GameBarTab::Utilities => RectF::new(56.0, 14.0, 74.0, 26.0),
        GameBarTab::Games => RectF::new(138.0, 14.0, 58.0, 26.0),
    }
}

pub fn gamebar_close_rect() -> RectF {
    RectF::new(GAMEBAR_W - 44.0, 14.0, 26.0, 26.0)
}

pub fn gamebar_utility_rects() -> (RectF, RectF) {
    let card_w = 264.0;
    let card_h = 152.0;
    let gap = 24.0;
    let start_x = (GAMEBAR_W - (card_w * 2.0 + gap)) * 0.5;
    let y = 78.0;
    (
        RectF::new(start_x, y, card_w, card_h),
        RectF::new(start_x + card_w + gap, y, card_w, card_h),
    )
}

pub fn hit_test_gamebar(model: &GameBarModel, px: f32, py: f32) -> Option<GameBarHit> {
    if gamebar_close_rect().contains(px, py) {
        return Some(GameBarHit::Close);
    }
    for t in GameBarTab::ALL {
        if gamebar_tab_rect(t).contains(px, py) {
            return Some(GameBarHit::Tab(t));
        }
    }
    match model.active_tab {
        GameBarTab::Utilities => {
            let (tv, pl) = gamebar_utility_rects();
            if tv.contains(px, py) {
                return Some(GameBarHit::ToggleTvMode);
            }
            if pl.contains(px, py) {
                return Some(GameBarHit::LaunchPlaynite);
            }
        }
        GameBarTab::Games => {
            let center_x = GAMEBAR_W * 0.5;
            let pos = model.carousel_spring.value;
            let base_y = 140.0;
            // Check center-most first
            let mut order: Vec<(usize, f32)> = (0..model.games.len())
                .map(|i| (i, (i as f32 - pos).abs()))
                .filter(|(_, d)| *d <= 2.6)
                .collect();
            order.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (i, _) in order {
                let offset = i as f32 - pos;
                let dist = offset.abs();
                let scale = 1.0 / (1.0 + dist * 0.22);
                let cw = 112.0 * scale;
                let ch = 154.0 * scale;
                let cx = center_x + offset * 124.0;
                let cy = base_y - (1.0 - (dist / 1.5).min(1.0)) * 7.0;
                let card = RectF::new(cx - cw * 0.5, cy - ch * 0.5, cw, ch);
                if card.contains(px, py) {
                    return Some(GameBarHit::GameCard(i));
                }
            }
        }
    }
    None
}

fn draw_tv_icon(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, c: ColorRgba) {
    let b = col(brush, c);
    unsafe {
        dc.DrawRoundedRectangle(&rr(RectF::new(cx - 22.0, cy - 14.0, 44.0, 26.0), 4.0), b, 2.2, None);
        dc.DrawLine(Vector2 { X: cx, Y: cy + 12.0 }, Vector2 { X: cx, Y: cy + 18.0 }, b, 2.2, None);
        dc.DrawLine(Vector2 { X: cx - 12.0, Y: cy + 19.0 }, Vector2 { X: cx + 12.0, Y: cy + 19.0 }, b, 2.2, None);
    }
}

fn draw_playnite_icon(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, c: ColorRgba) {
    let b = col(brush, c);
    unsafe {
        dc.DrawRoundedRectangle(&rr(RectF::new(cx - 20.0, cy - 12.0, 40.0, 24.0), 11.0), b, 2.2, None);
        // D-pad left
        dc.DrawLine(Vector2 { X: cx - 12.0, Y: cy }, Vector2 { X: cx - 5.0, Y: cy }, b, 2.0, None);
        dc.DrawLine(Vector2 { X: cx - 8.5, Y: cy - 3.5 }, Vector2 { X: cx - 8.5, Y: cy + 3.5 }, b, 2.0, None);
        // Action buttons right
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 8.0, Y: cy - 2.5 }, radiusX: 2.0, radiusY: 2.0 }, b);
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 12.0, Y: cy + 2.0 }, radiusX: 2.0, radiusY: 2.0 }, b);
    }
}

pub fn paint_gamebar_frame(d2d: &mut D2dContext, model: &GameBarModel, theme_id: ThemeId) -> Result<()> {
    d2d.sync_game_covers(&model.games);

    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let scratch = &mut d2d.utf16_scratch;
    let f = &d2d.formats;
    let theme = theme_spec(theme_id);
    let accent = if model.active_tab == GameBarTab::Games {
        model
            .games
            .get(model.selected_game)
            .and_then(|g| g.accent)
            .unwrap_or(theme.accent)
    } else {
        theme.accent
    };
    let prim = ColorRgba::from_hex(0xF6F6F9, 0.99);
    let sec = ColorRgba::from_hex(0xB8BCC8, 0.85);
    let muted = ColorRgba::from_hex(0x8A90A0, 0.78);
    let full = RectF::new(0.0, 0.0, GAMEBAR_W, GAMEBAR_H);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));

        // Deep Obsidian / Smoked Glass surface
        let bg = if theme_id.uses_backdrop_blur() {
            ColorRgba::from_hex(0x0A0B0F, 0.82)
        } else {
            ColorRgba::from_hex(0x030305, 0.98)
        };
        dc.FillRoundedRectangle(&rr(full, GAMEBAR_RADIUS), col(brush, bg));
    }

    // Soft atmospheric aura from focused game or accent
    paint_glow(dc, full, GAMEBAR_RADIUS, GAMEBAR_W * 0.5, 138.0, 260.0, 120.0, accent, 0.24);

    // Outer hairline rim
    unsafe {
        dc.DrawRoundedRectangle(
            &rr(RectF::new(0.5, 0.5, GAMEBAR_W - 1.0, GAMEBAR_H - 1.0), GAMEBAR_RADIUS - 0.5),
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14)),
            1.0,
            None,
        );
    }

    // Header: LB + 2 borderless tabs (Utilidades | Juegos) + RB + clock + close
    let lb_r = RectF::new(20.0, 18.0, 28.0, 18.0);
    let rb_r = RectF::new(204.0, 18.0, 28.0, 18.0);
    unsafe {
        dc.FillRoundedRectangle(&rr(lb_r, 5.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10)));
        dc.FillRoundedRectangle(&rr(rb_r, 5.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10)));
    }
    text(dc, scratch, brush, sec, "LB", &f.tiny, lb_r, DWRITE_TEXT_ALIGNMENT_CENTER);
    text(dc, scratch, brush, sec, "RB", &f.tiny, rb_r, DWRITE_TEXT_ALIGNMENT_CENTER);

    for t in GameBarTab::ALL {
        let r = gamebar_tab_rect(t);
        let active = model.active_tab == t;
        let hov = model.hover_tab == Some(t);
        text(
            dc,
            scratch,
            brush,
            if active || hov { prim } else { sec },
            t.label(),
            if active { &f.label } else { &f.chip },
            RectF::new(r.x, r.y, r.w, 20.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        if active {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: r.center_x(), Y: r.bottom() - 2.0 },
                        radiusX: 2.3,
                        radiusY: 2.3,
                    },
                    col(brush, prim),
                );
            }
        }
    }

    let badge = if model.game_name.is_empty() { "Game Bar" } else { &model.game_name };
    text(dc, scratch, brush, muted, badge, &f.sub, RectF::new(GAMEBAR_W - 220.0, 14.0, 108.0, 26.0), DWRITE_TEXT_ALIGNMENT_TRAILING);
    text(dc, scratch, brush, prim, &model.clock_text, &f.clock, RectF::new(GAMEBAR_W - 104.0, 14.0, 54.0, 26.0), DWRITE_TEXT_ALIGNMENT_TRAILING);
    let cls_r = gamebar_close_rect();
    if model.hover_close {
        unsafe { dc.FillRoundedRectangle(&rr(cls_r, 13.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14))); }
    }
    text(dc, scratch, brush, sec, "×", &f.clock, cls_r, DWRITE_TEXT_ALIGNMENT_CENTER);

    // Subtle hairline separator under header
    unsafe {
        dc.FillRectangle(
            &d2d_r(RectF::new(22.0, 48.0, GAMEBAR_W - 44.0, 1.0)),
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08)),
        );
    }

    match model.active_tab {
        GameBarTab::Utilities => {
            let (tv_r, pl_r) = gamebar_utility_rects();
            let pop = model.focus_pop_spring.value;
            let tv_focused = model.utility_focus == 0;
            let pl_focused = model.utility_focus == 1;

            // Card 1: Modo TV
            let tv_draw = if tv_focused {
                let d = 3.0 * pop;
                RectF::new(tv_r.x - d, tv_r.y - d, tv_r.w + d * 2.0, tv_r.h + d * 2.0)
            } else {
                tv_r
            };
            if tv_focused {
                paint_glow(dc, full, GAMEBAR_RADIUS, tv_draw.center_x(), tv_draw.center_y(), 160.0, 95.0, accent, 0.25);
            }
            unsafe {
                dc.FillRoundedRectangle(
                    &rr(tv_draw, 18.0),
                    col(brush, if tv_focused { ColorRgba::new(1.0, 1.0, 1.0, 0.10) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.05) }),
                );
                dc.DrawRoundedRectangle(
                    &rr(tv_draw, 18.0),
                    col(brush, if tv_focused { prim.with_alpha(0.75) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10) }),
                    if tv_focused { 1.6 } else { 0.8 },
                    None,
                );
            }
            draw_tv_icon(dc, brush, tv_draw.center_x(), tv_draw.y + 52.0, if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, 1.0) } else { prim });
            text(dc, scratch, brush, prim, "Modo TV", &f.title, RectF::new(tv_draw.x + 12.0, tv_draw.y + 84.0, tv_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER);
            let tv_label = if model.tv_profile_label.trim().is_empty() {
                "perfil TV"
            } else {
                model.tv_profile_label.trim()
            };
            let tv_sub = if model.tv_mode_active {
                format!("Activo · {tv_label}")
            } else {
                format!("Cambiar a {tv_label}")
            };
            text(
                dc,
                scratch,
                brush,
                if model.tv_mode_active { ColorRgba::from_hex(0x4ADE80, 0.95) } else { sec },
                &tv_sub,
                &f.sub,
                RectF::new(tv_draw.x + 12.0, tv_draw.y + 109.0, tv_draw.w - 24.0, 20.0),
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );

            // Card 2: Playnite
            let pl_draw = if pl_focused {
                let d = 3.0 * pop;
                RectF::new(pl_r.x - d, pl_r.y - d, pl_r.w + d * 2.0, pl_r.h + d * 2.0)
            } else {
                pl_r
            };
            if pl_focused {
                paint_glow(dc, full, GAMEBAR_RADIUS, pl_draw.center_x(), pl_draw.center_y(), 160.0, 95.0, accent, 0.25);
            }
            unsafe {
                dc.FillRoundedRectangle(
                    &rr(pl_draw, 18.0),
                    col(brush, if pl_focused { ColorRgba::new(1.0, 1.0, 1.0, 0.10) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.05) }),
                );
                dc.DrawRoundedRectangle(
                    &rr(pl_draw, 18.0),
                    col(brush, if pl_focused { prim.with_alpha(0.75) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.10) }),
                    if pl_focused { 1.6 } else { 0.8 },
                    None,
                );
            }
            draw_playnite_icon(dc, brush, pl_draw.center_x(), pl_draw.y + 52.0, prim);
            text(dc, scratch, brush, prim, "Playnite", &f.title, RectF::new(pl_draw.x + 12.0, pl_draw.y + 84.0, pl_draw.w - 24.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER);
            let pl_sub = if model.playnite_available {
                "Abrir biblioteca completa"
            } else {
                "No detectado en LOCALAPPDATA"
            };
            text(dc, scratch, brush, sec, pl_sub, &f.sub, RectF::new(pl_draw.x + 12.0, pl_draw.y + 109.0, pl_draw.w - 24.0, 20.0), DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        GameBarTab::Games => {
            if model.games.is_empty() {
                text(
                    dc,
                    scratch,
                    brush,
                    sec,
                    "No se detectaron juegos instalados de Steam o Epic.\nAbre Playnite desde la pestaña Utilidades.",
                    &f.label,
                    RectF::new(40.0, 96.0, GAMEBAR_W - 80.0, 120.0),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                );
            } else {
                let center_x = GAMEBAR_W * 0.5;
                let base_y = 138.0;
                let pos = model.carousel_spring.value;
                let pop = model.focus_pop_spring.value;

                // Sort back-to-front so the center focused cover renders ON TOP.
                let mut order: Vec<(usize, f32)> = (0..model.games.len())
                    .map(|i| (i, (i as f32 - pos).abs()))
                    .filter(|(_, d)| *d <= 2.65)
                    .collect();
                order.sort_by(|a, b| b.1.total_cmp(&a.1));

                for (i, dist) in order {
                    let g = &model.games[i];
                    let offset = i as f32 - pos;
                    let is_center = dist < 0.35;
                    let lift = (1.0 - (dist / 1.3).min(1.0)) * 9.0;
                    let scale = (1.0 / (1.0 + dist * 0.22)) * (if is_center { 0.96 + 0.08 * pop } else { 1.0 });
                    let cw = 112.0 * scale;
                    let ch = 152.0 * scale;
                    let cx = center_x + offset * 124.0;
                    let cy = base_y - lift;
                    let card = RectF::new(cx - cw * 0.5, cy - ch * 0.5, cw, ch);
                    let opacity = (1.0 - dist * 0.26).clamp(0.32, 1.0);

                    if is_center {
                        let c_acc = g.accent.unwrap_or(accent);
                        paint_glow(dc, full, GAMEBAR_RADIUS, cx, cy + 4.0, cw * 0.95, ch * 0.72, c_acc, 0.36);
                    }

                    let bmp_opt = g
                        .cover
                        .as_ref()
                        .and_then(|art| d2d.game_cover_cache.iter().find(|(id, _)| *id == art.id))
                        .map(|(_, b)| b);
                    if let Some(bmp) = bmp_opt {
                        paint_rounded_bmp(dc, bmp, card, 13.0 * scale, opacity);
                    } else {
                        let card_col = g
                            .accent
                            .unwrap_or(ColorRgba::from_hex(0x272A36, 1.0))
                            .with_alpha(0.36 * opacity);
                        unsafe {
                            dc.FillRoundedRectangle(&rr(card, 13.0 * scale), col(brush, card_col));
                        }
                        text(dc, scratch, brush, prim.with_alpha(opacity), &g.title, &f.chip, RectF::new(card.x + 8.0, card.y + 8.0, card.w - 16.0, card.h - 16.0), DWRITE_TEXT_ALIGNMENT_CENTER);
                    }

                    unsafe {
                        dc.DrawRoundedRectangle(
                            &rr(card, 13.0 * scale),
                            col(
                                brush,
                                if is_center {
                                    prim.with_alpha(0.92)
                                } else {
                                    ColorRgba::new(1.0, 1.0, 1.0, 0.14 * opacity)
                                },
                            ),
                            if is_center { 1.8 } else { 0.8 },
                            None,
                        );
                    }
                }

                // Active game metadata underneath center cover
                if let Some(sel) = model.games.get(model.selected_game) {
                    text(
                        dc,
                        scratch,
                        brush,
                        prim,
                        &sel.title,
                        &f.title,
                        RectF::new(40.0, 218.0, GAMEBAR_W - 80.0, 22.0),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                    let meta = format!(
                        "{}  ·  {}  ·  [A] Jugar",
                        sel.playtime_label(),
                        sel.store.to_ascii_uppercase()
                    );
                    text(
                        dc,
                        scratch,
                        brush,
                        sec,
                        &meta,
                        &f.sub,
                        RectF::new(40.0, 238.0, GAMEBAR_W - 80.0, 18.0),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                }
            }
        }
    }

    // Bottom hint bar
    let foot_txt = if !model.status_text.is_empty() {
        model.status_text.as_str()
    } else {
        "LB/RB Pestañas  ·  Stick / D-Pad Navegar  ·  RS Desplazar  ·  A Confirmar  ·  B Cerrar"
    };
    text(dc, scratch, brush, muted, foot_txt, &f.tiny, RectF::new(22.0, GAMEBAR_H - 26.0, GAMEBAR_W - 44.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER);

    unsafe { dc.EndDraw(None, None) }
}
