//! Direct2D painting logic reusing a single solid brush and UTF-16 scratch buffer.

use ailand_core::{
    theme_spec, ColorRgba, ExpandedButtons, IslandModel, IslandState, RectF, ThemeId, ThemeSpec,
    EXPANDED_W, ORB_SIZE, TOAST_W,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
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
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<()> {
    scratch.clear();
    scratch.extend(text.encode_utf16());
    let b = set_color(brush, color);
    unsafe {
        format.SetTextAlignment(align)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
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

fn paint_aura_glow(dc: &ID2D1DeviceContext, pill: RectF, glow: ColorRgba) -> Result<()> {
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
    let rx = (pill.w * 0.60).max(20.0);
    let ry = (pill.h * 0.90).max(20.0);
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 {
            X: pill.x + pill.w * 0.25,
            Y: pill.y + pill.h * 0.35,
        },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: rx,
        radiusY: ry,
    };
    let brush_props = D2D1_BRUSH_PROPERTIES {
        opacity: 1.0,
        transform: Matrix3x2::identity(),
    };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&brush_props), &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, pill.h.min(pill.w) * 0.5), &brush);
    }
    Ok(())
}

fn paint_specular_highlight(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    color: ColorRgba,
) -> Result<()> {
    if color.a <= 0.01 || pill.w < 24.0 || pill.h < 20.0 {
        return Ok(());
    }
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(color),
        },
        D2D1_GRADIENT_STOP {
            position: 0.48,
            color: to_d2d_color(color.with_alpha(color.a * 0.25)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: to_d2d_color(color.with_alpha(0.0)),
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
            Y: pill.y + 0.5,
        },
        endPoint: Vector2 {
            X: pill.center_x(),
            Y: pill.y + pill.h * 0.52,
        },
    };
    let brush = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    let inner = RectF::new(pill.x + 1.0, pill.y + 1.0, pill.w - 2.0, pill.h - 2.0);
    unsafe {
        dc.DrawRoundedRectangle(
            &rounded_rect(inner, (radius - 1.0).max(0.0)),
            &brush,
            1.1,
            None,
        );
    }
    Ok(())
}

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let theme = theme_spec(model.theme);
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

    // 1. Subtle layered drop shadow (skipped on OLED Pure).
    if theme.shadow_alpha > 0.01 {
        for (expand, y_off, alpha_mul) in [(8.0, 4.0, 0.22), (4.0, 2.0, 0.34)] {
            let sr = RectF::new(
                pill.x - expand,
                pill.y - expand * 0.4 + y_off,
                pill.w + expand * 2.0,
                pill.h + expand * 1.4,
            );
            let sb = set_color(
                brush,
                ColorRgba::new(0.0, 0.0, 0.0, theme.shadow_alpha * alpha_mul),
            );
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(sr, r + expand), sb);
            }
        }
    }

    // 2. Glass tint fill (+ slight brightness lift on hover).
    let tint_alpha = (theme.glass_tint.a + hover * 0.06).clamp(0.0, 1.0);
    let fill = set_color(brush, theme.glass_tint.with_alpha(tint_alpha));
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, r), fill);
    }

    // 3. Soft radial aura glow inside the pill.
    if theme.aura_glow.a > 0.01 || hover > 0.02 {
        let glow = if theme.aura_glow.a > 0.01 {
            theme
                .aura_glow
                .with_alpha((theme.aura_glow.a + hover * 0.10).clamp(0.0, 0.6))
        } else {
            theme.accent.with_alpha(hover * 0.12)
        };
        paint_aura_glow(dc, pill, glow)?;
    }

    // 4. Outer glass border + top specular rim.
    let border_col = theme
        .border
        .with_alpha((theme.border.a + hover * 0.14).clamp(0.0, 0.75));
    let border = set_color(brush, border_col);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(pill, r), border, 1.0, None);
    }
    paint_specular_highlight(dc, pill, r, theme.specular_top)?;

    // 5. State content with smooth geometry gating during morphs.
    match model.state {
        IslandState::Compact => {
            if pill.w >= 140.0 && pill.h >= 28.0 {
                paint_compact(dc, brush, &mut d2d.utf16_scratch, &d2d.formats, pill, model, theme, hover)?;
            }
        }
        IslandState::Expanded => {
            let alpha = ((pill.w - 300.0) / (EXPANDED_W - 300.0)).clamp(0.0, 1.0);
            if alpha > 0.05 {
                paint_expanded(dc, brush, &mut d2d.utf16_scratch, &d2d.formats, pill, model, theme, alpha)?;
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
                paint_toast(dc, brush, &mut d2d.utf16_scratch, &d2d.formats, pill, model, theme, alpha)?;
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
    hover: f32,
) -> Result<()> {
    let dot_r = 4.2 + hover * 0.6;
    let dot_center = Vector2 {
        X: pill.x + 19.0,
        Y: pill.center_y(),
    };
    let halo = set_color(brush, theme.accent.with_alpha(0.24 + hover * 0.16));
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

    let label_rect = RectF::new(pill.x + 34.0, pill.y, 92.0, pill.h);
    if hover > 0.4 && model.private_mb > 0.0 {
        let mem_str = format!("{:.1} MB", model.private_mb);
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_secondary,
            &mem_str,
            &formats.label,
            label_rect,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    } else {
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_secondary,
            "Ailand",
            &formats.label,
            label_rect,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    let clock_rect = RectF::new(pill.right() - 78.0, pill.y, 62.0, pill.h);
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary,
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
    let ring = set_color(brush, theme.accent.with_alpha(0.35 + hover * 0.25));
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 11.5,
                radiusY: 11.5,
            },
            ring,
            2.0,
            None,
        );
    }
    let core = set_color(brush, theme.accent);
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 5.5 + hover * 1.0,
                radiusY: 5.5 + hover * 1.0,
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
    alpha: f32,
) -> Result<()> {
    let Some(toast) = model.toast.as_ref() else {
        return Ok(());
    };
    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    let halo = set_color(brush, theme.accent.with_alpha(0.22 * alpha));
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
    alpha: f32,
) -> Result<()> {
    let prim_col = theme.text_primary.with_alpha(theme.text_primary.a * alpha);
    let sec_col = theme
        .text_secondary
        .with_alpha(theme.text_secondary.a * alpha);
    let accent_col = theme.accent.with_alpha(alpha);
    let card_col = theme.card_bg.with_alpha(theme.card_bg.a * alpha);
    let border_col = theme.border.with_alpha(theme.border.a * alpha);

    // Header
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        "Ailand Native",
        &formats.title,
        RectF::new(pill.x + 18.0, pill.y + 14.0, 220.0, 28.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let badge_rect = RectF::new(pill.right() - 140.0, pill.y + 17.0, 122.0, 22.0);
    let badge_bg = set_color(brush, theme.accent.with_alpha(0.18 * alpha));
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(badge_rect, 11.0), badge_bg);
    }
    draw_text(
        dc,
        scratch,
        brush,
        accent_col,
        "Rust • DComp",
        &formats.metric_lbl,
        badge_rect,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    // Telemetry card
    let card = RectF::new(pill.x + 18.0, pill.y + 52.0, pill.w - 36.0, 60.0);
    let card_b = set_color(brush, card_col);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(card, 14.0), card_b);
    }
    let border_b = set_color(brush, border_col);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(card, 14.0), border_b, 0.8, None);
    }
    let col_w = card.w / 3.0;
    let metrics = [
        (format!("{:.1} MB", model.private_mb), "RAM Privada"),
        (format!("{:.1} MB", model.ws_mb), "Working Set"),
        (
            if model.backdrop_mode == "HostBackdropGaussianBlur" {
                "GPU Blur".to_string()
            } else {
                "Solid".to_string()
            },
            "Backdrop",
        ),
    ];
    for (i, (val, lbl)) in metrics.iter().enumerate() {
        let cx = card.x + col_w * i as f32;
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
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
            lbl,
            &formats.metric_lbl,
            RectF::new(cx + 4.0, card.y + 33.0, col_w - 8.0, 18.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    // Theme chips
    let btns = ExpandedButtons::for_pill(pill);
    for (id, rect) in btns.theme_chips {
        let active = model.theme == id;
        let bg = if active {
            theme.chip_active_bg
        } else {
            theme.chip_bg
        };
        let bg_b = set_color(brush, bg.with_alpha(bg.a * alpha));
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(rect, 10.0), bg_b);
        }
        let stroke = set_color(brush, if active { accent_col } else { border_col });
        unsafe {
            dc.DrawRoundedRectangle(
                &rounded_rect(rect, 10.0),
                stroke,
                if active { 1.0 } else { 0.7 },
                None,
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            if active { prim_col } else { sec_col },
            id.label(),
            &formats.chip,
            rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    let action_items = [
        (btns.orb_btn, "Bolita", false),
        (btns.toast_btn, "Toast", false),
        (btns.collapse_btn, "Contraer", true),
    ];
    for (rect, label, is_primary) in action_items {
        let bg = if is_primary {
            theme.accent.with_alpha(0.24 * alpha)
        } else {
            theme.chip_bg.with_alpha(theme.chip_bg.a * alpha)
        };
        let bg_b = set_color(brush, bg);
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(rect, 10.0), bg_b);
        }
        let stroke = set_color(brush, if is_primary { accent_col } else { border_col });
        unsafe {
            dc.DrawRoundedRectangle(&rounded_rect(rect, 10.0), stroke, 0.8, None);
        }
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            label,
            &formats.chip,
            rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    let _ = ThemeId::ALL;
    Ok(())
}
