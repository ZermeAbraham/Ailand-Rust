//! Boxless Smooth/OLED Direct2D painter matching original Python `MinimalHubWidget`
//! and Nusa single-line compact lyrics. ZERO `dc.PushLayer` calls anywhere.

use ailand_core::{
    format_duration_ms, format_file_size, shelf_badge_label, theme_spec, wmo_to_icon, ColorRgba,
    ClipboardItemKind, ClipboardLayout, ExpandedAction, ExpandedButtons, ExpandedHeaderLayout,
    HubTab, IslandModel, IslandState, RectF, ShelfKind, ShelfLayout, ThemeId, ThemeSpec,
    WeatherIcon, WeatherLayout, CLIPBOARD_VISIBLE_ROWS, EXPANDED_H, EXPANDED_W, ORB_SIZE,
    SHELF_VISIBLE_TILES, TOAST_W,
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
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[inline]
fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

#[inline]
fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: to_d2d_rect(r), radiusX: radius, radiusY: radius }
}

#[inline]
fn set_color(brush: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { brush.SetColor(&to_d2d_color(c)); }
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
            let shadow_rect = RectF::new(rect.x, rect.y + 0.75, rect.w, rect.h);
            dc.DrawText(
                scratch,
                format,
                &to_d2d_rect(shadow_rect),
                set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.36 * color.a)),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        dc.DrawText(
            scratch,
            format,
            &to_d2d_rect(rect),
            set_color(brush, color),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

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
    let transform = Matrix3x2 {
        M11: dest.w / sz.width,
        M12: 0.0,
        M21: 0.0,
        M22: dest.h / sz.height,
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
    unsafe { dc.FillRoundedRectangle(&rounded_rect(dest, radius), &brush); }
    Ok(())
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
        D2D1_GRADIENT_STOP { position: 0.45, color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.0)) },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(bottom_col) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
    };
    let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { X: pill.center_x(), Y: pill.y },
        endPoint: Vector2 { X: pill.center_x(), Y: pill.bottom() },
    };
    let brush = unsafe { dc.CreateLinearGradientBrush(&lg_props, None, &collection)? };
    unsafe { dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush); }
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
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(color.with_alpha(peak)) },
        D2D1_GRADIENT_STOP { position: 0.36, color: to_d2d_color(color.with_alpha(peak * 0.56)) },
        D2D1_GRADIENT_STOP { position: 0.72, color: to_d2d_color(color.with_alpha(peak * 0.16)) },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(color.with_alpha(0.0)) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: cx, Y: cy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: rx,
        radiusY: ry,
    };
    let brush_props = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&brush_props), &collection)? };
    unsafe { dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush); }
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
        let drive = if reactive { (b * 0.6 + m * 0.3 + hi * 0.1).clamp(0.0, 1.0) } else { 0.0 };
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
        let drift = if reactive { (phase * 0.5).sin() * pill.w * 0.03 } else { 0.0 };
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
    paint_soft_spot(dc, pill, radius, cx, cy, rad, rad, ColorRgba::new(1.0, 1.0, 1.0, 1.0), 0.065 * hover)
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
        unsafe { dc.DrawRoundedRectangle(&rounded_rect(outer, radius + 0.5), set_color(brush, theme.outer_rim), 1.0, None); }
    }
    let base_top = aura_override
        .map(|a| ColorRgba::new(a.r * 0.5 + 0.5, a.g * 0.5 + 0.5, a.b * 0.5 + 0.5, theme.border_top.a))
        .unwrap_or(theme.border_top);
    let top_col = base_top.with_alpha((base_top.a + hover * 0.06 + if aura_override.is_some() { aura_bass * 0.08 } else { 0.0 }).clamp(0.0, 0.42));
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(top_col) },
        D2D1_GRADIENT_STOP { position: 0.45, color: to_d2d_color(top_col.with_alpha(top_col.a * 0.4)) },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(theme.border_bottom) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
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

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    d2d.sync_artwork(model.media.artwork.as_ref());
    d2d.sync_aura_wash(model.media.aura_wash.as_ref());

    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let art_bmp = d2d.artwork_cache.as_ref().map(|(_, b)| b);
    let wash_bmp = d2d.wash_cache.as_ref().map(|(_, b)| b);
    let theme = theme_spec(model.theme);
    let translucent = model.theme.uses_backdrop_blur();
    let geom = model.current_pill();
    let (ox, oy) = if model.theme == ThemeId::OledPure && model.settings.oled_care {
        model.oled_shift_dip
    } else {
        (0.0, 0.0)
    };
    let pill = RectF::new(geom.rect.x + ox, geom.rect.y + oy, geom.rect.w, geom.rect.h);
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
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    }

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
            dc.FillRoundedRectangle(&rounded_rect(pill, r), set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.0)));
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    // 2. Neutral smoked translucent tint + sheen
    unsafe { dc.FillRoundedRectangle(&rounded_rect(pill, r), set_color(brush, theme.glass_tint)); }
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
    paint_double_rim(dc, brush, pill, r, theme, aura_override, hover, model.aura_bass)?;

    // 6. Content by state
    match model.state {
        IslandState::Compact => {
            let alpha = ((72.0 - pill.h) / 24.0).clamp(0.0, 1.0);
            if alpha > 0.04 && pill.w >= 110.0 && pill.h >= 24.0 {
                if model.media.has_media && pill.w >= 180.0 {
                    paint_compact_media_nusa(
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
                        alpha,
                    )?;
                }
            }
        }
        IslandState::Expanded => {
            let w_alpha = ((pill.w - 330.0) / (EXPANDED_W - 330.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 105.0) / (EXPANDED_H - 105.0)).clamp(0.0, 1.0);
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
                paint_toast(dc, brush, &mut d2d.utf16_scratch, &d2d.formats, pill, model, theme, accent_col, translucent, alpha)?;
            }
        }
    }

    // 7. Zero-PushLayer drag overlay and drop burst
    if model.drag_active {
        paint_drag_overlay(dc, brush, &mut d2d.utf16_scratch, &d2d.formats, pill, r, accent_col, model.drag_pos_dip)?;
    } else if model.drop_burst_progress > 0.0 {
        paint_drop_burst(dc, pill, r, accent_col, model.drop_burst_progress, model.drop_burst_origin_dip)?;
    }

    unsafe { dc.EndDraw(None, None) }
}

