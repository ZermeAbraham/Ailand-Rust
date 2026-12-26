//! Direct2D painting logic tuned to match Smooth's refined Live Glass aesthetic.

use ailand_core::{
    theme_spec, ColorRgba, ExpandedAction, ExpandedButtons, IslandModel, IslandState, RectF,
    ThemeSpec, EXPANDED_W, ORB_SIZE, TOAST_W,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::D2dContext;

#[inline]
fn to_d2d_color(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[inline]
fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

#[inline]
fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
fn set_color(brush: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe {
        brush.SetColor(&to_d2d_color(c));
    }
    brush
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    color: ColorRgba,
    translucent_shadow: bool,
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<()> {
    scratch.clear();
    scratch.extend(text.encode_utf16());
    unsafe {
        format.SetTextAlignment(align)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        if translucent_shadow {
            let shadow_rect = RectF::new(rect.x, rect.y + 0.85, rect.w, rect.h);
            let sb = set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.40 * color.a));
            dc.DrawText(
                scratch,
                format,
                &to_d2d_rect(shadow_rect),
                sb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        let b = set_color(brush, color);
        dc.DrawText(
            scratch,
            format,
            &to_d2d_rect(rect),
            b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

/// Subtle vertical depth gradient (`sheen_top -> transparent -> sheen_bottom`).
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
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(top_col),
        },
        D2D1_GRADIENT_STOP {
            position: 0.46,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.0)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: to_d2d_color(bottom_col),
        },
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
        startPoint: Vector2 {
            X: pill.center_x(),
            Y: pill.y,
        },
        endPoint: Vector2 {
            X: pill.center_x(),
            Y: pill.bottom(),
        },
    };
    let brush = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}

/// Soft radial aura glow matching the exact pill corner radius `r`.
fn paint_aura_glow(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    glow: ColorRgba,
) -> Result<()> {
    if glow.a <= 0.01 {
        return Ok(());
    }
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(glow),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: to_d2d_color(glow.with_alpha(0.0)),
        },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 {
            X: pill.x + pill.w * 0.28,
            Y: pill.y + pill.h * 0.30,
        },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: (pill.w * 0.65).max(24.0),
        radiusY: (pill.h * 0.95).max(24.0),
    };
    let brush_props = D2D1_BRUSH_PROPERTIES {
        opacity: 1.0,
        transform: Matrix3x2::identity(),
    };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&brush_props), &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}

/// Zero-layer cursor-following radial spotlight (directly clipped by `FillRoundedRectangle`).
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
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.08 * hover)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.0)),
        },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let rad = (pill.w.max(pill.h) * 0.32).clamp(52.0, 96.0);
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: cx, Y: cy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: rad,
        radiusY: rad,
    };
    let brush_props = D2D1_BRUSH_PROPERTIES {
        opacity: 1.0,
        transform: Matrix3x2::identity(),
    };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&brush_props), &collection)? };
    // Directly fills the exact rounded rect with ZERO offscreen layer allocation!
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}

