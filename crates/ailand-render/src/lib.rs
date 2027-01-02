//! High-level GPU render engine hiding COM, D3D11, Direct2D, DirectWrite, and Composition.

mod backdrop;
mod compositor;
mod d2d;
mod draw;
mod screenshot;
mod settings;
mod views;

use ailand_core::{
    theme_spec, IslandModel, MediaArtwork, RectF, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_RADIUS,
    SETTINGS_WIN_W,
};
use windows::core::Result;
use windows::Win32::Foundation::HWND;

pub use crate::backdrop::is_windows_11_or_later;
use crate::compositor::CompositionHost;
pub use crate::d2d::{is_device_lost_error, RenderBackend, SharedGraphics};
use crate::d2d::D2dContext;
pub use crate::screenshot::{
    bake_text_and_steps_into_pbgra, hit_test_screenshot_preselect, hit_test_screenshot_toolbar,
    MagnifierPatch, ScreenshotViewState, ShotAction,
};
pub use crate::settings::{
    hit_test_settings, settings_close_rect, settings_min_rect, SettingsAction, SettingsTextField,
    SettingsViewState, UpdateSettingsView, VaultSettingsView, DISPLAYS_VISIBLE_PROFILES,
    HOTKEY_VISIBLE_ROWS, INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};
pub use crate::views::{
    hit_test_gamebar_in_pill, hit_test_onboarding_in_pill, hit_test_quick_ask_in_pill,
    toast_action_btn_rect, toast_secondary_action_btn_rect, GameBarHit, OnboardingHit,
    QuickAskHitAction,
};

/// Owns the Direct3D/Direct2D swapchain and Windows.UI.Composition visual tree for one HWND.
pub struct RenderEngine {
    d2d: D2dContext,
    host: CompositionHost,
    hwnd: HWND,
    backend: RenderBackend,
    width_px: u32,
    height_px: u32,
    dpi: f32,
    dpi_scale: f32,
    with_backdrop: bool,
}

impl RenderEngine {
    pub fn new(
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        initial_theme: ThemeId,
        backend: RenderBackend,
    ) -> Result<Self> {
        let spec = theme_spec(initial_theme);
        let d2d = D2dContext::new(width_px, height_px, dpi, backend)?;
        let shared = d2d.shared_graphics();
        let mut host = CompositionHost::new_shared(
            &shared.compositor,
            hwnd,
            &d2d.swap_chain,
            Some((spec.blur_sigma, spec.blur_saturation)),
        )?;
        host.resize_surface(width_px as f32, height_px as f32)?;
        host.set_backdrop_theme(
            initial_theme.uses_backdrop_blur(),
            false,
            spec.blur_sigma,
            spec.blur_saturation,
        )?;
        Ok(Self {
            d2d,
            host,
            hwnd,
            backend,
            width_px: width_px.max(1),
            height_px: height_px.max(1),
            dpi,
            dpi_scale: (dpi / 96.0).max(0.5),
            with_backdrop: true,
        })
    }

    /// Creates a secondary window engine sharing the primary D3D11/D2D/DWrite/Compositor
    /// device (saves ~18–22 MB per open Settings / Screenshot / Pin window!).
    pub fn new_shared(
        shared: &SharedGraphics,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        initial_theme: ThemeId,
        with_backdrop: bool,
    ) -> Result<Self> {
        let spec = theme_spec(initial_theme);
        let d2d = D2dContext::new_shared(shared, width_px, height_px, dpi)?;
        let backdrop_params = with_backdrop.then_some((spec.blur_sigma, spec.blur_saturation));
        let mut host =
            CompositionHost::new_shared(&shared.compositor, hwnd, &d2d.swap_chain, backdrop_params)?;
        host.resize_surface(width_px as f32, height_px as f32)?;
        if with_backdrop {
            host.set_backdrop_theme(
                initial_theme.uses_backdrop_blur(),
                false,
                spec.blur_sigma,
                spec.blur_saturation,
            )?;
        }
        Ok(Self {
            d2d,
            host,
            hwnd,
            backend: RenderBackend::Warp,
            width_px: width_px.max(1),
            height_px: height_px.max(1),
            dpi,
            dpi_scale: (dpi / 96.0).max(0.5),
            with_backdrop,
        })
    }

    pub fn shared_graphics(&self) -> SharedGraphics {
        self.d2d.shared_graphics()
    }

    /// Rebuilds the primary D3D11/D2D/SwapChain/Composition target after a device-lost error.
    pub fn recreate(&mut self, theme: ThemeId) -> Result<()> {
        let spec = theme_spec(theme);
        let new_d2d = D2dContext::new(self.width_px, self.height_px, self.dpi, self.backend)?;
        let shared = new_d2d.shared_graphics();
        // Release the previous DesktopWindowTarget before creating a new one on the same HWND.
        self.host.close_visuals();
        let backdrop_params = self.with_backdrop.then_some((spec.blur_sigma, spec.blur_saturation));
        let mut new_host =
            CompositionHost::new_shared(&shared.compositor, self.hwnd, &new_d2d.swap_chain, backdrop_params)?;
        new_host.resize_surface(self.width_px as f32, self.height_px as f32)?;
        if self.with_backdrop {
            new_host.set_backdrop_theme(
                theme.uses_backdrop_blur(),
                false,
                spec.blur_sigma,
                spec.blur_saturation,
            )?;
        }
        self.d2d = new_d2d;
        self.host = new_host;
        self.dpi_scale = (self.dpi / 96.0).max(0.5);
        Ok(())
    }