/// Sleek idle compact pill: glowing accent gem + centered HH:MM clock + optional weather icon/temp.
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
    let cy = pill.center_y();
    let gx = pill.x + 16.0;
    let r_dot = 2.9 + hover * 0.5;
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: gx, Y: cy }, radiusX: r_dot + 3.2, radiusY: r_dot + 3.2 },
            set_color(brush, accent_col.with_alpha((0.26 + hover * 0.22) * alpha)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: gx, Y: cy }, radiusX: r_dot, radiusY: r_dot },
            set_color(brush, accent_col.with_alpha(alpha)),
        );
    }

    let has_weather = model.settings.mod_weather && model.weather.is_some();
    if let Some(w) = model.weather.as_ref().filter(|_| has_weather) {
        let clock_rect = RectF::new(pill.x + 26.0, pill.y, pill.w - 78.0, pill.h);
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            &model.clock_text,
            &formats.clock,
            clock_rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        paint_weather_icon(dc, brush, pill.right() - 42.0, cy, 6.5, wmo_to_icon(w.code, w.is_day), alpha);
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(0.92 * alpha),
            translucent,
            &model.weather_unit.format_short(w.temp_c),
            &formats.label,
            RectF::new(pill.right() - 32.0, pill.y, 24.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    } else {
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            &model.clock_text,
            &formats.clock,
            RectF::new(pill.x + 26.0, pill.y, pill.w - 40.0, pill.h),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

/// Nusa-style single-line compact media pill: circular artwork + ONLY the lyric verse (no duplicate title!).
#[allow(clippy::too_many_arguments)]
fn paint_compact_media_nusa(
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
    // Ultra-subtle bass breathing accent line along bottom edge
    if model.settings.audio_reactive_waves && model.media.is_playing && model.aura_bass > 0.04 {
        let wave_w = (pill.w - 40.0) * (0.35 + 0.55 * model.aura_bass);
        let wave_r = RectF::new(pill.center_x() - wave_w * 0.5, pill.bottom() - 2.6, wave_w, 1.8);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(wave_r, 0.9),
                set_color(brush, accent_col.with_alpha(0.45 * model.aura_bass * alpha)),
            );
        }
    }

    let art_s = 26.0;
    let art_rect = RectF::new(pill.x + 8.0, pill.center_y() - art_s * 0.5, art_s, art_s);
    if let Some(bmp) = artwork {
        let _ = paint_rounded_bitmap(dc, bmp, art_rect, 13.0, alpha);
    } else {
        unsafe { dc.FillRoundedRectangle(&rounded_rect(art_rect, 13.0), set_color(brush, accent_col.with_alpha(0.32 * alpha))); }
        draw_text(dc, scratch, brush, theme.text_primary.with_alpha(alpha), false, "♪", &formats.label, art_rect, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    let line = model.active_compact_lyric_line().unwrap_or_default();
    let tx = art_rect.right() + 10.0;
    let tw = (pill.right() - 16.0 - tx).max(40.0);
    draw_text(
        dc,
        scratch,
        brush,
        ColorRgba::new(1.0, 1.0, 1.0, 0.98 * alpha),
        translucent,
        &line,
        &formats.lyric,
        RectF::new(tx, pill.y + 1.0, tw, pill.h - 2.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )
}

fn paint_orb(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    accent_col: ColorRgba,
    hover: f32,
) {
    let center = Vector2 { X: pill.center_x(), Y: pill.center_y() };
    unsafe {
        dc.DrawEllipse(
            &D2D1_ELLIPSE { point: center, radiusX: 11.5 + hover * 1.2, radiusY: 11.5 + hover * 1.2 },
            set_color(brush, accent_col.with_alpha(0.40 + hover * 0.28)),
            1.8,
            None,
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: center, radiusX: 5.0 + hover * 1.0, radiusY: 5.0 + hover * 1.0 },
            set_color(brush, accent_col),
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
    let Some(toast) = model.toast.as_ref() else { return Ok(()); };
    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 12.0, radiusY: 12.0 },
            set_color(brush, accent_col.with_alpha(0.24 * alpha)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 5.0, radiusY: 5.0 },
            set_color(brush, accent_col.with_alpha(alpha)),
        );
    }
    draw_text(dc, scratch, brush, theme.text_primary.with_alpha(theme.text_primary.a * alpha), translucent, &toast.title, &formats.toast_title, RectF::new(pill.x + 48.0, pill.y + 7.0, pill.w - 68.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    draw_text(dc, scratch, brush, theme.text_secondary.with_alpha(theme.text_secondary.a * alpha), translucent, &toast.subtitle, &formats.toast_sub, RectF::new(pill.x + 48.0, pill.y + 25.0, pill.w - 68.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    let bar_w = (pill.w - 48.0) * toast.progress();
    if bar_w > 2.0 {
        unsafe { dc.FillRoundedRectangle(&rounded_rect(RectF::new(pill.x + 24.0, pill.bottom() - 4.5, bar_w, 2.2), 1.1), set_color(brush, accent_col.with_alpha(alpha))); }
    }
    Ok(())
}

// ── Boxless Expanded Hub (524 x 198, zero grey boxes!) ──────────────────────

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
    let prim_col = ColorRgba::new(0.98, 0.98, 1.0, alpha);
    let sec_col = ColorRgba::new(0.84, 0.86, 0.92, 0.62 * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.085 * alpha);

    // Borderless text header tabs + active dot + 3 minimal vector icon buttons (NO grey capsule!)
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
                    &D2D1_ELLIPSE { point: Vector2 { X: dot_x, Y: rect.bottom() - 2.0 }, radiusX: 2.0, radiusY: 2.0 },
                    set_color(brush, prim_col),
                );
            }
        }
    }

    // 3 borderless header icon buttons: Game Bar | Orb | Settings
    for (rect, action, kind) in [
        (header.gamebar_btn, ExpandedAction::OpenGameBar, HeaderIcon::Gamepad),
        (header.orb_btn, ExpandedAction::EnterOrb, HeaderIcon::Orb),
        (header.settings_btn, ExpandedAction::OpenSettings, HeaderIcon::Gear),
    ] {
        let hov = model.hovered_action == Some(action);
        if hov {
            unsafe { dc.FillRoundedRectangle(&rounded_rect(rect, 13.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha))); }
        }
        paint_header_icon(dc, brush, rect.center_x(), rect.center_y(), kind, if hov { prim_col } else { sec_col.with_alpha(0.82 * alpha) });
    }

    match model.active_tab {
        HubTab::Home => paint_tab_home_boxless(dc, brush, scratch, formats, pill, model, theme, accent_col, translucent, alpha, hairline, prim_col, sec_col, artwork),
        HubTab::Clipboard => paint_tab_clipboard_boxless(dc, brush, scratch, formats, pill, model, accent_col, translucent, alpha, hairline, prim_col, sec_col),
        HubTab::Shelf => paint_tab_shelf_boxless(dc, brush, scratch, formats, pill, model, theme, accent_col, translucent, alpha, hairline, prim_col, sec_col),
        HubTab::Weather => paint_tab_weather_boxless(dc, brush, scratch, formats, pill, model, accent_col, translucent, alpha, hairline, prim_col, sec_col),
    }
}

