//! Island shell chrome: shadow, smoked glass tint, sheen, reactive album aura,
//! cursor spotlight, double hairline rim, and borderless expanded header.
//! ZERO `dc.PushLayer` calls.

use ailand_core::{
    ColorRgba, ExpandedAction, ExpandedHeaderLayout, HubTab, IslandModel, IslandState, RectF,
    ThemeId, ThemeSpec,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows_numerics::Vector2;

use super::{
    draw_text, paint_rounded_bitmap, paint_soft_spot, rounded_rect, set_color, to_d2d_color,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_shell_chrome(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    r: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    aura_override: Option<ColorRgba>,
    hover: f32,
    wash_bmp: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    // 1. Discreet quadratic contact shadow outside glass blur
    if theme.shadow_alpha > 0.01 {
        const STEPS: usize = 10;
        for i in 0..STEPS {
            let t = i as f32 / (STEPS - 1) as f32;
            let spread = 7.0 * (1.0 - t) + 0.7 * t;
            let y_off = 3.0 * (1.0 - t) + 0.5 * t;
            let a = theme.shadow_alpha * 0.145 * (1.0 - t * 0.75).powf(2.1) * (0.5 + 0.5 * t);
            let sr = RectF::new(
                pill.x - spread,
                pill.y - spread * 0.25 + y_off,
                pill.w + spread * 2.0,
                pill.h + spread * 0.90,
            );
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(sr, r + spread),
                    set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, a.clamp(0.0, 0.35))),
                );
            }
        }
        unsafe {
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            dc.FillRoundedRectangle(
                &rounded_rect(pill, r),
                set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.0)),
            );
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    // 2. Neutral smoked translucent tint + sheen
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, r), set_color(brush, theme.glass_tint));
    }
    paint_glass_sheen(dc, pill, r, theme.sheen_top, theme.sheen_bottom)?;

    // 3. Reactive Album Aura wash (or subtle static ambient tint in Album Aura theme)
    if model.theme == ThemeId::AlbumAura && model.media.has_media {
        paint_reactive_album_aura(dc, pill, r, model, theme, wash_bmp)?;
    } else if theme.aura_glow.a > 0.01 {
        paint_soft_spot(
            dc,
            pill,
            r,
            pill.x + pill.w * 0.22,
            pill.y + pill.h * 0.36,
            (pill.w * 0.55).max(30.0),
            (pill.h * 0.90).max(24.0),
            theme.aura_glow,
            (theme.aura_glow.a + hover * 0.04).clamp(0.0, 0.34),
        )?;
    }

    // 4. Cursor spotlight
    if translucent {
        paint_cursor_spotlight(dc, pill, r, model.cursor_dip, hover)?;
    }

    // 5. Hairline double rim
    paint_double_rim(dc, brush, pill, r, theme, aura_override, hover, model.aura_bass)
}

fn paint_glass_sheen(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    top_col: ColorRgba,
    bottom_col: ColorRgba,
) -> Result<()> {
    if top_col.a <= 0.004 && bottom_col.a <= 0.004 {
        return Ok(());
    }
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(top_col) },
        D2D1_GRADIENT_STOP {
            position: 0.45,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.0)),
        },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(bottom_col) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { X: pill.center_x(), Y: pill.y },
        endPoint: Vector2 { X: pill.center_x(), Y: pill.bottom() },
    };
    let brush = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}

fn paint_reactive_album_aura(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    wash_bmp: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let intensity = (model.settings.aura_intensity as f32 / 100.0).clamp(0.15, 1.0);
    let fallback = model.media.aura_color.unwrap_or(theme.accent);
    let [c_main, c_left, c_mid] = model
        .media
        .aura_palette
        .unwrap_or([fallback, fallback, fallback]);

    let is_compact = model.state == IslandState::Compact && pill.h <= 64.0;
    let b = model.aura_bass;
    let m = model.aura_mid;
    let hi = model.aura_high;
    let phase = model.aura_phase;
    let reactive = model.media.is_playing && model.settings.audio_reactive_waves;

    if let Some(wb) = wash_bmp {
        let wash_opacity = if is_compact {
            (0.28 + b * 0.14) * (0.65 + 0.55 * intensity)
        } else {
            (0.14 + b * 0.06) * (0.60 + 0.55 * intensity)
        };
        let _ = paint_rounded_bitmap(dc, wb, pill, radius, wash_opacity.min(0.55));
    }

    if is_compact {
        let drive = if reactive {
            (b * 0.6 + m * 0.3 + hi * 0.1).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let glow = (0.52 + 0.48 * drive) * (0.60 + 0.65 * intensity);
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * (0.80 - 0.05 * (phase * 0.65).sin()),
            pill.y + pill.h * 0.90,
            pill.w * (0.44 + b * 0.15),
            pill.h * 1.35,
            c_main,
            (0.32 + 0.28 * b) * glow,
        )?;
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * (0.14 + 0.04 * (phase * 0.55).sin()),
            pill.y + pill.h * 0.88,
            pill.w * 0.34,
            pill.h * 1.25,
            c_left,
            (0.26 + 0.20 * m) * glow,
        )?;
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * (0.50 + 0.10 * (phase * 0.85).sin()),
            pill.y + pill.h * 0.95,
            pill.w * 0.32,
            pill.h * 1.15,
            c_mid,
            (0.14 + 0.18 * hi) * glow,
        )?;
    } else {
        let drift = if reactive {
            (phase * 0.5).sin() * pill.w * 0.03
        } else {
            0.0
        };
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.18 + drift,
            pill.y + pill.h * 0.52,
            pill.w * (0.42 + 0.06 * b),
            pill.h * 0.78,
            c_main,
            (0.28 + 0.16 * b) * (0.60 + 0.60 * intensity),
        )?;
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.52 - drift * 0.5,
            pill.y + pill.h * 0.92,
            pill.w * 0.44,
            pill.h * 0.62,
            c_left,
            (0.18 + 0.12 * m) * (0.60 + 0.55 * intensity),
        )?;
    }
    Ok(())
}