/// Precision hairline double rim: dark outer silhouette + restrained inner gradient highlight.
fn paint_double_rim(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    radius: f32,
    theme: ThemeSpec,
    hover: f32,
) -> Result<()> {
    // 1. Crisp dark outer hairline (defines the silhouette cleanly on light or dark walls).
    if theme.outer_rim.a > 0.01 {
        let outer = RectF::new(pill.x - 0.5, pill.y - 0.5, pill.w + 1.0, pill.h + 1.0);
        let ob = set_color(brush, theme.outer_rim);
        unsafe {
            dc.DrawRoundedRectangle(&rounded_rect(outer, radius + 0.5), ob, 1.0, None);
        }
    }

    // 2. Restrained inner gradient hairline (brighter on top curve, nearly invisible on bottom).
    let top_col = theme
        .border_top
        .with_alpha((theme.border_top.a + hover * 0.06).clamp(0.0, 0.38));
    let mid_col = top_col.with_alpha(top_col.a * 0.42);
    let bot_col = theme.border_bottom;
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(top_col),
        },
        D2D1_GRADIENT_STOP {
            position: 0.45,
            color: to_d2d_color(mid_col),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: to_d2d_color(bot_col),
        },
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
        startPoint: Vector2 {
            X: pill.center_x(),
            Y: pill.y,
        },
        endPoint: Vector2 {
            X: pill.center_x(),
            Y: pill.bottom(),
        },
    };
    let grad = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    let inner = RectF::new(pill.x + 0.5, pill.y + 0.5, pill.w - 1.0, pill.h - 1.0);
    unsafe {
        dc.DrawRoundedRectangle(
            &rounded_rect(inner, (radius - 0.5).max(0.0)),
            &grad,
            1.0,
            None,
        );
    }

    // 3. Whisper-thin top curve specular catchlight (0.6px, zero chalky ring).
    if theme.specular_top.a > 0.01 && pill.w >= 30.0 && pill.h >= 24.0 {
        let s_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: to_d2d_color(theme.specular_top),
            },
            D2D1_GRADIENT_STOP {
                position: 0.28,
                color: to_d2d_color(theme.specular_top.with_alpha(0.0)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: to_d2d_color(theme.specular_top.with_alpha(0.0)),
            },
        ];
        let s_col = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                dc,
                &s_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?
        };
        let s_grad = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &s_col)? };
        let spec_rect = RectF::new(pill.x + 1.2, pill.y + 1.0, pill.w - 2.4, pill.h - 2.0);
        unsafe {
            dc.DrawRoundedRectangle(
                &rounded_rect(spec_rect, (radius - 1.0).max(0.0)),
                &s_grad,
                0.6,
                None,
            );
        }
    }
    Ok(())
}

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let theme = theme_spec(model.theme);
    let translucent = model.theme.uses_backdrop_blur();
    let geom = model.current_pill();
    let pill = geom.rect;
    let r = geom.radius;
    let hover = model.hover_spring.value.clamp(0.0, 1.0);

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }));
    }

    // 1. Deep, soft floating drop shadow (4 layers), punched 100% clean inside the glass.
    if theme.shadow_alpha > 0.01 {
        for (expand, y_off, alpha_mul) in [
            (16.0, 8.0, 0.11),
            (10.0, 5.0, 0.16),
            (5.0, 2.5, 0.22),
            (2.0, 1.0, 0.24),
        ] {
            let sr = RectF::new(
                pill.x - expand,
                pill.y - expand * 0.30 + y_off,
                pill.w + expand * 2.0,
                pill.h + expand * 1.40,
            );
            let sb = set_color(
                brush,
                ColorRgba::new(0.0, 0.0, 0.0, theme.shadow_alpha * alpha_mul),
            );
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(sr, r + expand), sb);
            }
        }
        let clear = set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.0));
        unsafe {
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            dc.FillRoundedRectangle(&rounded_rect(pill, r), clear);
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    // 2. Neutral smoked translucent tint + subtle depth gradient.
    let fill = set_color(brush, theme.glass_tint);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, r), fill);
    }
    paint_glass_sheen(dc, pill, r, theme.sheen_top, theme.sheen_bottom)?;

    // 3. Soft radial aura glow matching exact radius `r`.
    if theme.aura_glow.a > 0.01 {
        paint_aura_glow(
            dc,
            pill,
            r,
            theme
                .aura_glow
                .with_alpha((theme.aura_glow.a + hover * 0.05).clamp(0.0, 0.40)),
        )?;
    }

    // 4. Zero-layer cursor-following specular spotlight.
    if translucent {
        paint_cursor_spotlight(dc, pill, r, model.cursor_dip, hover)?;
    }

    // 5. Defined double hairline border (dark outer silhouette + subtle light inner rim).
    paint_double_rim(dc, brush, pill, r, theme, hover)?;

    // 6. State content with smooth geometry gating during morphs.
    match model.state {
        IslandState::Compact => {
            if pill.w >= 140.0 && pill.h >= 26.0 {
                paint_compact(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    model,
                    theme,
                    translucent,
                    hover,
                )?;
            }
        }
        IslandState::Expanded => {
            let alpha = ((pill.w - 290.0) / (EXPANDED_W - 290.0)).clamp(0.0, 1.0);
            if alpha > 0.05 {
                paint_expanded(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    model,
                    theme,
                    translucent,
                    alpha,
                )?;
            }
        }
        IslandState::Orb => {
            if pill.w >= ORB_SIZE * 0.55 {
                paint_orb(dc, brush, pill, theme, hover);
            }
        }
        IslandState::Toast => {
            let alpha = ((pill.w - 220.0) / (TOAST_W - 220.0)).clamp(0.0, 1.0);
            if alpha > 0.05 {
                paint_toast(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    model,
                    theme,
                    translucent,
                    alpha,
                )?;
            }
        }
    }

    unsafe { dc.EndDraw(None, None) }
}