#[derive(Clone, Copy)]
enum HeaderIcon { Gamepad, Orb, Gear }

fn paint_header_icon(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, kind: HeaderIcon, c: ColorRgba) {
    let b = set_color(brush, c);
    unsafe {
        match kind {
            HeaderIcon::Gamepad => {
                dc.DrawRoundedRectangle(&rounded_rect(RectF::new(cx - 7.0, cy - 4.2, 14.0, 8.4), 3.6), b, 1.25, None);
                dc.DrawLine(Vector2 { X: cx - 4.2, Y: cy }, Vector2 { X: cx - 1.8, Y: cy }, b, 1.1, None);
                dc.DrawLine(Vector2 { X: cx - 3.0, Y: cy - 1.2 }, Vector2 { X: cx - 3.0, Y: cy + 1.2 }, b, 1.1, None);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 3.0, Y: cy - 0.8 }, radiusX: 0.9, radiusY: 0.9 }, b);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 4.4, Y: cy + 0.9 }, radiusX: 0.9, radiusY: 0.9 }, b);
            }
            HeaderIcon::Orb => {
                dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 5.5, radiusY: 5.5 }, b, 1.25, None);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 2.0, radiusY: 2.0 }, b);
            }
            HeaderIcon::Gear => {
                dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.0, radiusY: 4.0 }, b, 1.35, None);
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

