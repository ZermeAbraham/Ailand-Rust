//! Boxless Smooth/OLED Direct2D painter matching original Python `MinimalHubWidget`
//! and Nusa single-line compact lyrics. ZERO `dc.PushLayer` calls anywhere.

mod app_launch;
mod clipboard;
mod compact;
mod discord;
mod drag_overlay;
mod gamebar;
mod glow_bar;
mod home;
mod live_badge;
mod lyric_sweep;
mod onboarding;
mod osd;
mod peek;
mod peek_geom;
mod privacy;
mod quick_ask;
mod shelf;
mod shell;
mod timer_tab;
mod toast;
mod vault;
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

pub(crate) use lyric_sweep::LyricLayoutCache;
pub use gamebar::{hit_test_gamebar_in_pill, GameBarHit};
pub use onboarding::{hit_test_onboarding_in_pill, OnboardingHit};
pub use quick_ask::{hit_test_quick_ask_in_pill, QuickAskHitAction};
pub use toast::{toast_action_btn_rect, toast_secondary_action_btn_rect};

pub fn paint_frame(d2d: &mut D2dContext, model: &IslandModel) -> Result<()> {
    d2d.sync_artwork(model.media.artwork.as_ref());
    d2d.sync_aura_wash(model.media.aura_wash.as_ref());
    if !model.media.has_media
        || model.is_media_visually_suspended()
        || (model.state == IslandState::Expanded
            && !(model.active_tab == HubTab::Home && model.lyrics_expanded))
    {
        d2d.lyric_layout_cache = None;
    }
    let launch_icon_ref = model.app_launch.as_ref().and_then(|l| l.icon.as_ref());
    d2d.sync_launch_icon(launch_icon_ref);
    if model.state == IslandState::GameBar {
        d2d.sync_game_covers(&model.gamebar.games);
    }

    let launch_icon_bmp = d2d.launch_icon_cache.as_ref().map(|(_, b)| b);
    let effective_theme_id = model.effective_theme_id();
    let theme = theme_spec(effective_theme_id);
    let translucent = model.effective_uses_backdrop_blur();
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
        d2d.dc.BeginDraw();
        d2d.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        d2d.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    }

    let shell_alpha = if model.state == IslandState::Peek
        || matches!(
            model.ferro.phase,
            ailand_core::FerroPhase::Dropping | ailand_core::FerroPhase::Retracting
        )
    {
        model.ferro.pill_op.value.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if model.state == IslandState::Peek || model.ferro.has_visual_effect() {
        peek::paint_oled_filament_and_ferrofluid(
            &d2d.dc,
            &d2d.shared.d2d_factory,
            &d2d.solid_brush,
            &mut d2d.brushes,
            &d2d.shared.vectors.round_stroke,
            pill,
            model,
        );
    }
    if shell_alpha > 0.015 {
        shell::paint_shell_chrome(
            &d2d.dc,
            &d2d.solid_brush,
            &mut d2d.brushes,
            pill,
            r,
            model,
            theme,
            translucent,
            aura_override,
            hover,
            d2d.wash_cache.as_ref(),
            shell_alpha,
        )?;
    }

    match model.state {
        IslandState::Peek => {
            let alpha = shell_alpha * ((pill.h - 20.0) / 14.0).clamp(0.0, 1.0);
            if alpha > 0.03 && pill.w >= 92.0 && pill.h >= 20.0 {
                let has_live = model.express_timer.is_some() || model.live_activity.is_some();
                if !has_live && model.media.has_media && pill.w >= 170.0 {
                    compact::paint_compact_media_nusa(
                        &d2d.dc,
                        &d2d.shared.dwrite,
                        &d2d.solid_brush,
                        &mut d2d.brushes,
                        &mut d2d.lyric_layout_cache,
                        &mut d2d.utf16_scratch,
                        &d2d.formats,
                        pill,
                        model,
                        theme,
                        accent_col,
                        translucent,
                        alpha,
                        d2d.artwork_cache.as_ref(),
                    )?;
                } else {
                    compact::paint_compact_idle(
                        &d2d.dc,
                        &d2d.solid_brush,
                        &d2d.shared.vectors.moon_crescent,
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
        IslandState::Compact => {
            let alpha = ((72.0 - pill.h) / 24.0).clamp(0.0, 1.0) * shell_alpha;
            if alpha > 0.04 && pill.w >= 110.0 && pill.h >= 24.0 {
                let has_live = model.express_timer.is_some() || model.live_activity.is_some();
                if !has_live && model.media.has_media && pill.w >= 180.0 {
                    compact::paint_compact_media_nusa(
                        &d2d.dc,
                        &d2d.shared.dwrite,
                        &d2d.solid_brush,
                        &mut d2d.brushes,
                        &mut d2d.lyric_layout_cache,
                        &mut d2d.utf16_scratch,
                        &d2d.formats,
                        pill,
                        model,
                        theme,
                        accent_col,
                        translucent,
                        alpha,
                        d2d.artwork_cache.as_ref(),
                    )?;
                } else {
                    compact::paint_compact_idle(
                        &d2d.dc,
                        &d2d.solid_brush,
                        &d2d.shared.vectors.moon_crescent,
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
                    &d2d.dc,
                    &d2d.shared.dwrite,
                    &d2d.solid_brush,
                    &mut d2d.brushes,
                    &mut d2d.lyric_layout_cache,
                    &d2d.shared.vectors,
                    &mut d2d.utf16_scratch,
                    &mut d2d.text_scratch,
                    &mut d2d.tab_widths,
                    &d2d.formats,
                    pill,
                    r,
                    model,
                    accent_col,
                    translucent,
                    alpha,
                    d2d.artwork_cache.as_ref(),
                    &d2d.clip_thumb_cache,
                )?;
            }
        }
        IslandState::Onboarding => {
            let w_alpha = ((pill.w - 320.0) / (EXPANDED_W - 320.0)).clamp(0.0, 1.0);
            let h_alpha = ((pill.h - 110.0) / (216.0 - 110.0)).clamp(0.0, 1.0);
            let alpha = w_alpha.min(h_alpha);
            if alpha > 0.05 {
                onboarding::paint_onboarding(
                    &d2d.dc,
                    &d2d.solid_brush,
                    &mut d2d.utf16_scratch,
                    &mut d2d.text_scratch,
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
                    d2d,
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
                    &d2d.dc,
                    &d2d.solid_brush,
                    &mut d2d.brushes,
                    &mut d2d.utf16_scratch,
                    &mut d2d.text_scratch,
                    &d2d.formats,
                    pill,
                    r,
                    &model.gamebar,
                    &model.discord,
                    &model.settings.discord_target_guild_name,
                    &model.settings.discord_target_channel_name,
                    theme,
                    translucent,
                    alpha,
                    &d2d.game_cover_cache,
                )?;
            }
        }
        IslandState::Toast => {
            let alpha = ((pill.w - 220.0) / (TOAST_W - 220.0)).clamp(0.0, 1.0);
            if alpha > 0.05 {
                toast::paint_toast(
                    &d2d.dc,
                    &d2d.solid_brush,
                    &mut d2d.brushes,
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
                &d2d.dc,
                &d2d.solid_brush,
                &mut d2d.brushes,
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
            &d2d.dc,
            &d2d.solid_brush,
            &mut d2d.brushes,
            &mut d2d.utf16_scratch,
            &d2d.formats,
            pill,
            r,
            accent_col,
            model.drag_pos_dip,
        )?;
    } else if model.drop_burst_progress > 0.0 {
        drag_overlay::paint_drop_burst(
            &d2d.dc,
            pill,
            r,
            accent_col,
            model.drop_burst_progress,
            model.drop_burst_origin_dip,
        )?;
    }

    unsafe { d2d.dc.EndDraw(None, None) }
}

/// Boxless Expanded Hub (524 x 198, zero grey boxes!).
#[allow(clippy::too_many_arguments)]
fn paint_expanded(
    dc: &ID2D1DeviceContext,
    dwrite: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    lyric_cache: &mut Option<LyricLayoutCache>,
    vectors: &VectorAssets,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    tab_widths: &mut [Option<f32>; 7],
    formats: &TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    artwork: Option<&CachedBitmap>,
    clip_thumbs: &[CachedBitmap],
) -> Result<()> {
    let prim_col = ColorRgba::new(0.98, 0.98, 1.0, alpha);
    let sec_col = ColorRgba::new(0.84, 0.86, 0.92, 0.62 * alpha);
    let hairline = ColorRgba::new(1.0, 1.0, 1.0, 0.085 * alpha);

    shell::paint_expanded_header(
        dc,
        dwrite,
        brush,
        scratch,
        tab_widths,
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
            dwrite,
            brush,
            brushes,
            lyric_cache,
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
            clip_thumbs,
        ),
        HubTab::Shelf => shelf::paint_tab_shelf_boxless(
            dc,
            brush,
            scratch,
            text_buf,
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
            text_buf,
            formats,
            pill,
            model,
            translucent,
            alpha,
            prim_col,
            sec_col,
        ),
        HubTab::Timer => timer_tab::paint_tab_timer_boxless(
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
        HubTab::Vault => vault::paint_tab_vault_boxless(
            dc,
            brush,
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
    }
}