#[allow(clippy::too_many_arguments)]
fn paint_compact(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    hover: f32,
) -> Result<()> {
    let dot_r = 4.0 + hover * 0.7;
    let dot_center = Vector2 {
        X: pill.x + 19.0,
        Y: pill.center_y(),
    };
    let halo = set_color(brush, theme.accent.with_alpha(0.24 + hover * 0.22));
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: dot_center,
                radiusX: dot_r + 3.0,
                radiusY: dot_r + 3.0,
            },
            halo,
        );
    }
    let accent = set_color(brush, theme.accent);
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: dot_center,
                radiusX: dot_r,
                radiusY: dot_r,
            },
            accent,
        );
    }

    let label_rect = RectF::new(pill.x + 34.0, pill.y, 94.0, pill.h);
    let label = if hover > 0.35 && model.private_mb > 0.0 {
        format!("{:.1} MB", model.private_mb)
    } else {
        String::from("Ailand")
    };
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_secondary,
        translucent,
        &label,
        &formats.label,
        label_rect,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let clock_rect = RectF::new(pill.right() - 78.0, pill.y, 62.0, pill.h);
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary,
        translucent,
        &model.clock_text,
        &formats.clock,
        clock_rect,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
    )?;
    Ok(())
}

fn paint_orb(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    theme: ThemeSpec,
    hover: f32,
) {
    let center = Vector2 {
        X: pill.center_x(),
        Y: pill.center_y(),
    };
    let ring = set_color(brush, theme.accent.with_alpha(0.38 + hover * 0.26));
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 11.5 + hover * 1.2,
                radiusY: 11.5 + hover * 1.2,
            },
            ring,
            1.8,
            None,
        );
    }
    let core = set_color(brush, theme.accent);
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 5.2 + hover * 1.0,
                radiusY: 5.2 + hover * 1.0,
            },
            core,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_toast(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let Some(toast) = model.toast.as_ref() else {
        return Ok(());
    };
    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    let halo = set_color(brush, theme.accent.with_alpha(0.24 * alpha));
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: 12.0,
                radiusY: 12.0,
            },
            halo,
        );
    }
    let accent_col = theme.accent.with_alpha(alpha);
    let accent = set_color(brush, accent_col);
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: 5.0,
                radiusY: 5.0,
            },
            accent,
        );
    }

    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary.with_alpha(theme.text_primary.a * alpha),
        translucent,
        &toast.title,
        &formats.toast_title,
        RectF::new(pill.x + 48.0, pill.y + 7.0, pill.w - 68.0, 20.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        theme
            .text_secondary
            .with_alpha(theme.text_secondary.a * alpha),
        translucent,
        &toast.subtitle,
        &formats.toast_sub,
        RectF::new(pill.x + 48.0, pill.y + 25.0, pill.w - 68.0, 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let bar_pad = 24.0;
    let bar_w = (pill.w - bar_pad * 2.0) * toast.progress();
    if bar_w > 2.0 {
        let bar = RectF::new(pill.x + bar_pad, pill.bottom() - 4.5, bar_w, 2.2);
        let bar_b = set_color(brush, accent_col);
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(bar, 1.1), bar_b);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_expanded(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let prim_col = theme.text_primary.with_alpha(theme.text_primary.a * alpha);
    let sec_col = theme
        .text_secondary
        .with_alpha(theme.text_secondary.a * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha);
    let active_hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.16 * alpha);

    // Header
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        "Ailand Native",
        &formats.title,
        RectF::new(pill.x + 18.0, pill.y + 14.0, 220.0, 28.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let badge_rect = RectF::new(pill.right() - 134.0, pill.y + 17.0, 116.0, 22.0);
    let badge_bg = set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha));
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(badge_rect, 11.0), badge_bg);
    }
    let badge_b = set_color(brush, hairline);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(badge_rect, 11.0), badge_b, 0.7, None);
    }
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        "Rust • DComp",
        &formats.metric_lbl,
        badge_rect,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    // Telemetry card (soft surface, hairline outline — no harsh bright border).
    let card = RectF::new(pill.x + 18.0, pill.y + 52.0, pill.w - 36.0, 60.0);
    let card_b = set_color(brush, theme.card_bg.with_alpha(theme.card_bg.a * alpha));
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(card, 14.0), card_b);
    }
    let border_b = set_color(brush, hairline);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(card, 14.0), border_b, 0.75, None);
    }
    let col_w = card.w / 3.0;
    let backdrop_label = match model.backdrop_mode {
        "HostBackdropLiquidGlass" => "Live GPU",
        "HostBackdropGaussianBlur" => "GPU Blur",
        _ => "Solid",
    };
    let metrics = [
        (format!("{:.1} MB", model.private_mb), "RAM Privada"),
        (format!("{:.1} MB", model.ws_mb), "Working Set"),
        (backdrop_label.to_string(), "Backdrop"),
    ];
    for (i, (val, lbl)) in metrics.iter().enumerate() {
        let cx = card.x + col_w * i as f32;
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            val,
            &formats.metric_val,
            RectF::new(cx + 4.0, card.y + 11.0, col_w - 8.0, 22.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            lbl,
            &formats.metric_lbl,
            RectF::new(cx + 4.0, card.y + 33.0, col_w - 8.0, 18.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    // Theme chips (Smooth style: clean tonal pills, zero heavy outline).
    let btns = ExpandedButtons::for_pill(pill);
    for (id, rect) in btns.theme_chips {
        let active = model.theme == id;
        let hovered = model.hovered_action == Some(ExpandedAction::SetTheme(id));
        let bg = if active {
            theme.chip_active_bg
        } else if hovered {
            theme.chip_hover_bg
        } else {
            theme.chip_bg
        };
        let bg_b = set_color(brush, bg.with_alpha(bg.a * alpha));
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(rect, 10.0), bg_b);
        }
        if active {
            let stroke = set_color(brush, active_hairline);
            unsafe {
                dc.DrawRoundedRectangle(&rounded_rect(rect, 10.0), stroke, 0.75, None);
            }
        }
        draw_text(
            dc,
            scratch,
            brush,
            if active || hovered { prim_col } else { sec_col },
            translucent,
            id.label(),
            &formats.chip,
            rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    // Action chips
    let action_items = [
        (btns.orb_btn, "Bolita", ExpandedAction::EnterOrb, false),
        (btns.toast_btn, "Toast", ExpandedAction::DemoToast, false),
        (
            btns.collapse_btn,
            "Contraer",
            ExpandedAction::Collapse,
            true,
        ),
    ];
    for (rect, label, action, is_primary) in action_items {
        let hovered = model.hovered_action == Some(action);
        let bg = if is_primary {
            theme
                .accent
                .with_alpha((if hovered { 0.32 } else { 0.22 }) * alpha)
        } else if hovered {
            theme.chip_hover_bg.with_alpha(theme.chip_hover_bg.a * alpha)
        } else {
            theme.chip_bg.with_alpha(theme.chip_bg.a * alpha)
        };
        let bg_b = set_color(brush, bg);
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(rect, 10.0), bg_b);
        }
        if is_primary {
            let stroke = set_color(brush, theme.accent.with_alpha(0.32 * alpha));
            unsafe {
                dc.DrawRoundedRectangle(&rounded_rect(rect, 10.0), stroke, 0.75, None);
            }
        }
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            label,
            &formats.chip,
            rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}