/// Boxless Minimalist Home Split Canvas matching Python `MinimalHubWidget` (NO grey card boxes!).
#[allow(clippy::too_many_arguments)]
fn paint_tab_home_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    _theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
    artwork: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let btns = ExpandedButtons::for_pill(pill);

    // Single subtle vertical hairline divider separating left & right open panes
    unsafe {
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(btns.divider_x, btns.divider_top, 1.0, btns.divider_bottom - btns.divider_top)),
            set_color(brush, hairline),
        );
    }

    if model.media.has_media {
        // Soft atmospheric aura glow directly behind the album cover (NO grey card!)
        paint_soft_spot(
            dc,
            pill,
            24.0,
            btns.cover_rect.center_x(),
            btns.cover_rect.center_y(),
            66.0,
            66.0,
            accent_col,
            0.34 * alpha,
        )?;
        if let Some(bmp) = artwork {
            let _ = paint_rounded_bitmap(dc, bmp, btns.cover_rect, 12.0, alpha);
        } else {
            unsafe { dc.FillRoundedRectangle(&rounded_rect(btns.cover_rect, 12.0), set_color(brush, accent_col.with_alpha(0.28 * alpha))); }
            draw_text(dc, scratch, brush, prim_col, false, "♪", &formats.title, btns.cover_rect, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }

        let tx = btns.seek_bar.x;
        let tw = btns.seek_bar.w;
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.media.title,
            &formats.song_title,
            RectF::new(tx, btns.cover_rect.y + 1.0, tw, 21.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let sub = if !model.media.artist.is_empty() {
            model.media.artist.as_str()
        } else {
            "Música"
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            sub,
            &formats.sub,
            RectF::new(tx, btns.cover_rect.y + 21.0, tw, 17.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        // Sleek interactive thin progress slider with white circular knob
        let pos_ms = model.effective_position_ms();
        let prog = if model.media.duration_ms > 0 {
            (pos_ms as f32 / model.media.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let track_y = btns.seek_bar.center_y() - 1.0;
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(tx, track_y, tw, 2.2), 1.1),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.18 * alpha)),
            );
            let fill_w = (tw * prog).max(0.0);
            if fill_w > 1.0 {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(tx, track_y, fill_w, 2.2), 1.1),
                    set_color(brush, prim_col),
                );
            }
            let kx = tx + fill_w;
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: kx, Y: track_y + 1.1 }, radiusX: 3.6, radiusY: 3.6 },
                set_color(brush, prim_col),
            );
        }

        // Borderless Prev/Next + High-contrast solid white circular Play/Pause
        paint_minimal_media_btn(dc, brush, btns.media_prev, ExpandedAction::MediaPrev, model.media.is_playing, model.hovered_action == Some(ExpandedAction::MediaPrev), alpha);
        paint_minimal_media_btn(dc, brush, btns.media_play, ExpandedAction::MediaPlayPause, model.media.is_playing, model.hovered_action == Some(ExpandedAction::MediaPlayPause), alpha);
        paint_minimal_media_btn(dc, brush, btns.media_next, ExpandedAction::MediaNext, model.media.is_playing, model.hovered_action == Some(ExpandedAction::MediaNext), alpha);
    } else {
        // Idle left pane: large crisp clock + subtle weather & optional recent clip
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.clock_text,
            &formats.idle_clock,
            RectF::new(pill.x + 20.0, pill.y + 62.0, 160.0, 36.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            &format!("{} · {}", if model.media.has_media { "Pausado" } else { "Sin reproducción" }, model.theme.label()),
            &formats.sub,
            RectF::new(pill.x + 20.0, pill.y + 98.0, 240.0, 20.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if let Some(ref clip) = model.recent_clip {
            let idle_clip = RectF::new(pill.x + 18.0, pill.bottom() - 48.0, btns.divider_x - 16.0 - (pill.x + 18.0), 26.0);
            paint_recent_clip_pill(dc, brush, scratch, formats, idle_clip, &clip.preview_line(), alpha, prim_col, sec_col);
        }
    }

    // Right pane: Open weather + subtle translucent pill(s) (NO heavy boxes!)
    if let Some(ref w) = model.weather {
        paint_weather_icon(dc, brush, btns.weather_box.x + 14.0, btns.weather_box.center_y(), 9.5, wmo_to_icon(w.code, w.is_day), alpha);
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &model.weather_unit.format_short(w.temp_c),
            &formats.weather_hero,
            RectF::new(btns.weather_box.x + 32.0, btns.weather_box.y, 56.0, btns.weather_box.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            &w.city,
            &formats.tiny,
            RectF::new(btns.weather_box.x + 78.0, btns.weather_box.y, btns.weather_box.w - 80.0, btns.weather_box.h),
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
    } else {
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            "Ver clima",
            &formats.label,
            btns.weather_box,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    let top_hov = model.hovered_action == Some(if model.media.has_media { ExpandedAction::HomeOpenShelf } else { ExpandedAction::OpenGameBar });
    let top_label = if model.media.has_media {
        if model.shelf_items.is_empty() {
            "Estante".to_string()
        } else {
            format!("Estante · {}", model.shelf_items.len())
        }
    } else {
        "Game Bar".to_string()
    };
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(btns.right_pill_top, 14.0),
            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if top_hov { 0.13 * alpha } else { 0.068 * alpha })),
        );
    }
    draw_text(dc, scratch, brush, prim_col.with_alpha(0.90 * alpha), false, &top_label, &formats.chip, RectF::new(btns.right_pill_top.x + 12.0, btns.right_pill_top.y, btns.right_pill_top.w - 24.0, btns.right_pill_top.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;

    if model.media.has_media {
        if let Some(ref clip) = model.recent_clip {
            paint_recent_clip_pill(dc, brush, scratch, formats, btns.right_pill_bottom, &clip.preview_line(), alpha, prim_col, sec_col);
        } else {
            let bot_hov = model.hovered_action == Some(ExpandedAction::HomeOpenClipboard);
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(btns.right_pill_bottom, 13.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if bot_hov { 0.13 * alpha } else { 0.068 * alpha })),
                );
            }
            let clip_lbl = if model.clipboard_items.is_empty() {
                "Portapapeles".to_string()
            } else {
                format!("Portapapeles · {}", model.clipboard_items.len())
            };
            draw_text(dc, scratch, brush, sec_col.with_alpha(0.82 * alpha), false, &clip_lbl, &formats.sub, RectF::new(btns.right_pill_bottom.x + 12.0, btns.right_pill_bottom.y, btns.right_pill_bottom.w - 24.0, btns.right_pill_bottom.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;
        }
    } else {
        let bot_hov = model.hovered_action == Some(ExpandedAction::HomeOpenClipboard);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(btns.right_pill_bottom, 13.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if bot_hov { 0.13 * alpha } else { 0.068 * alpha })),
            );
        }
        draw_text(dc, scratch, brush, prim_col.with_alpha(0.88 * alpha), false, "Portapapeles", &formats.chip, RectF::new(btns.right_pill_bottom.x + 12.0, btns.right_pill_bottom.y, btns.right_pill_bottom.w - 24.0, btns.right_pill_bottom.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    }

    let _ = format_duration_ms;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_recent_clip_pill(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    rect: RectF,
    preview: &str,
    alpha: f32,
    prim: ColorRgba,
    sec: ColorRgba,
) {
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(rect, 13.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075 * alpha)));
    }
    let _ = draw_text(dc, scratch, brush, prim, false, &format!("Clip: {preview}"), &formats.tiny, RectF::new(rect.x + 10.0, rect.y, rect.w - 72.0, rect.h), DWRITE_TEXT_ALIGNMENT_LEADING);
    let close_r = RectF::new(rect.right() - 22.0, rect.center_y() - 9.0, 18.0, 18.0);
    let shelf_r = RectF::new(close_r.x - 36.0, rect.center_y() - 9.0, 34.0, 18.0);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(shelf_r, 6.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)));
    }
    let _ = draw_text(dc, scratch, brush, sec, false, "+Est", &formats.tiny, shelf_r, DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = draw_text(dc, scratch, brush, sec, false, "×", &formats.sub, close_r, DWRITE_TEXT_ALIGNMENT_CENTER);
}