    /// Rebuilds a secondary window's swapchain and composition visual against a recovered `SharedGraphics`.
    pub fn recreate_shared(&mut self, shared: &SharedGraphics, theme: ThemeId) -> Result<()> {
        let spec = theme_spec(theme);
        let new_d2d = D2dContext::new_shared(shared, self.width_px, self.height_px, self.dpi)?;
        self.host.close_visuals();
        let backdrop_params = self.with_backdrop.then_some((spec.blur_sigma, spec.blur_saturation));
        let mut new_host =
            CompositionHost::new_shared(&shared.compositor, self.hwnd, &new_d2d.swap_chain, backdrop_params)?;
        new_host.resize_surface(self.width_px as f32, self.height_px as f32)?;
        if self.with_backdrop {
            new_host.set_backdrop_theme(
                theme.uses_backdrop_blur(),
                false,
                spec.blur_sigma,
                spec.blur_saturation,
            )?;
        }
        self.d2d = new_d2d;
        self.host = new_host;
        self.dpi_scale = (self.dpi / 96.0).max(0.5);
        Ok(())
    }

    pub fn backend_name(&self) -> &'static str {
        self.d2d.backend_name()
    }

    pub fn backdrop_mode(&self) -> &'static str {
        self.host.backdrop_mode()
    }

    pub fn clip_animation_mode(&self) -> &'static str {
        self.host.clip_animation_mode()
    }

    pub fn composition_spring_launches(&self) -> u64 {
        self.host.composition_spring_launches()
    }

    pub fn trim_idle(&mut self) {
        self.d2d.trim();
        self.host.trim_eco_backdrop_cache();
    }

    pub fn clear_game_covers(&mut self) {
        self.d2d.clear_game_covers();
    }

    pub fn sync_clip_thumbs(&mut self, thumbs: &[(i64, MediaArtwork)]) {
        self.d2d.sync_clip_thumbs(thumbs);
    }

    pub fn clear_clip_thumbs(&mut self) {
        self.d2d.clear_clip_thumbs();
    }

    pub fn measure_compact_lyric_width(&mut self, line: &str) -> f32 {
        self.d2d.measure_compact_lyric_width(line)
    }

    pub fn measure_quick_ask_max_scroll(&mut self, text: &str, max_w: f32, viewport_h: f32) -> f32 {
        self.d2d.measure_quick_ask_max_scroll(text, max_w, viewport_h)
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        let (w, h) = (width_px.max(1), height_px.max(1));
        self.d2d.resize(w, h, dpi)?;
        self.width_px = w;
        self.height_px = h;
        self.dpi = dpi;
        self.dpi_scale = (dpi / 96.0).max(0.5);
        self.host.resize_surface(w as f32, h as f32)?;
        Ok(())
    }

    pub fn render(&mut self, model: &IslandModel, vsync: bool) -> Result<()> {
        let effective_theme_id = model.effective_theme_id();
        let spec = theme_spec(effective_theme_id);
        let pill = model.current_pill();
        let hide_blur_for_filament = (model.state == ailand_core::IslandState::Peek
            || matches!(
                model.ferro.phase,
                ailand_core::FerroPhase::Dropping | ailand_core::FerroPhase::Retracting
            ))
            && model.ferro.pill_op.value < 0.45;
        let eco_mode = model.is_eco_mode();
        let show_backdrop = effective_theme_id.uses_backdrop_blur() && !hide_blur_for_filament;
        self.host.set_backdrop_theme(
            show_backdrop,
            eco_mode,
            spec.blur_sigma,
            spec.blur_saturation,
        )?;
        if show_backdrop && model.should_use_composition_spring_morph() {
            self.host
                .animate_clip_spring(model.clip_spring_spec(), self.dpi_scale)?;
        } else {
            self.host.update_clip(pill.rect, pill.radius, self.dpi_scale)?;
        }
        views::paint_frame(&mut self.d2d, model)?;
        self.d2d.present(vsync)
    }

    pub fn render_settings(&mut self, st: &SettingsViewState<'_>, vsync: bool) -> Result<()> {
        let spec = theme_spec(st.settings.theme);
        self.host.set_backdrop_theme(
            st.settings.theme.uses_backdrop_blur(),
            st.eco_mode_active,
            spec.blur_sigma,
            spec.blur_saturation,
        )?;
        self.host.update_clip(
            RectF::new(0.0, 0.0, SETTINGS_WIN_W, SETTINGS_WIN_H),
            SETTINGS_WIN_RADIUS,
            self.dpi_scale,
        )?;
        settings::paint_settings_frame(&mut self.d2d, st)?;
        self.d2d.present(vsync)
    }

    pub fn render_screenshot(
        &mut self,
        bg: Option<&MediaArtwork>,
        st: &ScreenshotViewState<'_>,
        vsync: bool,
    ) -> Result<()> {
        self.d2d.sync_artwork(bg);
        self.host.set_backdrop_theme(false, false, 0.0, 1.0)?;
        self.host.update_clip(
            RectF::new(0.0, 0.0, st.width_dip, st.height_dip),
            0.0,
            self.dpi_scale,
        )?;
        screenshot::paint_screenshot_frame(&mut self.d2d, bg, st)?;
        self.d2d.present(vsync)
    }

    pub fn render_pin_image(
        &mut self,
        img: Option<&MediaArtwork>,
        w_dip: f32,
        h_dip: f32,
    ) -> Result<()> {
        self.d2d.sync_artwork(img);
        self.host.set_backdrop_theme(false, false, 0.0, 1.0)?;
        self.host.update_clip(RectF::new(0.0, 0.0, w_dip, h_dip), 0.0, self.dpi_scale)?;
        screenshot::paint_pin_frame(&mut self.d2d, w_dip, h_dip)?;
        self.d2d.present(false)
    }
}
