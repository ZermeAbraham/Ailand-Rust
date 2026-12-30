//! Boxless Smooth/OLED Direct2D painter matching original Python `MinimalHubWidget`
//! and Nusa single-line compact lyrics. ZERO `dc.PushLayer` calls anywhere.

mod app_launch;
mod clipboard;
mod compact;
mod discord;
mod drag_overlay;
mod gamebar;
mod home;
mod onboarding;
mod peek;
mod quick_ask;
mod shelf;
mod shell;
mod toast;
mod weather;
mod weather_icon;

use ailand_core::{
    theme_spec, ColorRgba, HubTab, IslandModel, IslandState, RectF, EXPANDED_H, EXPANDED_W,
    GAMEBAR_H, GAMEBAR_W, QUICK_ASK_H, QUICK_ASK_W, TOAST_W,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
};

use crate::d2d::{BrushCache, CachedBitmap, D2dContext, TextFormats, VectorAssets};
pub(super) use crate::draw::{draw_text, rounded_rect, set_color, to_d2d_color, to_d2d_rect};

pub use gamebar::{hit_test_gamebar_in_pill, GameBarHit};
pub use onboarding::{hit_test_onboarding_in_pill, OnboardingHit};
pub use quick_ask::{hit_test_quick_ask_in_pill, QuickAskHitAction};
pub use toast::toast_action_btn_rect;

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    d2d.sync_artwork(model.media.artwork.as_ref());
    d2d.sync_aura_wash(model.media.aura_wash.as_ref());
    let launch_icon_ref = model.app_launch.as_ref().and_then(|l| l.icon.as_ref());
    d2d.sync_launch_icon(launch_icon_ref);
    if model.state == IslandState::GameBar {
        d2d.sync_game_covers(&model.gamebar.games);
    }

    let dc = &d2d.dc;
    let dwrite = &d2d.shared.dwrite;
    let vectors = &d2d.shared.vectors;
    let brush = &d2d.solid_brush;
    let brushes = &mut d2d.brushes;
    let art_cb = d2d.artwork_cache.as_ref();
    let wash_cb = d2d.wash_cache.as_ref();
    let launch_icon_bmp = d2d.launch_icon_cache.as_ref().map(|(_, b)| b);
    let game_covers = &d2d.game_cover_cache;
    let clip_thumbs = &d2d.clip_thumb_cache;
    let effective_theme_id = model.effective_theme_id();
    let theme = theme_spec(effective_theme_id);
    let translucent = effective_theme_id.uses_backdrop_blur();
    let geom = model.current_pill();
    let pill = geom.rect;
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
            brushes,
            pill,
            r,
            model,
            theme,
            translucent,
            aura_override,
            hover,
            wash_cb,
        )?;
    }

    match model.state {
        IslandState::Peek => {
            let peek_alpha = ((22.0 - pill.h) / 10.0).clamp(0.0, 1.0);
            peek::paint_peek(dc, brush, brushes, pill, r, model, accent_col, hover, peek_alpha);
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
                        art_cb,
                    )?;
                } else {
                    compact::paint_compact_idle(
                        dc,
                        brush,
                        &vectors.moon_crescent,
                        &mut d2d.utf16_scratch,
                        &mut d2d.text_scratch,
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
                    dwrite,
                    brush,
                    brushes,
                    vectors,
                    &mut d2d.utf16_scratch,
                    &mut d2d.text_scratch,
                    &d2d.formats,
                    pill,
                    r,
                    model,
                    accent_col,
                    translucent,
                    alpha,
                    art_cb,
                    clip_thumbs,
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
                    dwrite,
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
                let d_target = if !model.settings.discord_target_guild_name.is_empty()
                    && !model.settings.discord_target_channel_name.is_empty()
                {
                    format!(
                        "{} · {}",
                        model.settings.discord_target_guild_name,
                        model.settings.discord_target_channel_name
                    )
                } else {
                    model.settings.discord_target_channel_name.clone()
                };
                gamebar::paint_gamebar(
                    dc,
                    brush,
                    brushes,
                    &mut d2d.utf16_scratch,
                    &mut d2d.text_scratch,
                    &d2d.formats,
                    pill,
                    r,
                    &model.gamebar,
                    &model.discord,
                    &d_target,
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
                    brushes,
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
                brushes,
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
        drag_overlay::paint_drag_overlay(
            dc,
            brush,
            brushes,
            &mut d2d.utf16_scratch,
            &d2d.formats,
            pill,
            r,
            accent_col,
            model.drag_pos_dip,
        )?;
    } else if model.drop_burst_progress > 0.0 {
        drag_overlay::paint_drop_burst(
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
    dwrite: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    vectors: &VectorAssets,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&CachedBitmap>,
    clip_thumbs: &[(i64, windows::Win32::Graphics::Direct2D::ID2D1Bitmap1)],
) -> Result<()> {
    let prim_col = ColorRgba::new(0.98, 0.98, 1.0, alpha);
    let sec_col = ColorRgba::new(0.84, 0.86, 0.92, 0.62 * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.085 * alpha);

    shell::paint_expanded_header(
        dc,
        dwrite,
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
            brushes,
            vectors,
            scratch,
            text_buf,
            formats,
            pill,
            pill_radius,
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
            clip_thumbs,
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
            &vectors.moon_crescent,
            scratch,
            text_buf,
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
        HubTab::Discord => discord::paint_tab_discord_boxless(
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
        ),
    }
}