#[allow(clippy::too_many_arguments)]
fn paint_minimal_media_btn(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    kind: ExpandedAction,
    is_playing: bool,
    hovered: bool,
    alpha: f32,
) {
    let is_play = kind == ExpandedAction::MediaPlayPause;
    if is_play {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: rect.center_x(), Y: rect.center_y() }, radiusX: rect.w * 0.5, radiusY: rect.h * 0.5 },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hovered { 0.92 * alpha } else { 0.98 * alpha })),
            );
        }
    } else if hovered {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: rect.center_x(), Y: rect.center_y() }, radiusX: rect.w * 0.5, radiusY: rect.h * 0.5 },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha)),
            );
        }
    }
    let fg = if is_play {
        set_color(brush, ColorRgba::new(0.05, 0.05, 0.07, alpha))
    } else {
        set_color(brush, ColorRgba::new(0.96, 0.97, 0.99, 0.94 * alpha))
    };
    let cx = rect.center_x();
    let cy = rect.center_y();
    unsafe {
        match kind {
            ExpandedAction::MediaPlayPause if is_playing => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 4.4, cy - 5.4, 2.8, 10.8), 1.0), fg);
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 1.6, cy - 5.4, 2.8, 10.8), 1.0), fg);
            }
            ExpandedAction::MediaPlayPause => {
                for k in 0..5 {
                    let t = k as f32 / 4.0;
                    let h = 11.2 * (1.0 - t * 0.80);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 3.6 + t * 7.2, cy - h * 0.5, 2.0, h)), fg);
                }
            }
            ExpandedAction::MediaPrev => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 5.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx + 3.0 - t * 5.2, cy - h * 0.5, 1.8, h)), fg);
                }
            }
            ExpandedAction::MediaNext => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx + 3.0, cy - 4.5, 2.0, 9.0), 0.8), fg);
                for k in 0..4 {
                    let t = k as f32 / 3.0;
                    let h = 8.4 * (1.0 - t * 0.78);
                    dc.FillRectangle(&to_d2d_rect(RectF::new(cx - 4.8 + t * 5.2, cy - h * 0.5, 1.8, h)), fg);
                }
            }
            _ => {}
        }
    }
}

/// Boxless flat hairline Clipboard list (3 visible rows, scrollable with mouse wheel).
#[allow(clippy::too_many_arguments)]
fn paint_tab_clipboard_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let layout = ClipboardLayout::for_pill(pill);

    // Borderless filter links + subtle Incognito/Clear chips
    for (filter, rect) in layout.filters {
        let active = model.clipboard_filter == filter;
        let hov = model.hovered_action == Some(ExpandedAction::ClipSetFilter(filter));
        draw_text(
            dc,
            scratch,
            brush,
            if active { prim_col } else if hov { prim_col.with_alpha(0.85 * alpha) } else { sec_col },
            translucent,
            filter.label(),
            if active { &formats.chip } else { &formats.tiny },
            rect,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    let incog = model.clipboard_incognito;
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(layout.incognito_btn, 10.0),
            set_color(brush, if incog { ColorRgba::from_hex(0xF59E0B, 0.28 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha) }),
        );
        dc.FillRoundedRectangle(
            &rounded_rect(layout.clear_btn, 10.0),
            set_color(brush, if model.hovered_action == Some(ExpandedAction::ClipClearUnpinned) { ColorRgba::from_hex(0xEF4444, 0.26 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha) }),
        );
    }
    draw_text(dc, scratch, brush, if incog { ColorRgba::from_hex(0xFDE68A, alpha) } else { sec_col }, false, "Incógnito", &formats.tiny, layout.incognito_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, sec_col, false, "Limpiar", &formats.tiny, layout.clear_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    let visible = model.visible_clipboard_count();
    if visible == 0 {
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            if incog { "Modo incógnito activo — no se guarda historial" } else { "Copia texto o imágenes para verlos aquí" },
            &formats.label,
            RectF::new(pill.x + 18.0, pill.y + 82.0, pill.w - 36.0, 90.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        return Ok(());
    }

    for i in 0..visible.min(CLIPBOARD_VISIBLE_ROWS) {
        let item = &model.clipboard_items[model.clipboard_scroll + i];
        let rr = layout.rows[i];
        let row_hov = matches!(
            model.hovered_action,
            Some(ExpandedAction::ClipCopy(idx) | ExpandedAction::ClipTogglePin(idx) | ExpandedAction::ClipSendToShelf(idx) | ExpandedAction::ClipDelete(idx)) if idx == i
        );
        if row_hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(rr.row_rect, 8.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06 * alpha)),
                );
            }
        }
        if i > 0 {
            unsafe {
                dc.FillRectangle(
                    &to_d2d_rect(RectF::new(rr.row_rect.x + 4.0, rr.row_rect.y - 2.0, rr.row_rect.w - 8.0, 1.0)),
                    set_color(brush, hairline),
                );
            }
        }

        let badge_r = RectF::new(rr.row_rect.x + 4.0, rr.row_rect.center_y() - 8.0, 28.0, 16.0);
        let (badge_col, badge_txt) = match item.kind {
            ClipboardItemKind::Image => (ColorRgba::from_hex(0xEC4899, 0.28 * alpha), "IMG"),
            ClipboardItemKind::Text => (ColorRgba::from_hex(0x38BDF8, 0.24 * alpha), "TXT"),
        };
        unsafe { dc.FillRoundedRectangle(&rounded_rect(badge_r, 5.0), set_color(brush, badge_col)); }
        draw_text(dc, scratch, brush, prim_col, false, badge_txt, &formats.tiny, badge_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

        let text_x = badge_r.right() + 9.0;
        let text_w = (rr.pin_btn.x - 8.0 - text_x).max(40.0);
        draw_text(dc, scratch, brush, prim_col, translucent, &item.preview_line(), &formats.sub, RectF::new(text_x, rr.row_rect.y, text_w, rr.row_rect.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;

        paint_clip_mini_icon(dc, brush, rr.pin_btn, ClipMiniIcon::Pin, item.pinned, model.hovered_action == Some(ExpandedAction::ClipTogglePin(i)), accent_col, alpha);
        paint_clip_mini_icon(dc, brush, rr.shelf_btn, ClipMiniIcon::ToShelf, false, model.hovered_action == Some(ExpandedAction::ClipSendToShelf(i)), ColorRgba::from_hex(0x38BDF8, 1.0), alpha);
        paint_clip_mini_icon(dc, brush, rr.del_btn, ClipMiniIcon::Delete, false, model.hovered_action == Some(ExpandedAction::ClipDelete(i)), ColorRgba::from_hex(0xEF4444, 1.0), alpha);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ClipMiniIcon { Pin, ToShelf, Delete }

#[allow(clippy::too_many_arguments)]
fn paint_clip_mini_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    icon: ClipMiniIcon,
    active: bool,
    hovered: bool,
    tint: ColorRgba,
    alpha: f32,
) {
    if active || hovered {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(rect, 6.0),
                set_color(brush, tint.with_alpha(if active { 0.30 * alpha } else { 0.22 * alpha })),
            );
        }
    }
    let fg = set_color(
        brush,
        if active || hovered { ColorRgba::new(0.98, 0.98, 1.0, alpha) } else { ColorRgba::new(0.84, 0.86, 0.90, 0.65 * alpha) },
    );
    let cx = rect.center_x();
    let cy = rect.center_y();
    unsafe {
        match icon {
            ClipMiniIcon::Pin => {
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 3.2, cy - 4.0, 6.4, 3.6), 1.4), fg);
                dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - 4.4, cy - 0.5, 8.8, 1.6), 0.8), fg);
                dc.DrawLine(Vector2 { X: cx, Y: cy + 1.1 }, Vector2 { X: cx, Y: cy + 4.8 }, fg, 1.3, None);
            }
            ClipMiniIcon::ToShelf => {
                dc.DrawLine(Vector2 { X: cx - 3.2, Y: cy + 3.2 }, Vector2 { X: cx + 3.2, Y: cy - 3.2 }, fg, 1.35, None);
                dc.DrawLine(Vector2 { X: cx - 0.6, Y: cy - 3.2 }, Vector2 { X: cx + 3.2, Y: cy - 3.2 }, fg, 1.35, None);
                dc.DrawLine(Vector2 { X: cx + 3.2, Y: cy - 3.2 }, Vector2 { X: cx + 3.2, Y: cy + 0.6 }, fg, 1.35, None);
            }
            ClipMiniIcon::Delete => {
                dc.DrawLine(Vector2 { X: cx - 3.0, Y: cy - 3.0 }, Vector2 { X: cx + 3.0, Y: cy + 3.0 }, fg, 1.3, None);
                dc.DrawLine(Vector2 { X: cx + 3.0, Y: cy - 3.0 }, Vector2 { X: cx - 3.0, Y: cy + 3.0 }, fg, 1.3, None);
            }
        }
    }
}

