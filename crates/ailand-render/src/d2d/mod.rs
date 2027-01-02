//! Direct3D 11 + Direct2D + DirectWrite shared device, composition swapchain, and brush cache.

use std::marker::PhantomData;

mod brushes;
mod formats;
mod geometries;
mod recovery;

pub(crate) use brushes::{BrushCache, FilamentBrushSpec, LinearGradSpec, LinearSlot};
use brushes::create_bitmap_brush;
pub(crate) use formats::{measure_one_line, AlignedFormat, TextFormats};
pub(crate) use geometries::VectorAssets;
pub use recovery::is_device_lost_error;

use ailand_core::{GameEntry, MediaArtwork};
use windows::core::Result;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1BitmapBrush, ID2D1Device, ID2D1DeviceContext,
    ID2D1Factory1, ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIDevice1, IDXGIDevice3, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderBackend {
    #[default]
    Warp,
    Hardware,
}

#[derive(Clone)]
pub struct SharedGraphics {
    pub(crate) d3d_device: ID3D11Device,
    pub(crate) dxgi_device3: Option<IDXGIDevice3>,
    pub(crate) active_backend: &'static str,
    pub(crate) d2d_factory: ID2D1Factory1,
    pub(crate) d2d_device: ID2D1Device,
    pub(crate) dwrite: IDWriteFactory,
    pub(crate) formats: TextFormats,
    pub(crate) vectors: VectorAssets,
    pub(crate) compositor: windows::UI::Composition::Compositor,
    pub(crate) _not_send_sync: PhantomData<*const ()>,
}

pub(crate) struct CachedBitmap {
    pub id: u64,
    pub bmp: ID2D1Bitmap1,
    pub brush: Option<ID2D1BitmapBrush>,
}

pub(crate) type QaBodyCache = (u64, usize, i32, IDWriteTextLayout, f32);

pub fn fnv1a_64_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub struct D2dContext {
    pub(crate) shared: SharedGraphics,
    pub swap_chain: IDXGISwapChain1,
    pub dc: ID2D1DeviceContext,
    pub solid_brush: ID2D1SolidColorBrush,
    pub(crate) brushes: BrushCache,
    pub utf16_scratch: Vec<u16>,
    pub text_scratch: String,
    pub(crate) artwork_cache: Option<CachedBitmap>,
    pub(crate) wash_cache: Option<CachedBitmap>,
    pub launch_icon_cache: Option<(u64, ID2D1Bitmap1)>,
    pub(crate) game_cover_cache: Vec<CachedBitmap>,
    pub(crate) clip_thumb_cache: Vec<CachedBitmap>,
    pub(crate) qa_body_cache: Option<QaBodyCache>,
    pub(crate) lyric_layout_cache: Option<crate::views::LyricLayoutCache>,
    pub(crate) tab_widths: [Option<f32>; 7],
    pub(crate) mag_bmp: Option<ID2D1Bitmap1>,
    target_bitmap: Option<ID2D1Bitmap1>,
    pub formats: TextFormats,
    width_px: u32,
    height_px: u32,
    dpi: f32,
}

impl D2dContext {
    pub fn new(width_px: u32, height_px: u32, dpi: f32, backend: RenderBackend) -> Result<Self> {
        let (d3d_device, active_backend) = create_d3d_device(backend)?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;
        if let Ok(dxgi1) = dxgi_device.cast::<IDXGIDevice1>() {
            unsafe { let _ = dxgi1.SetMaximumFrameLatency(1); }
        }
        let dxgi_device3 = dxgi_device.cast::<IDXGIDevice3>().ok();
        let d2d_factory: ID2D1Factory1 = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let formats = TextFormats::new(&dwrite)?;
        let vectors = VectorAssets::new(&d2d_factory)?;
        crate::compositor::ensure_thread_dispatcher()?;
        let compositor = windows::UI::Composition::Compositor::new()?;
        let shared = SharedGraphics {
            d3d_device,
            dxgi_device3,
            active_backend,
            d2d_factory,
            d2d_device,
            dwrite,
            formats,
            vectors,
            compositor,
            _not_send_sync: PhantomData,
        };
        Self::new_shared(&shared, width_px, height_px, dpi)
    }

