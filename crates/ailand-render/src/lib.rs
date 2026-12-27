//! High-level GPU render engine hiding COM, D3D11, Direct2D, DirectWrite, and Composition.

mod backdrop;
mod compositor;
mod d2d;
mod screenshot;
mod settings;
mod views;

use ailand_core::{
    theme_spec, IslandModel, MediaArtwork, RectF, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_RADIUS,
    SETTINGS_WIN_W,
};
use windows::core::Result;
use windows::Win32::Foundation::HWND;

use crate::compositor::CompositionHost;
pub use crate::d2d::RenderBackend;
use crate::d2d::D2dContext;
pub use crate::screenshot::{
    hit_test_screenshot_preselect, hit_test_screenshot_toolbar, MagnifierPatch,
    ScreenshotViewState, ShotAction,
};
pub use crate::settings::{
    hit_test_settings, settings_close_rect, settings_min_rect, SettingsAction, SettingsTextField,
    SettingsViewState, HOTKEY_VISIBLE_ROWS, INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};
pub use crate::views::{
    hit_test_gamebar_in_pill, hit_test_onboarding_in_pill, hit_test_quick_ask_in_pill,
    toast_action_btn_rect, GameBarHit, OnboardingHit, QuickAskHitAction,
};

/// Owns the Direct3D/Direct2D swapchain and Windows.UI.Composition visual tree for one HWND.
pub struct RenderEngine {
    d2d: D2dContext,
    host: CompositionHost,
    dpi_scale: f32,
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
        let mut host =
            CompositionHost::new(hwnd, &d2d.swap_chain, spec.blur_sigma, spec.blur_saturation)?;
        host.resize_surface(width_px as f32, height_px as f32)?;
        host.set_backdrop_theme(
            initial_theme.uses_backdrop_blur(),
            spec.blur_sigma,
            spec.blur_saturation,
        )?;
        Ok(Self {
            d2d,
            host,
            dpi_scale: (dpi / 96.0).max(0.5),
        })
    }

    pub fn backend_name(&self) -> &'static str {
        self.d2d.backend_name()
    }

    pub fn backdrop_mode(&self) -> &'static str {
        self.host.backdrop_mode()
    }

    pub fn trim_idle(&self) {
        self.d2d.trim();
    }

    pub fn clear_game_covers(&mut self) {
        self.d2d.clear_game_covers();
    }

    pub fn measure_compact_lyric_width(&mut self, line: &str) -> f32 {
        self.d2d.measure_compact_lyric_width(line)
    }

    pub fn measure_compact_text_width(&mut self, top: &str, sub: &str) -> f32 {
        self.d2d.measure_compact_text_width(top, sub)
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        self.d2d.resize(width_px, height_px, dpi)?;
        self.dpi_scale = (dpi / 96.0).max(0.5);
        self.host.resize_surface(width_px as f32, height_px as f32)?;
        Ok(())
    }

    pub fn render(&mut self, model: &IslandModel, vsync: bool) -> Result<()> {
        let spec = theme_spec(model.theme);
        self.host.set_backdrop_theme(
            model.theme.uses_backdrop_blur(),
            spec.blur_sigma,
            spec.blur_saturation,
        )?;
        let pill = model.current_pill();
        self.host.update_clip(pill.rect, pill.radius, self.dpi_scale)?;
        views::paint_frame(&mut self.d2d, model)?;
        self.d2d.present(vsync)
    }

    pub fn render_settings(&mut self, st: &SettingsViewState<'_>, vsync: bool) -> Result<()> {
        let spec = theme_spec(st.settings.theme);
        self.host.set_backdrop_theme(
            st.settings.theme.uses_backdrop_blur(),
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
        self.host.set_backdrop_theme(false, 0.0, 1.0)?;
        self.host.update_clip(
            RectF::new(0.0, 0.0, st.width_dip, st.height_dip),
            0.0,
            self.dpi_scale,
        )?;
        screenshot::paint_screenshot_frame(&mut self.d2d, st)?;
        self.d2d.present(vsync)
    }

    pub fn render_pin_image(
        &mut self,
        img: Option<&MediaArtwork>,
        w_dip: f32,
        h_dip: f32,
    ) -> Result<()> {
        self.d2d.sync_artwork(img);
        self.host.set_backdrop_theme(false, 0.0, 1.0)?;
        self.host.update_clip(RectF::new(0.0, 0.0, w_dip, h_dip), 0.0, self.dpi_scale)?;
        screenshot::paint_pin_frame(&mut self.d2d, w_dip, h_dip)?;
        self.d2d.present(false)
    }
}