/// Clean horizontal desktop-shortcut Shelf (5 visible tiles, scrollable with mouse wheel).
#[allow(clippy::too_many_arguments)]
fn paint_tab_shelf_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    _theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    _hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let layout = ShelfLayout::for_pill(pill);
    let total = model.shelf_items.len();
    let sub_txt = if total == 0 {
        "Arrastra archivos, imágenes o notas aquí".to_string()
    } else {
        format!("{total} archivo(s) · Arrastra hacia fuera o doble clic")
    };
    draw_text(dc, scratch, brush, sec_col, translucent, &sub_txt, &formats.sub, layout.subtitle_rect, DWRITE_TEXT_ALIGNMENT_LEADING)?;

    for (rect, label, action, danger) in [
        (layout.paste_btn, "Pegar", ExpandedAction::ShelfPaste, false),
        (layout.clear_btn, "Vaciar", ExpandedAction::ShelfClearAll, true),
    ] {
        let hov = model.hovered_action == Some(action);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(rect, 10.0),
                set_color(
                    brush,
                    if hov && danger { ColorRgba::from_hex(0xEF4444, 0.28 * alpha) } else if hov { accent_col.with_alpha(0.28 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha) },
                ),
            );
        }
        draw_text(dc, scratch, brush, if hov { prim_col } else { sec_col }, false, label, &formats.tiny, rect, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    let visible = model.visible_shelf_count();
    if visible == 0 {
        paint_upload_arrow(dc, brush, layout.grid_rect.center_x(), layout.grid_rect.center_y() - 10.0, accent_col.with_alpha(0.85 * alpha));
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            "Suelta aquí o pulsa «Pegar»",
            &formats.sub,
            RectF::new(layout.grid_rect.x, layout.grid_rect.center_y() + 14.0, layout.grid_rect.w, 20.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        return Ok(());
    }

    for i in 0..visible.min(SHELF_VISIBLE_TILES) {
        let item = &model.shelf_items[model.shelf_scroll + i];
        let tr = layout.tiles[i];
        let hov = matches!(
            model.hovered_action,
            Some(ExpandedAction::ShelfTile(idx) | ExpandedAction::ShelfRemove(idx)) if idx == i
        );
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(tr.tile_rect, 12.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.10 * alpha } else { 0.045 * alpha })),
            );
        }
        let badge_col = match item.kind {
            ShelfKind::Folder => ColorRgba::from_hex(0xF59E0B, 0.30 * alpha),
            ShelfKind::Image => ColorRgba::from_hex(0xEC4899, 0.28 * alpha),
            ShelfKind::Text => ColorRgba::from_hex(0x38BDF8, 0.26 * alpha),
            ShelfKind::File => ColorRgba::from_hex(0x94A3B8, 0.24 * alpha),
        };
        let icon_r = RectF::new(tr.tile_rect.center_x() - 22.0, tr.tile_rect.y + 18.0, 44.0, 32.0);
        unsafe { dc.FillRoundedRectangle(&rounded_rect(icon_r, 8.0), set_color(brush, badge_col)); }
        draw_text(dc, scratch, brush, prim_col, false, &shelf_badge_label(item), &formats.tiny, icon_r, DWRITE_TEXT_ALIGNMENT_CENTER)?;

        draw_text(dc, scratch, brush, prim_col, translucent, &item.name, &formats.metric_lbl, RectF::new(tr.tile_rect.x + 5.0, tr.tile_rect.y + 58.0, tr.tile_rect.w - 10.0, 18.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let meta = if item.kind == ShelfKind::Folder { "Carpeta".to_string() } else { format_file_size(item.size_bytes) };
        draw_text(dc, scratch, brush, sec_col, translucent, &meta, &formats.tiny, RectF::new(tr.tile_rect.x + 5.0, tr.tile_rect.y + 76.0, tr.tile_rect.w - 10.0, 16.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;

        let rem_hov = model.hovered_action == Some(ExpandedAction::ShelfRemove(i));
        if rem_hov || hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(tr.remove_btn, 8.0),
                    set_color(brush, if rem_hov { ColorRgba::from_hex(0xEF4444, 0.72 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha) }),
                );
            }
            draw_text(dc, scratch, brush, prim_col, false, "×", &formats.tiny, tr.remove_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }
    }
    Ok(())
}

