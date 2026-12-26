//! `Windows.UI.Composition` host owning the desktop target, rounded blur clip, and swapchain visual.

use std::cell::RefCell;

use ailand_core::RectF;
use windows::core::{Interface, Result};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionGeometricClip, CompositionRoundedRectangleGeometry, Compositor,
    ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};
use windows_numerics::Vector2;

use crate::backdrop::create_backdrop_brush;

thread_local! {
    static THREAD_DISPATCHER: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

fn ensure_thread_dispatcher() -> Result<()> {
    THREAD_DISPATCHER.with(|slot| {
        if slot.borrow().is_some() {
            return Ok(());
        }
        let dq_options = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        let dq = unsafe { CreateDispatcherQueueController(dq_options)? };
        *slot.borrow_mut() = Some(dq);
        Ok(())
    })
}

pub struct CompositionHost {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    backdrop_visual: SpriteVisual,
    backdrop_geometry: CompositionRoundedRectangleGeometry,
    _backdrop_clip: CompositionGeometricClip,
    content_visual: SpriteVisual,
    current_key: (i32, i32),
    backdrop_mode: &'static str,
    brush_cache: Vec<((i32, i32), CompositionBrush, &'static str)>,
}

fn effect_key(blur_sigma: f32, saturation: f32) -> (i32, i32) {
    ((blur_sigma * 10.0).round() as i32, (saturation * 100.0).round() as i32)
}

impl CompositionHost {
    pub fn new(
        hwnd: HWND,
        swap_chain: &IDXGISwapChain1,
        blur_sigma: f32,
        saturation: f32,
    ) -> Result<Self> {
        ensure_thread_dispatcher()?;

        let compositor = Compositor::new()?;
        let desktop_interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { desktop_interop.CreateDesktopWindowTarget(hwnd, true)? };

        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;

        // Backdrop visual with rounded geometric clip driven by the exact spring pill rect.
        let backdrop_visual = compositor.CreateSpriteVisual()?;
        let (backdrop_brush, backdrop_mode) =
            create_backdrop_brush(&compositor, blur_sigma, saturation)?;
        backdrop_visual.SetBrush(&backdrop_brush)?;
        let key = effect_key(blur_sigma, saturation);
        let brush_cache = vec![(key, backdrop_brush, backdrop_mode)];

        let backdrop_geometry = compositor.CreateRoundedRectangleGeometry()?;
        let backdrop_clip = compositor.CreateGeometricClipWithGeometry(&backdrop_geometry)?;
        backdrop_visual.SetClip(&backdrop_clip)?;

        // Content visual displaying the premultiplied Direct2D flip-sequential swapchain.
        let content_visual = compositor.CreateSpriteVisual()?;
        let interop: ICompositorInterop = compositor.cast()?;
        let surface = unsafe { interop.CreateCompositionSurfaceForSwapChain(swap_chain)? };
        let surface_brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        content_visual.SetBrush(&surface_brush)?;

        let children = root.Children()?;
        children.InsertAtTop(&backdrop_visual)?;
        children.InsertAtTop(&content_visual)?;

        Ok(Self {
            compositor,
            _target: target,
            root,
            backdrop_visual,
            backdrop_geometry,
            _backdrop_clip: backdrop_clip,
            content_visual,
            current_key: key,
            backdrop_mode,
            brush_cache,
        })
    }

    pub fn backdrop_mode(&self) -> &'static str {
        self.backdrop_mode
    }

    pub fn resize_surface(&self, phys_w: f32, phys_h: f32) -> Result<()> {
        let size = Vector2 {
            X: phys_w.max(1.0),
            Y: phys_h.max(1.0),
        };
        self.root.SetSize(size)?;
        self.backdrop_visual.SetSize(size)?;
        self.content_visual.SetSize(size)?;
        Ok(())
    }

    /// Updates the rounded GPU backdrop clip using physical pixels (`rect * dpi_scale`).
    pub fn update_clip(&self, rect_dip: RectF, radius_dip: f32, dpi_scale: f32) -> Result<()> {
        let s = dpi_scale.max(0.5);
        // Tight inset aligns the blurred backdrop flush behind our hairline double rim.
        let inset = 0.25;
        let w = (rect_dip.w - inset * 2.0).max(1.0) * s;
        let h = (rect_dip.h - inset * 2.0).max(1.0) * s;
        let r = (radius_dip - inset).clamp(0.0, rect_dip.w.min(rect_dip.h) * 0.5) * s;
        self.backdrop_geometry.SetOffset(Vector2 {
            X: (rect_dip.x + inset) * s,
            Y: (rect_dip.y + inset) * s,
        })?;
        self.backdrop_geometry.SetSize(Vector2 { X: w, Y: h })?;
        self.backdrop_geometry
            .SetCornerRadius(Vector2 { X: r, Y: r })?;
        Ok(())
    }

    pub fn set_backdrop_theme(
        &mut self,
        visible: bool,
        blur_sigma: f32,
        saturation: f32,
    ) -> Result<()> {
        self.backdrop_visual.SetIsVisible(visible)?;
        if !visible {
            return Ok(());
        }
        let key = effect_key(blur_sigma, saturation);
        if key != self.current_key {
            if let Some((_k, cached_brush, mode)) =
                self.brush_cache.iter().find(|(k, _, _)| *k == key)
            {
                self.backdrop_visual.SetBrush(cached_brush)?;
                self.backdrop_mode = mode;
            } else {
                let (brush, mode) =
                    create_backdrop_brush(&self.compositor, blur_sigma, saturation)?;
                self.backdrop_visual.SetBrush(&brush)?;
                self.brush_cache.push((key, brush, mode));
                self.backdrop_mode = mode;
            }
            self.current_key = key;
        }
        Ok(())
    }
}
