//! Direct2D painting logic: discreet Smooth-style shadow, Live Glass, and Media Hub UI.

use ailand_core::{
    format_duration_ms, theme_spec, ColorRgba, ExpandedAction, ExpandedButtons, IslandModel,
    IslandState, RectF, ThemeId, ThemeSpec, EXPANDED_H, EXPANDED_W, ORB_SIZE, TOAST_W,
};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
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
            let sb = set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.42 * color.a));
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

/// Paints rounded artwork via a scaled `ID2D1BitmapBrush1` with ZERO offscreen layers.
fn paint_rounded_bitmap(
    dc: &ID2D1DeviceContext,
    bitmap: &ID2D1Bitmap1,
    dest: RectF,
    radius: f32,
    opacity: f32,
) -> Result<()> {
    let sz = unsafe { bitmap.GetSize() };
    if sz.width < 1.0 || sz.height < 1.0 || opacity <= 0.004 {
        return Ok(());
    }
    let sx = dest.w / sz.width;
    let sy = dest.h / sz.height;
    let transform = Matrix3x2 {
        M11: sx,
        M12: 0.0,
        M21: 0.0,
        M22: sy,
        M31: dest.x,
        M32: dest.y,
    };
    let bb_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    let b_props = D2D1_BRUSH_PROPERTIES {
        opacity: opacity.clamp(0.0, 1.0),
        transform,
    };
    let base_bmp: ID2D1Bitmap = bitmap.cast()?;
    let brush = unsafe { dc.CreateBitmapBrush(&base_bmp, Some(&bb_props), Some(&b_props))? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(dest, radius), &brush);
    }
    Ok(())
}

/// Draws 5 crisp vertical audio-reactive bars matching Smooth's pill aesthetic.
#[allow(clippy::too_many_arguments)]
fn paint_audio_bars(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    right_x: f32,
    center_y: f32,
    max_h: f32,
    bars: [f32; 5],
    playing: bool,
    color: ColorRgba,
) {
    let bar_w = 2.8;
    let gap = 2.4;
    let total_w = bar_w * 5.0 + gap * 4.0;
    let start_x = right_x - total_w;
    let b = set_color(brush, color);
    for (i, level) in bars.iter().enumerate() {
        let lvl = if playing {
            level.clamp(0.18, 1.0)
        } else {
            0.22
        };
        let bh = (max_h * lvl).max(3.5);
        let x = start_x + i as f32 * (bar_w + gap);
        let rect = RectF::new(x, center_y - bh * 0.5, bar_w, bh);
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(rect, bar_w * 0.5), b);
        }
    }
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

#[allow(clippy::too_many_arguments)]
fn paint_soft_spot(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    color: ColorRgba,
    peak_alpha: f32,
) -> Result<()> {
    let peak = peak_alpha.clamp(0.0, 0.85);
    if peak <= 0.004 || rx <= 1.0 || ry <= 1.0 {
        return Ok(());
    }
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: to_d2d_color(color.with_alpha(peak)),
        },
        D2D1_GRADIENT_STOP {
            position: 0.36,
            color: to_d2d_color(color.with_alpha(peak * 0.62)),
        },
        D2D1_GRADIENT_STOP {
            position: 0.70,
            color: to_d2d_color(color.with_alpha(peak * 0.20)),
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
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: cx, Y: cy },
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
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}