/// Boxless open Weather layout: hero | hairline | 6 hourly | hairline | 5 daily (zero grey boxes!).
#[allow(clippy::too_many_arguments)]
fn paint_tab_weather_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let layout = WeatherLayout::for_pill(pill);

    // Subtle unit & refresh pills
    let u_hov = model.hovered_action == Some(ExpandedAction::WeatherToggleUnit);
    let r_hov = model.hovered_action == Some(ExpandedAction::WeatherRefresh);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(layout.unit_btn, 10.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, if u_hov { 0.13 * alpha } else { 0.065 * alpha })));
        dc.FillRoundedRectangle(&rounded_rect(layout.refresh_btn, 10.0), set_color(brush, if r_hov { accent_col.with_alpha(0.28 * alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha) }));
    }
    draw_text(dc, scratch, brush, prim_col, false, &format!("°{}", model.weather_unit.as_str()), &formats.tiny, layout.unit_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, if r_hov { prim_col } else { sec_col }, false, "↻", &formats.label, layout.refresh_btn, DWRITE_TEXT_ALIGNMENT_CENTER)?;

    let Some(ref w) = model.weather else {
        let msg = if model.weather_loading {
            "Consultando Open-Meteo…"
        } else if let Some(ref err) = model.weather_error {
            err.as_str()
        } else {
            "Pulsa ↻ para cargar el clima local"
        };
        draw_text(dc, scratch, brush, sec_col, translucent, msg, &formats.label, RectF::new(layout.hero_rect.x, layout.hero_rect.y, layout.unit_btn.x - layout.hero_rect.x - 16.0, layout.hero_rect.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;
        return Ok(());
    };

    paint_weather_icon(dc, brush, layout.hero_rect.x + 22.0, layout.hero_rect.center_y(), 16.0, wmo_to_icon(w.code, w.is_day), alpha);
    draw_text(dc, scratch, brush, prim_col, translucent, &model.weather_unit.format_short(w.temp_c), &formats.temp_big, RectF::new(layout.hero_rect.x + 48.0, layout.hero_rect.y, 68.0, layout.hero_rect.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;

    let tx = layout.hero_rect.x + 114.0;
    let tw = (layout.unit_btn.x - 12.0 - tx).max(100.0);
    let city_line = if w.offline { format!("{} (caché)", w.city) } else { w.city.clone() };
    draw_text(dc, scratch, brush, prim_col, translucent, &city_line, &formats.label, RectF::new(tx, layout.hero_rect.y + 6.0, tw, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    let detail = format!("{}  ·  Sens. {}  ·  {}% hum  ·  {} km/h", w.condition, model.weather_unit.format_short(w.feels_like_c), w.humidity, w.wind_kmh);
    draw_text(dc, scratch, brush, sec_col, translucent, &detail, &formats.tiny, RectF::new(tx, layout.hero_rect.y + 24.0, tw, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;

    unsafe {
        dc.FillRectangle(&to_d2d_rect(RectF::new(layout.hero_rect.x, layout.sep1_y, layout.hero_rect.w, 1.0)), set_color(brush, hairline));
        dc.FillRectangle(&to_d2d_rect(RectF::new(layout.hero_rect.x, layout.sep2_y, layout.hero_rect.w, 1.0)), set_color(brush, hairline));
    }

    for (i, rect) in layout.hourly.iter().enumerate() {
        let Some(h) = w.hourly.get(i) else { break; };
        draw_text(dc, scratch, brush, sec_col, translucent, &h.hour, &formats.tiny, RectF::new(rect.x, rect.y, rect.w, 12.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        paint_weather_icon(dc, brush, rect.center_x(), rect.center_y() + 1.0, 6.2, wmo_to_icon(h.code, h.is_day), alpha);
        draw_text(dc, scratch, brush, prim_col, translucent, &model.weather_unit.format_short(h.temp_c), &formats.tiny, RectF::new(rect.x, rect.bottom() - 13.0, rect.w, 12.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }

    for (i, rect) in layout.daily.iter().enumerate() {
        let Some(d) = w.daily.get(i) else { break; };
        draw_text(dc, scratch, brush, prim_col, translucent, &d.day, &formats.tiny, RectF::new(rect.x, rect.y + 1.0, rect.w, 14.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let hi_lo = format!("{}/{}", model.weather_unit.format_short(d.max_c), model.weather_unit.format_short(d.min_c));
        draw_text(
            dc,
            scratch,
            brush,
            if d.rain_prob >= 40 { ColorRgba::from_hex(0x7DD3FC, alpha) } else { sec_col },
            translucent,
            &format!("{hi_lo}  {}%", d.rain_prob),
            &formats.tiny,
            RectF::new(rect.x, rect.y + 16.0, rect.w, 14.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

fn paint_weather_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    icon: WeatherIcon,
    alpha: f32,
) {
    let sun_col = ColorRgba::from_hex(0xFBBF24, alpha);
    let moon_col = ColorRgba::from_hex(0xC7D2FE, alpha);
    let cloud_col = ColorRgba::from_hex(0xE2E8F0, 0.92 * alpha);
    let rain_col = ColorRgba::from_hex(0x38BDF8, 0.95 * alpha);

    match icon {
        WeatherIcon::Sun => {
            let b = set_color(brush, sun_col);
            unsafe {
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r * 0.46, radiusY: r * 0.46 }, b);
                for k in 0..8 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                    dc.DrawLine(
                        Vector2 { X: cx + ang.cos() * r * 0.65, Y: cy + ang.sin() * r * 0.65 },
                        Vector2 { X: cx + ang.cos() * r * 0.94, Y: cy + ang.sin() * r * 0.94 },
                        b,
                        (r * 0.14).max(1.1),
                        None,
                    );
                }
            }
        }
        WeatherIcon::Moon => {
            unsafe {
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r * 0.62, radiusY: r * 0.62 }, set_color(brush, moon_col));
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + r * 0.28, Y: cy - r * 0.18 }, radiusX: r * 0.48, radiusY: r * 0.48 }, set_color(brush, ColorRgba::new(0.05, 0.06, 0.10, 0.88 * alpha)));
            }
        }
        WeatherIcon::Partly => {
            unsafe { dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx - r * 0.28, Y: cy - r * 0.22 }, radiusX: r * 0.36, radiusY: r * 0.36 }, set_color(brush, sun_col)); }
            paint_cloud_puff(dc, brush, cx + r * 0.10, cy + r * 0.16, r * 0.72, cloud_col);
        }
        WeatherIcon::Cloud => paint_cloud_puff(dc, brush, cx, cy + r * 0.08, r * 0.85, cloud_col),
        WeatherIcon::Rain => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.08, r * 0.78, cloud_col);
            let rb = set_color(brush, rain_col);
            for dx in [-0.32f32, 0.0, 0.32] {
                let x = cx + dx * r;
                unsafe { dc.DrawLine(Vector2 { X: x, Y: cy + r * 0.38 }, Vector2 { X: x - r * 0.12, Y: cy + r * 0.76 }, rb, (r * 0.13).max(1.1), None); }
            }
        }
        WeatherIcon::Storm => {
            paint_cloud_puff(dc, brush, cx, cy - r * 0.10, r * 0.78, cloud_col);
            let bolt = set_color(brush, sun_col);
            unsafe {
                dc.DrawLine(Vector2 { X: cx + r * 0.08, Y: cy + r * 0.26 }, Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 }, bolt, (r * 0.16).max(1.3), None);
                dc.DrawLine(Vector2 { X: cx - r * 0.14, Y: cy + r * 0.56 }, Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 }, bolt, (r * 0.16).max(1.3), None);
                dc.DrawLine(Vector2 { X: cx + r * 0.10, Y: cy + r * 0.56 }, Vector2 { X: cx - r * 0.10, Y: cy + r * 0.88 }, bolt, (r * 0.16).max(1.3), None);
            }
        }
    }
}

fn paint_cloud_puff(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, r: f32, col: ColorRgba) {
    let b = set_color(brush, col);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(RectF::new(cx - r * 0.72, cy - r * 0.12, r * 1.44, r * 0.56), r * 0.28), b);
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx - r * 0.22, Y: cy - r * 0.14 }, radiusX: r * 0.40, radiusY: r * 0.36 }, b);
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + r * 0.26, Y: cy - r * 0.04 }, radiusX: r * 0.30, radiusY: r * 0.28 }, b);
    }
}