fn paint_cursor_spotlight(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    cursor_dip: Option<(f32, f32)>,
    hover: f32,
) -> Result<()> {
    if hover <= 0.02 {
        return Ok(());
    }
    let Some((cx, cy)) = cursor_dip else {
        return Ok(());
    };
    let rad = (pill.w.max(pill.h) * 0.30).clamp(50.0, 92.0);
    paint_soft_spot(
        dc,
        pill,
        radius,
        cx,
        cy,
        rad,
        rad,
        ColorRgba::new(1.0, 1.0, 1.0, 1.0),
        0.065 * hover,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_double_rim(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    radius: f32,
    theme: ThemeSpec,
    aura_override: Option<ColorRgba>,
    hover: f32,
    aura_bass: f32,
) -> Result<()> {
    if theme.outer_rim.a > 0.01 {
        let outer = RectF::new(pill.x - 0.5, pill.y - 0.5, pill.w + 1.0, pill.h + 1.0);
        unsafe {
            dc.DrawRoundedRectangle(
                &rounded_rect(outer, radius + 0.5),
                set_color(brush, theme.outer_rim),
                1.0,
                None,
            );
        }
    }
    let base_top = aura_override
        .map(|a| {
            ColorRgba::new(
                a.r * 0.5 + 0.5,
                a.g * 0.5 + 0.5,
                a.b * 0.5 + 0.5,
                theme.border_top.a,
            )
        })
        .unwrap_or(theme.border_top);
    let top_col = base_top.with_alpha(
        (base_top.a + hover * 0.06 + if aura_override.is_some() { aura_bass * 0.08 } else { 0.0 })
            .clamp(0.0, 0.42),
    );
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(top_col) },
        D2D1_GRADIENT_STOP {
            position: 0.45,
            color: to_d2d_color(top_col.with_alpha(top_col.a * 0.4)),
        },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(theme.border_bottom) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { X: pill.center_x(), Y: pill.y },
        endPoint: Vector2 { X: pill.center_x(), Y: pill.bottom() },
    };
    let grad = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    let inner = RectF::new(pill.x + 0.5, pill.y + 0.5, pill.w - 1.0, pill.h - 1.0);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(inner, (radius - 0.5).max(0.0)), &grad, 1.0, None);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_expanded_header(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let header = ExpandedHeaderLayout::for_pill(pill);
    for (tab, rect) in header.tabs {
        let active = model.active_tab == tab;
        let hovered = model.hovered_action == Some(ExpandedAction::SelectTab(tab));
        draw_text(
            dc,
            scratch,
            brush,
            if active || hovered { prim_col } else { sec_col },
            translucent,
            tab.label(),
            if active { &formats.label } else { &formats.chip },
            RectF::new(rect.x, rect.y - 1.0, rect.w, 20.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if active {
            let dot_x = match tab {
                HubTab::Home => rect.x + 16.0,
                HubTab::Clipboard => rect.x + 36.0,
                HubTab::Shelf => rect.x + 21.0,
                HubTab::Weather => rect.x + 16.0,
            };
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: dot_x, Y: rect.bottom() - 2.0 },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    set_color(brush, prim_col),
                );
            }
        }
    }

    for (rect, action, kind) in [
        (header.gamebar_btn, ExpandedAction::OpenGameBar, HeaderIcon::Gamepad),
        (header.orb_btn, ExpandedAction::EnterOrb, HeaderIcon::Orb),
        (header.settings_btn, ExpandedAction::OpenSettings, HeaderIcon::Gear),
    ] {
        let hov = model.hovered_action == Some(action);
        if hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(rect, 13.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha)),
                );
            }
        }
        paint_header_icon(
            dc,
            brush,
            rect.center_x(),
            rect.center_y(),
            kind,
            if hov { prim_col } else { sec_col.with_alpha(0.82 * alpha) },
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum HeaderIcon { Gamepad, Orb, Gear }

fn paint_header_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    kind: HeaderIcon,
    c: ColorRgba,
) {
    let b = set_color(brush, c);
    unsafe {
        match kind {
            HeaderIcon::Gamepad => {
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 7.0, cy - 4.2, 14.0, 8.4), 3.6),
                    b,
                    1.25,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 4.2, Y: cy },
                    Vector2 { X: cx - 1.8, Y: cy },
                    b,
                    1.1,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 3.0, Y: cy - 1.2 },
                    Vector2 { X: cx - 3.0, Y: cy + 1.2 },
                    b,
                    1.1,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx + 3.0, Y: cy - 0.8 },
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    b,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx + 4.4, Y: cy + 0.9 },
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    b,
                );
            }
            HeaderIcon::Orb => {
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 5.5,
                        radiusY: 5.5,
                    },
                    b,
                    1.25,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    b,
                );
            }
            HeaderIcon::Gear => {
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    b,
                    1.35,
                    None,
                );
                for k in 0..6 {
                    let a = k as f32 * std::f32::consts::FRAC_PI_3;
                    dc.DrawLine(
                        Vector2 { X: cx + a.cos() * 4.5, Y: cy + a.sin() * 4.5 },
                        Vector2 { X: cx + a.cos() * 6.5, Y: cy + a.sin() * 6.5 },
                        b,
                        1.4,
                        None,
                    );
                }
            }
        }
    }
}
