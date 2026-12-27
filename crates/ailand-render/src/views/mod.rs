//! Boxless Smooth/OLED Direct2D painter matching original Python `MinimalHubWidget`
//! and Nusa single-line compact lyrics. ZERO `dc.PushLayer` calls anywhere.

mod app_launch;
mod clipboard;
mod compact;
mod gamebar;
mod home;
mod onboarding;
mod peek;
mod quick_ask;
mod shelf;
mod shell;
mod toast;
mod weather;

use ailand_core::{
    theme_spec, ColorRgba, HubTab, IslandModel, IslandState, RectF, ThemeId, EXPANDED_H,
    EXPANDED_W, GAMEBAR_H, GAMEBAR_W, QUICK_ASK_H, QUICK_ASK_W, TOAST_W,
};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT,
};
use windows_numerics::{Matrix3x2, Vector2};

pub use gamebar::{hit_test_gamebar_in_pill, GameBarHit};
pub use onboarding::{hit_test_onboarding_in_pill, OnboardingHit};
pub use quick_ask::{hit_test_quick_ask_in_pill, QuickAskHitAction};
pub use toast::toast_action_btn_rect;

#[inline]
pub(super) fn to_d2d_color(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[inline]
pub(super) fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

#[inline]
pub(super) fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: to_d2d_rect(r), radiusX: radius, radiusY: radius }
}