fn paint_upload_arrow(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, col: ColorRgba) {
    let b = set_color(brush, col);
    unsafe {
        dc.DrawLine(Vector2 { X: cx, Y: cy + 9.0 }, Vector2 { X: cx, Y: cy - 8.0 }, b, 2.1, None);
        dc.DrawLine(Vector2 { X: cx - 7.0, Y: cy - 1.5 }, Vector2 { X: cx, Y: cy - 8.5 }, b, 2.1, None);
        dc.DrawLine(Vector2 { X: cx + 7.0, Y: cy - 1.5 }, Vector2 { X: cx, Y: cy - 8.5 }, b, 2.1, None);
        dc.DrawLine(Vector2 { X: cx - 10.0, Y: cy + 12.0 }, Vector2 { X: cx + 10.0, Y: cy + 12.0 }, b, 1.8, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_drag_overlay(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    pos_dip: Option<(f32, f32)>,
) -> Result<()> {
    unsafe { dc.FillRoundedRectangle(&rounded_rect(pill, radius), set_color(brush, ColorRgba::new(0.02, 0.03, 0.06, 0.66))); }
    let (sx, sy) = pos_dip.unwrap_or((pill.center_x(), pill.center_y()));
    paint_soft_spot(dc, pill, radius, sx.clamp(pill.x, pill.right()), sy.clamp(pill.y, pill.bottom()), (pill.w * 0.42).max(60.0), (pill.h * 0.72).max(50.0), accent, 0.52)?;
    unsafe { dc.DrawRoundedRectangle(&rounded_rect(pill, radius), set_color(brush, accent.with_alpha(0.75)), 1.4, None); }
    paint_upload_arrow(dc, brush, pill.center_x(), pill.center_y() - (if pill.h > 80.0 { 12.0 } else { 2.0 }), ColorRgba::new(1.0, 1.0, 1.0, 0.94));
    if pill.h > 80.0 {
        draw_text(dc, scratch, brush, ColorRgba::new(0.98, 0.98, 1.0, 0.96), true, "Suelta para añadir al Estante", &formats.clock, RectF::new(pill.x + 20.0, pill.center_y() + 10.0, pill.w - 40.0, 24.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(())
}

fn paint_drop_burst(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    progress: f32,
    origin_dip: Option<(f32, f32)>,
) -> Result<()> {
    let t = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let fade = (1.0 - t).max(0.0);
    let (ox, oy) = origin_dip.unwrap_or((pill.center_x(), pill.center_y()));
    let ring_r = (14.0 + pill.w.max(pill.h) * 0.62 * ease).max(16.0);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(accent.with_alpha(0.24 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.72, color: to_d2d_color(accent.with_alpha(0.05 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.86, color: to_d2d_color(accent.with_alpha(0.68 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.94, color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.45 * fade)) },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(accent.with_alpha(0.0)) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: ox, Y: oy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: ring_r,
        radiusY: ring_r,
    };
    let b_props = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
    let brush: ID2D1RadialGradientBrush = unsafe { dc.CreateRadialGradientBrush(&props, Some(&b_props), &collection)? };
    unsafe { dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush); }
    Ok(())
}