/// Paints the audio-reactive blurred Album Aura wash + drifting radial orbs (zero PushLayer).
fn paint_reactive_album_aura(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    wash_bmp: Option<&ID2D1Bitmap1>,
) -> Result<()> {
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
    let reactive = model.media.is_playing;

    if let Some(wb) = wash_bmp {
        let wash_opacity = if is_compact {
            0.30 + b * 0.14
        } else {
            0.14 + b * 0.07
        };
        let _ = paint_rounded_bitmap(dc, wb, pill, radius, wash_opacity);
    }

    if is_compact {
        let drive = (b * 0.62 + m * 0.30 + hi * 0.14).clamp(0.0, 1.0);
        let glow = if reactive { 0.56 + 0.44 * drive } else { 0.50 };

        // 1) Primary warm/dominant orb lower-right
        let main_cx = pill.x + pill.w * (0.82 - 0.04 * (phase * 0.65).sin() - m * 0.03);
        let main_cy = pill.y + pill.h * (0.88 + 0.05 * (phase * 0.45).cos());
        paint_soft_spot(
            dc,
            pill,
            radius,
            main_cx,
            main_cy,
            pill.w * (0.42 + b * 0.16),
            pill.h * (1.25 + b * 0.35),
            c_main,
            (0.28 + 0.30 * b) * glow,
        )?;

        // 2) Secondary ambient orb under the album artwork
        let left_cx = pill.x + pill.w * (0.16 + 0.04 * (phase * 0.55).sin() * (0.35 + m));
        let left_cy = pill.y + pill.h * 0.90;
        paint_soft_spot(
            dc,
            pill,
            radius,
            left_cx,
            left_cy,
            pill.w * (0.36 + m * 0.10),
            pill.h * 1.25,
            c_left,
            (0.24 + 0.22 * m + 0.12 * hi) * glow,
        )?;

        // 3) Tertiary drifting mid orb along the bottom edge
        let mid_cx = pill.x + pill.w * (0.50 + 0.12 * (phase * 0.85).sin() * (0.30 + 0.60 * m));
        let mid_cy = pill.y + pill.h * (0.96 - 0.06 * (phase * 0.70).cos());
        paint_soft_spot(
            dc,
            pill,
            radius,
            mid_cx,
            mid_cy,
            pill.w * (0.32 + m * 0.12),
            pill.h * 1.15,
            c_mid,
            (0.12 + 0.22 * m) * glow,
        )?;

        // 4) Subtle high-frequency shimmer near the artwork
        if hi > 0.05 {
            let hi_cx = pill.x + pill.w * (0.14 + 0.05 * (phase * 1.05).sin());
            let hi_cy = pill.y + pill.h * 0.72;
            paint_soft_spot(
                dc,
                pill,
                radius,
                hi_cx,
                hi_cy,
                pill.w * 0.24,
                pill.h * 0.90,
                c_left,
                0.20 * hi * glow,
            )?;
        }

        // Subtle dark top veil to keep single-line lyrics razor-sharp over bright covers.
        let veil_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: to_d2d_color(ColorRgba::new(0.027, 0.035, 0.055, 0.42)),
            },
            D2D1_GRADIENT_STOP {
                position: 0.65,
                color: to_d2d_color(ColorRgba::new(0.031, 0.039, 0.063, 0.16)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: to_d2d_color(ColorRgba::new(0.0, 0.0, 0.0, 0.0)),
            },
        ];
        let v_col = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                dc,
                &veil_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?
        };
        let v_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                X: pill.center_x(),
                Y: pill.y,
            },
            endPoint: Vector2 {
                X: pill.center_x(),
                Y: pill.y + pill.h * 0.58,
            },
        };
        let v_brush = unsafe { dc.CreateLinearGradientBrush(&v_props, None, &v_col)? };
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(pill, radius), &v_brush);
        }
    } else {
        let drift = if reactive {
            (phase * 0.55).sin() * pill.w * 0.035
        } else {
            0.0
        };
        let bass_boost = if reactive { 1.0 + 0.42 * b } else { 1.0 };

        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.18 + drift,
            pill.y + pill.h * 0.48,
            pill.w * (0.44 + 0.06 * b),
            pill.h * 0.72,
            c_main,
            (0.28 * bass_boost).min(0.46),
        )?;
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.54 - drift * 0.5,
            pill.y + pill.h * 0.92,
            pill.w * 0.46,
            pill.h * 0.62,
            c_left,
            (0.18 + 0.14 * m).min(0.34),
        )?;
        paint_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.84,
            pill.y + pill.h * 0.82,
            pill.w * 0.34,
            pill.h * 0.55,
            c_mid,
            (0.12 + 0.10 * hi).min(0.24),
        )?;
    }

    Ok(())
}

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
            X: pill.x + pill.w * 0.24,
            Y: pill.y + pill.h * 0.32,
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
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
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
        let ob = set_color(brush, theme.outer_rim);
        unsafe {
            dc.DrawRoundedRectangle(&rounded_rect(outer, radius + 0.5), ob, 1.0, None);
        }
    }

    let base_top = aura_override
        .map(|a| ColorRgba::new(a.r * 0.5 + 0.5, a.g * 0.5 + 0.5, a.b * 0.5 + 0.5, theme.border_top.a))
        .unwrap_or(theme.border_top);
    let bass_boost = if aura_override.is_some() {
        aura_bass * 0.10
    } else {
        0.0
    };
    let top_col = base_top.with_alpha((base_top.a + hover * 0.06 + bass_boost).clamp(0.0, 0.42));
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
    // Upload/cache artwork and blurred wash bitmaps BEFORE grabbing immutable borrows.
    d2d.sync_artwork(model.media.artwork.as_ref());
    d2d.sync_aura_wash(model.media.aura_wash.as_ref());

    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let art_bmp = d2d.artwork_cache.as_ref().map(|(_, b)| b);
    let wash_bmp = d2d.wash_cache.as_ref().map(|(_, b)| b);
    let theme = theme_spec(model.theme);
    let translucent = model.theme.uses_backdrop_blur();
    let geom = model.current_pill();
    let pill = geom.rect;
    let r = geom.radius;
    let hover = model.hover_spring.value.clamp(0.0, 1.0);
    let accent_col = model.effective_accent();
    let aura_override = if model.theme == ThemeId::AlbumAura && model.media.has_media {
        model.media.aura_color
    } else {
        None
    };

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

    // 1. Tight, discreet Smooth-style contact shadow (10 smooth quadratic micro-steps, zero banding!).
    if theme.shadow_alpha > 0.01 {
        const STEPS: usize = 10;
        for i in 0..STEPS {
            let t = i as f32 / (STEPS - 1) as f32; // 0 = outer edge, 1 = tight inner contact
            let spread = 7.0 * (1.0 - t) + 0.7 * t;
            let y_off = 3.0 * (1.0 - t) + 0.5 * t;
            let a = theme.shadow_alpha * 0.145 * (1.0 - t * 0.75).powf(2.1) * (0.5 + 0.5 * t);
            let sr = RectF::new(
                pill.x - spread,
                pill.y - spread * 0.25 + y_off,
                pill.w + spread * 2.0,
                pill.h + spread * 0.90,
            );
            let sb = set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, a.clamp(0.0, 0.35)));
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(sr, r + spread), sb);
            }
        }
        // Punch interior clean so shadow stays 100% outside the glass blur.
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

    // 3. Audio-reactive blurred Album Aura wash + drifting radial orbs (or static fallback glow).
    if model.theme == ThemeId::AlbumAura && model.media.has_media {
        paint_reactive_album_aura(dc, pill, r, model, theme, wash_bmp)?;
    } else if theme.aura_glow.a > 0.01 {
        let glow_col = theme
            .aura_glow
            .with_alpha((theme.aura_glow.a + hover * 0.05).clamp(0.0, 0.40));
        paint_aura_glow(dc, pill, r, glow_col)?;
    }

    // 4. Zero-layer cursor-following specular spotlight.
    if translucent {
        paint_cursor_spotlight(dc, pill, r, model.cursor_dip, hover)?;
    }

    // 5. Defined double hairline border (subtly pulses with bass in Album Aura).
    paint_double_rim(
        dc,
        brush,
        pill,
        r,
        theme,
        aura_override,
        hover,
        model.aura_bass,
    )?;

    // 6. State content (mutually exclusive collapse/expand fade so text never collides).
    match model.state {
        IslandState::Compact => {
            let compact_alpha = ((72.0 - pill.h) / 24.0).clamp(0.0, 1.0);
            if compact_alpha > 0.04 && pill.w >= 140.0 && pill.h >= 26.0 {
                if model.media.has_media && pill.w >= 210.0 {
                    paint_compact_media(
                        dc,
                        brush,
                        &mut d2d.utf16_scratch,
                        &d2d.formats,
                        pill,
                        model,
                        theme,
                        accent_col,
                        translucent,
                        compact_alpha,
                        art_bmp,
                    )?;
                } else {
                    paint_compact_idle(
                        dc,
                        brush,
                        &mut d2d.utf16_scratch,
                        &d2d.formats,
                        pill,
                        model,
                        theme,
                        accent_col,
                        translucent,
                        hover,
                        compact_alpha,
                    )?;
                }
            }
        }
        IslandState::Expanded => {
            let w_alpha = ((pill.w - 310.0) / (EXPANDED_W - 310.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 110.0) / (EXPANDED_H - 110.0)).clamp(0.0, 1.0);
            let alpha = w_alpha.min(h_alpha);
            if alpha > 0.05 {
                paint_expanded(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    model,
                    theme,
                    accent_col,
                    translucent,
                    alpha,
                    art_bmp,
                )?;
            }
        }
        IslandState::Orb => {
            if pill.w >= ORB_SIZE * 0.55 {
                paint_orb(dc, brush, pill, accent_col, hover);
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
                    accent_col,
                    translucent,
                    alpha,
                )?;
            }
        }
    }

    unsafe { dc.EndDraw(None, None) }
}