    pub fn new_shared(shared: &SharedGraphics, width_px: u32, height_px: u32, dpi: f32) -> Result<Self> {
        let (w, h) = (width_px.max(1), height_px.max(1));
        let dxgi_device: IDXGIDevice = shared.d3d_device.cast()?;
        let adapter = unsafe { dxgi_device.GetAdapter()? };
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&dxgi_device, &desc, None)? };
        let dc = unsafe { shared.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        let solid_brush = unsafe { dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None)? };
        let mut ctx = Self {
            shared: shared.clone(),
            swap_chain,
            dc,
            solid_brush,
            brushes: BrushCache::new(),
            utf16_scratch: Vec::with_capacity(64),
            text_scratch: String::with_capacity(128),
            artwork_cache: None,
            wash_cache: None,
            launch_icon_cache: None,
            game_cover_cache: Vec::new(),
            clip_thumb_cache: Vec::new(),
            qa_body_cache: None,
            lyric_layout_cache: None,
            tab_widths: [None; 7],
            mag_bmp: None,
            target_bitmap: None,
            formats: shared.formats.clone(),
            width_px: w,
            height_px: h,
            dpi,
        };
        ctx.attach_backbuffer(dpi)?;
        Ok(ctx)
    }

    pub fn shared_graphics(&self) -> SharedGraphics { self.shared.clone() }
    pub fn backend_name(&self) -> &'static str { self.shared.active_backend }

    pub fn trim(&mut self) {
        if self.utf16_scratch.capacity() > 512 { self.utf16_scratch.shrink_to(128); }
        if self.text_scratch.capacity() > 512 { self.text_scratch.shrink_to(128); }
        self.lyric_layout_cache = None;
        self.qa_body_cache = None;
        self.brushes.clear();
        unsafe { self.shared.d2d_device.ClearResources(0) };
        if let Some(dxgi3) = &self.shared.dxgi_device3 {
            unsafe { dxgi3.Trim() };
        }
    }

    pub fn sync_artwork(&mut self, art: Option<&MediaArtwork>) {
        sync_cached_with_brush(&self.dc, &mut self.artwork_cache, art);
    }

    pub fn sync_aura_wash(&mut self, wash: Option<&MediaArtwork>) {
        sync_cached_with_brush(&self.dc, &mut self.wash_cache, wash);
    }

    pub fn sync_launch_icon(&mut self, art: Option<&MediaArtwork>) {
        sync_cached_pbgra(&self.dc, &mut self.launch_icon_cache, art);
    }

    pub fn sync_game_covers(&mut self, games: &[GameEntry]) {
        for g in games {
            let Some(ref art) = g.cover else { continue };
            if self.game_cover_cache.iter().any(|cb| cb.id == art.id) { continue; }
            if self.game_cover_cache.len() >= 12 { self.game_cover_cache.remove(0); }
            if let Some(bmp) = upload_pbgra_bitmap(&self.dc, art) {
                self.game_cover_cache.push(CachedBitmap {
                    id: art.id,
                    brush: create_bitmap_brush(&self.dc, &bmp),
                    bmp,
                });
            }
        }
    }

    pub fn clear_game_covers(&mut self) {
        self.game_cover_cache.clear();
        self.game_cover_cache.shrink_to_fit();
    }

    pub fn sync_clip_thumbs(&mut self, thumbs: &[(i64, MediaArtwork)]) {
        self.clip_thumb_cache.retain(|cb| thumbs.iter().any(|(tid, _)| *tid as u64 == cb.id));
        for (id, art) in thumbs.iter().take(3) {
            let uid = *id as u64;
            if self.clip_thumb_cache.iter().any(|cb| cb.id == uid) { continue; }
            if let Some(bmp) = upload_pbgra_bitmap(&self.dc, art) {
                self.clip_thumb_cache.push(CachedBitmap {
                    id: uid,
                    brush: create_bitmap_brush(&self.dc, &bmp),
                    bmp,
                });
            }
        }
    }

    pub fn clear_clip_thumbs(&mut self) {
        self.clip_thumb_cache.clear();
        self.clip_thumb_cache.shrink_to_fit();
    }

    pub fn ensure_mag_bmp(&mut self) -> Option<&ID2D1Bitmap1> {
        if self.mag_bmp.is_none() {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                ..Default::default()
            };
            self.mag_bmp = unsafe {
                self.dc
                    .CreateBitmap(D2D_SIZE_U { width: 11, height: 11 }, None, 11 * 4, &props)
                    .ok()
            };
        }
        self.mag_bmp.as_ref()
    }

    pub fn measure_compact_lyric_width(&mut self, line: &str) -> f32 {
        measure_one_line(&self.shared.dwrite, &mut self.utf16_scratch, line, &self.formats.lyric.leading)
    }

    pub fn get_or_create_qa_body_layout(
        &mut self,
        text: &str,
        max_w: f32,
    ) -> Option<(&IDWriteTextLayout, f32)> {
        let hash = fnv1a_64_str(text);
        let len = text.len();
        let w_key = (max_w * 10.0).round() as i32;
        let hit = matches!(
            &self.qa_body_cache,
            Some((h, l, w, _, _)) if *h == hash && *l == len && *w == w_key
        );
        if !hit {
            self.utf16_scratch.clear();
            self.utf16_scratch.extend(text.encode_utf16());
            let layout = unsafe {
                self.shared.dwrite.CreateTextLayout(&self.utf16_scratch, &self.formats.label_wrap, max_w, 100_000.0).ok()?
            };
            let mut metrics = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            let content_h = if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                metrics.height
            } else {
                0.0
            };
            self.qa_body_cache = Some((hash, len, w_key, layout, content_h));
        }
        self.qa_body_cache.as_ref().map(|(_, _, _, l, h)| (l, *h))
    }

    pub fn measure_quick_ask_max_scroll(&mut self, text: &str, max_w: f32, viewport_h: f32) -> f32 {
        if text.is_empty() || max_w <= 1.0 {
            return 0.0;
        }
        self.get_or_create_qa_body_layout(text, max_w)
            .map(|(_, h)| (h - viewport_h).max(0.0))
            .unwrap_or(0.0)
    }

    fn attach_backbuffer(&mut self, dpi: f32) -> Result<()> {
        let surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: dpi,
            dpiY: dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bitmap = unsafe { self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))? };
        unsafe {
            self.dc.SetTarget(&bitmap);
            self.dc.SetDpi(dpi, dpi);
        }
        self.target_bitmap = Some(bitmap);
        self.dpi = dpi;
        Ok(())
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        let (w, h) = (width_px.max(1), height_px.max(1));
        if w == self.width_px && h == self.height_px {
            if (dpi - self.dpi).abs() > 0.1 {
                unsafe { self.dc.SetTarget(None); }
                self.target_bitmap = None;
                self.attach_backbuffer(dpi)?;
            }
            return Ok(());
        }
        unsafe { self.dc.SetTarget(None); }
        self.target_bitmap = None;
        if let Err(e) = unsafe { self.swap_chain.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) } {
            // Best-effort reattach of the existing backbuffer so `dc` never remains unbound on transient failure.
            let _ = self.attach_backbuffer(self.dpi);
            return Err(e);
        }
        self.width_px = w;
        self.height_px = h;
        self.attach_backbuffer(dpi)
    }

    pub fn present(&self, vsync: bool) -> Result<()> {
        unsafe { self.swap_chain.Present(if vsync { 1 } else { 0 }, DXGI_PRESENT(0)) }.ok()
    }
}