#[inline]
pub(super) fn set_color(brush: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { brush.SetColor(&to_d2d_color(c)); }
    brush
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_text(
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

pub(super) fn paint_rounded_bitmap(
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

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_soft_spot(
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

use crate::d2d::D2dContext;

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    d2d.sync_artwork(model.media.artwork.as_ref());
    d2d.sync_aura_wash(model.media.aura_wash.as_ref());
    let launch_icon_ref = model.app_launch.as_ref().and_then(|l| l.icon.as_ref());
    d2d.sync_launch_icon(launch_icon_ref);
    if model.state == IslandState::GameBar {
        d2d.sync_game_covers(&model.gamebar.games);
    }

    let dc = &d2d.dc;
    let brush = &d2d.solid_brush;
    let art_bmp = d2d.artwork_cache.as_ref().map(|(_, b)| b);
    let wash_bmp = d2d.wash_cache.as_ref().map(|(_, b)| b);
    let launch_icon_bmp = d2d.launch_icon_cache.as_ref().map(|(_, b)| b);
    let game_covers = &d2d.game_cover_cache;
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
    let aura_override = if model.theme.supports_album_aura() && model.media.has_media {
        model.media.aura_color
    } else {
        None
    };

    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    }

    let is_peek_visual = model.state == IslandState::Peek && pill.h <= 18.0;
    if !is_peek_visual {
        shell::paint_shell_chrome(
            dc,
            brush,
            pill,
            r,
            model,
            theme,
            translucent,
            aura_override,
            hover,
            wash_bmp,
        )?;
    }

    match model.state {
        IslandState::Peek => {
            let peek_alpha = ((22.0 - pill.h) / 10.0).clamp(0.0, 1.0);
            peek::paint_peek(dc, brush, pill, r, model, accent_col, hover, peek_alpha);
        }
        IslandState::Compact => {
            let alpha = ((72.0 - pill.h) / 24.0).clamp(0.0, 1.0);
            if alpha > 0.04 && pill.w >= 110.0 && pill.h >= 24.0 {
                if model.media.has_media && pill.w >= 180.0 {
                    compact::paint_compact_media_nusa(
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
                    compact::paint_compact_idle(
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
                    accent_col,
                    translucent,
                    alpha,
                    art_bmp,
                )?;
            }
        }
        IslandState::Onboarding => {
            let w_alpha = ((pill.w - 320.0) / (EXPANDED_W - 320.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 110.0) / (216.0 - 110.0)).clamp(0.0, 1.0);
            let alpha = w_alpha.min(h_alpha);
            if alpha > 0.05 {
                onboarding::paint_onboarding(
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
        IslandState::QuickAsk => {
            let w_alpha = ((pill.w - 340.0) / (QUICK_ASK_W - 340.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 140.0) / (QUICK_ASK_H - 140.0)).clamp(0.0, 1.0);
            let alpha = w_alpha.min(h_alpha);
            if alpha > 0.05 {
                quick_ask::paint_quick_ask(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    &model.quick_ask,
                    theme,
                    translucent,
                    alpha,
                )?;
            }
        }
        IslandState::GameBar => {
            let w_alpha = ((pill.w - 420.0) / (GAMEBAR_W - 420.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 140.0) / (GAMEBAR_H - 140.0)).clamp(0.0, 1.0);
            let alpha = w_alpha.min(h_alpha);
            if alpha > 0.05 {
                gamebar::paint_gamebar(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    &model.gamebar,
                    theme,
                    translucent,
                    alpha,
                    game_covers,
                )?;
            }
        }
        IslandState::Toast => {
            let alpha = ((pill.w - 220.0) / (TOAST_W - 220.0)).clamp(0.0, 1.0);
            if alpha > 0.05 {
                toast::paint_toast(
                    dc,
                    brush,
                    &mut d2d.utf16_scratch,
                    &d2d.formats,
                    pill,
                    r,
                    model,
                    theme,
                    accent_col,
                    translucent,
                    alpha,
                )?;
            }
        }
        IslandState::AppLaunch => {
            app_launch::paint_app_launch(
                dc,
                brush,
                &mut d2d.utf16_scratch,
                &d2d.formats,
                pill,
                r,
                model,
                theme,
                translucent,
                launch_icon_bmp,
            )?;
        }
    }

    if model.drag_active {
        shelf::paint_drag_overlay(
            dc,
            brush,
            &mut d2d.utf16_scratch,
            &d2d.formats,
            pill,
            r,
            accent_col,
            model.drag_pos_dip,
        )?;
    } else if model.drop_burst_progress > 0.0 {
        shelf::paint_drop_burst(
            dc,
            pill,
            r,
            accent_col,
            model.drop_burst_progress,
            model.drop_burst_origin_dip,
        )?;
    }

    unsafe { dc.EndDraw(None, None) }
}

/// Boxless Expanded Hub (524 x 198, zero grey boxes!).
#[allow(clippy::too_many_arguments)]
fn paint_expanded(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let prim_col = ColorRgba::new(0.98, 0.98, 1.0, alpha);
    let sec_col = ColorRgba::new(0.84, 0.86, 0.92, 0.62 * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.085 * alpha);

    shell::paint_expanded_header(
        dc,
        brush,
        scratch,
        formats,
        pill,
        model,
        translucent,
        alpha,
        prim_col,
        sec_col,
    )?;

    match model.active_tab {
        HubTab::Home => home::paint_tab_home_boxless(
            dc,
            brush,
            scratch,
            formats,
            pill,
            model,
            accent_col,
            translucent,
            alpha,
            hairline,
            prim_col,
            sec_col,
            artwork,
        ),
        HubTab::Clipboard => clipboard::paint_tab_clipboard_boxless(
            dc,
            brush,
            scratch,
            formats,
            pill,
            model,
            accent_col,
            translucent,
            alpha,
            hairline,
            prim_col,
            sec_col,
        ),
        HubTab::Shelf => shelf::paint_tab_shelf_boxless(
            dc,
            brush,
            scratch,
            formats,
            pill,
            model,
            accent_col,
            translucent,
            alpha,
            prim_col,
            sec_col,
        ),
        HubTab::Weather => weather::paint_tab_weather_boxless(
            dc,
            brush,
            scratch,
            formats,
            pill,
            model,
            accent_col,
            translucent,
            alpha,
            hairline,
            prim_col,
            sec_col,
        ),
    }
}