#[allow(clippy::too_many_arguments)]
fn paint_compact_idle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    hover: f32,
    alpha: f32,
) -> Result<()> {
    let dot_r = 4.0 + hover * 0.7;
    let dot_center = Vector2 {
        X: pill.x + 19.0,
        Y: pill.center_y(),
    };
    let halo = set_color(brush, accent_col.with_alpha((0.24 + hover * 0.22) * alpha));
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
    let accent = set_color(brush, accent_col.with_alpha(accent_col.a * alpha));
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
        theme
            .text_secondary
            .with_alpha(theme.text_secondary.a * alpha),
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
        theme.text_primary.with_alpha(theme.text_primary.a * alpha),
        translucent,
        &model.clock_text,
        &formats.clock,
        clock_rect,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_compact_media(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let art_s = 26.0;
    let art_rect = RectF::new(pill.x + 8.0, pill.center_y() - art_s * 0.5, art_s, art_s);
    if let Some(bmp) = artwork {
        let _ = paint_rounded_bitmap(dc, bmp, art_rect, 13.0, alpha);
    } else {
        let bg = set_color(brush, accent_col.with_alpha(0.28 * alpha));
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(art_rect, 13.0), bg);
        }
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            false,
            "♪",
            &formats.label,
            art_rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    let bars_right = pill.right() - 12.0;
    let text_x = art_rect.right() + 9.0;
    let text_w = (bars_right - 34.0 - text_x).max(40.0);

    let (top_line, sub_line) = model
        .active_compact_display_lines()
        .unwrap_or((model.media.title.as_str(), model.media.artist.as_str()));

    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary.with_alpha(theme.text_primary.a * alpha),
        translucent,
        top_line,
        &formats.label,
        RectF::new(text_x, pill.center_y() - 16.5, text_w, 17.5),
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
        sub_line,
        &formats.sub,
        RectF::new(text_x, pill.center_y() + 0.5, text_w, 15.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    paint_audio_bars(
        dc,
        brush,
        bars_right,
        pill.center_y(),
        18.0,
        model.media.audio_bars,
        model.media.is_playing,
        accent_col.with_alpha(accent_col.a * alpha),
    );
    Ok(())
}

fn paint_orb(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    accent_col: ColorRgba,
    hover: f32,
) {
    let center = Vector2 {
        X: pill.center_x(),
        Y: pill.center_y(),
    };
    let ring = set_color(brush, accent_col.with_alpha(0.38 + hover * 0.26));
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
    let core = set_color(brush, accent_col);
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
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let Some(toast) = model.toast.as_ref() else {
        return Ok(());
    };
    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    let halo = set_color(brush, accent_col.with_alpha(0.24 * alpha));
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
    let accent = set_color(brush, accent_col.with_alpha(alpha));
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
        let bar_b = set_color(brush, accent_col.with_alpha(alpha));
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(bar, 1.1), bar_b);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_media_button(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    kind: ExpandedAction,
    is_playing: bool,
    hovered: bool,
    accent_col: ColorRgba,
    alpha: f32,
) {
    let bg = if kind == ExpandedAction::MediaPlayPause {
        accent_col.with_alpha((if hovered { 0.42 } else { 0.30 }) * alpha)
    } else if hovered {
        ColorRgba::new(1.0, 1.0, 1.0, 0.16 * alpha)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)
    };
    let bg_b = set_color(brush, bg);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(rect, rect.h * 0.5), bg_b);
    }

    let fg = set_color(brush, ColorRgba::new(0.97, 0.97, 0.99, 0.96 * alpha));
    let cx = rect.center_x();
    let cy = rect.center_y();
    match kind {
        ExpandedAction::MediaPlayPause if is_playing => unsafe {
            dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 4.5, cy - 5.5, 3.0, 11.0), 1.0), fg);
            dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 1.5, cy - 5.5, 3.0, 11.0), 1.0), fg);
        },
        ExpandedAction::MediaPlayPause => unsafe {
            // Clean vector play icon built from slim tapered bars.
            for k in 0..5 {
                let t = k as f32 / 4.0;
                let h = 11.0 * (1.0 - t * 0.78);
                dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 3.5 + t * 7.2, cy - h * 0.5, 2.0, h)), fg);
            }
        },
        ExpandedAction::MediaPrev => unsafe {
            dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 5.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
            for k in 0..4 {
                let t = k as f32 / 3.0;
                let h = 8.5 * (1.0 - t * 0.75);
                dc.FillRectangle(&to_d2d_rect(RectF::new(cx + 3.0 - t * 5.2, cy - h * 0.5, 1.8, h)), fg);
            }
        },
        ExpandedAction::MediaNext => unsafe {
            dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 3.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
            for k in 0..4 {
                let t = k as f32 / 3.0;
                let h = 8.5 * (1.0 - t * 0.75);
                dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 4.8 + t * 5.2, cy - h * 0.5, 1.8, h)), fg);
            }
        },
        _ => {}
    }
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
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let prim_col = theme.text_primary.with_alpha(theme.text_primary.a * alpha);
    let sec_col = theme
        .text_secondary
        .with_alpha(theme.text_secondary.a * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha);
    let active_hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.16 * alpha);
    let btns = ExpandedButtons::for_pill(pill);

    // Header
    draw_text(
        dc,
        scratch,
        brush,
        prim_col,
        translucent,
        "Ailand Native",
        &formats.title,
        RectF::new(pill.x + 18.0, pill.y + 13.0, 200.0, 28.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let backdrop_short = match model.backdrop_mode {
        "HostBackdropLiquidGlass" => "Live GPU",
        "HostBackdropGaussianBlur" => "GPU Blur",
        _ => "Solid",
    };
    let badge_text = format!("{:.1} MB • {backdrop_short}", model.private_mb);
    let badge_rect = RectF::new(pill.right() - 166.0, pill.y + 16.0, 148.0, 22.0);
    let badge_bg = set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.07 * alpha));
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
        &badge_text,
        &formats.metric_lbl,
        badge_rect,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    // Top Card: Live Media Hub when playing/loaded, otherwise crisp Telemetry Card.
    let card = btns.media_card;
    let card_b = set_color(brush, theme.card_bg.with_alpha(theme.card_bg.a * alpha));
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(card, 14.0), card_b);
    }
    let border_b = set_color(brush, hairline);
    unsafe {
        dc.DrawRoundedRectangle(&rounded_rect(card, 14.0), border_b, 0.75, None);
    }

    if model.media.has_media {
        let art_rect = RectF::new(card.x + 12.0, card.y + 12.0, 56.0, 56.0);
        if let Some(bmp) = artwork {
            let _ = paint_rounded_bitmap(dc, bmp, art_rect, 12.0, alpha);
        } else {
            let bg = set_color(brush, accent_col.with_alpha(0.24 * alpha));
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(art_rect, 12.0), bg);
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col,
                false,
                "♪",
                &formats.title,
                art_rect,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }

        let tx = art_rect.right() + 12.0;
        let tw = (btns.media_prev.x - 10.0 - tx).max(60.0);
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.media.title,
            &formats.clock,
            RectF::new(tx, card.y + 11.0, tw, 20.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let pos_ms = model.effective_position_ms();
        let artist_or_lyric = model
            .media
            .active_lyric(pos_ms)
            .unwrap_or(model.media.artist.as_str());
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            artist_or_lyric,
            &formats.sub,
            RectF::new(tx, card.y + 30.0, tw, 17.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        // Time + progress bar
        let time_str = if model.media.duration_ms > 0 {
            format!(
                "{} / {}",
                format_duration_ms(pos_ms),
                format_duration_ms(model.media.duration_ms)
            )
        } else {
            format_duration_ms(pos_ms)
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col.with_alpha(sec_col.a * 0.8),
            translucent,
            &time_str,
            &formats.metric_lbl,
            RectF::new(tx, card.y + 49.0, tw, 14.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        let prog = if model.media.duration_ms > 0 {
            (pos_ms as f32 / model.media.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let track_rect = RectF::new(tx, card.bottom() - 12.0, card.right() - 12.0 - tx, 3.0);
        let track_bg = set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha));
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(track_rect, 1.5), track_bg);
        }
        if prog > 0.005 {
            let fill_r = RectF::new(track_rect.x, track_rect.y, track_rect.w * prog, track_rect.h);
            let fill_b = set_color(brush, accent_col.with_alpha(alpha));
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(fill_r, 1.5), fill_b);
            }
        }

        // Vector media buttons
        paint_media_button(
            dc,
            brush,
            btns.media_prev,
            ExpandedAction::MediaPrev,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaPrev),
            accent_col,
            alpha,
        );
        paint_media_button(
            dc,
            brush,
            btns.media_play,
            ExpandedAction::MediaPlayPause,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaPlayPause),
            accent_col,
            alpha,
        );
        paint_media_button(
            dc,
            brush,
            btns.media_next,
            ExpandedAction::MediaNext,
            model.media.is_playing,
            model.hovered_action == Some(ExpandedAction::MediaNext),
            accent_col,
            alpha,
        );
    } else {
        let col_w = card.w / 3.0;
        let metrics = [
            (format!("{:.1} MB", model.private_mb), "RAM Privada"),
            (format!("{:.1} MB", model.ws_mb), "Working Set"),
            (backdrop_short.to_string(), "Backdrop"),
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
                RectF::new(cx + 4.0, card.y + 22.0, col_w - 8.0, 22.0),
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
                RectF::new(cx + 4.0, card.y + 44.0, col_w - 8.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }
    }

    // Theme chips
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
            accent_col.with_alpha((if hovered { 0.34 } else { 0.24 }) * alpha)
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
            let stroke = set_color(brush, accent_col.with_alpha(0.35 * alpha));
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
