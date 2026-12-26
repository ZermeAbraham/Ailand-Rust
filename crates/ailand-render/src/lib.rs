//! High-level GPU render engine hiding COM, D3D11, Direct2D, DirectWrite, and Composition.

mod backdrop;
mod compositor;
mod d2d;
mod painter;

use ailand_core::{theme_spec, IslandModel, ThemeId};
use windows::core::Result;
use windows::Win32::Foundation::HWND;

use crate::compositor::CompositionHost;
pub use crate::d2d::RenderBackend;
use crate::d2d::D2dContext;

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
        painter::paint_frame(&mut self.d2d, model)?;
        self.d2d.present(vsync)
    }
}