fn try_create_device(driver: windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE) -> Option<ID3D11Device> {
    let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED;
    if driver == D3D_DRIVER_TYPE_WARP {
        flags |= D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
    }
    let mut device = None;
    let hr = unsafe {
        D3D11CreateDevice(
            None, driver, windows::Win32::Foundation::HMODULE::default(),
            flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None,
        )
    };
    hr.is_ok().then_some(device).flatten()
}

fn create_d3d_device(backend: RenderBackend) -> Result<(ID3D11Device, &'static str)> {
    let order = match backend {
        RenderBackend::Warp => [(D3D_DRIVER_TYPE_WARP, "WARP"), (D3D_DRIVER_TYPE_HARDWARE, "Hardware")],
        RenderBackend::Hardware => [(D3D_DRIVER_TYPE_HARDWARE, "Hardware"), (D3D_DRIVER_TYPE_WARP, "WARP")],
    };
    for (driver, name) in order {
        if let Some(dev) = try_create_device(driver) { return Ok((dev, name)); }
    }
    Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

fn upload_pbgra_bitmap(dc: &ID2D1DeviceContext, a: &MediaArtwork) -> Option<ID2D1Bitmap1> {
    let byte_len = a.width.checked_mul(a.height)?.checked_mul(4)?;
    let pitch = a.width.checked_mul(4)?;
    if a.width == 0 || a.height == 0 || a.pbgra.len() < byte_len as usize {
        return None;
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    unsafe {
        dc.CreateBitmap(D2D_SIZE_U { width: a.width, height: a.height }, Some(a.pbgra.as_ptr().cast()), pitch, &props).ok()
    }
}

fn sync_cached_pbgra(dc: &ID2D1DeviceContext, slot: &mut Option<(u64, ID2D1Bitmap1)>, art: Option<&MediaArtwork>) {
    let Some(a) = art else { *slot = None; return; };
    if matches!(slot, Some((id, _)) if *id == a.id) { return; }
    *slot = upload_pbgra_bitmap(dc, a).map(|b| (a.id, b));
}

fn sync_cached_with_brush(dc: &ID2D1DeviceContext, slot: &mut Option<CachedBitmap>, art: Option<&MediaArtwork>) {
    let Some(a) = art else { *slot = None; return; };
    if matches!(slot, Some(cb) if cb.id == a.id) { return; }
    *slot = upload_pbgra_bitmap(dc, a).map(|bmp| CachedBitmap {
        id: a.id,
        brush: create_bitmap_brush(dc, &bmp),
        bmp,
    });
}
