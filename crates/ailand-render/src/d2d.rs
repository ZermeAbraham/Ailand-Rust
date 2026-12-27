//! Direct3D 11 + Direct2D + DirectWrite device and composition swapchain management.

use ailand_core::{GameEntry, MediaArtwork};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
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

pub struct TextFormats {
    pub clock: IDWriteTextFormat,
    pub idle_clock: IDWriteTextFormat,
    pub lyric: IDWriteTextFormat,
    pub song_title: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    pub sub: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub weather_hero: IDWriteTextFormat,
    pub temp_big: IDWriteTextFormat,
    #[allow(dead_code)]
    pub metric_val: IDWriteTextFormat,
    pub metric_lbl: IDWriteTextFormat,
    pub tiny: IDWriteTextFormat,
    pub chip: IDWriteTextFormat,
    pub toast_title: IDWriteTextFormat,
    pub toast_sub: IDWriteTextFormat,
}

impl TextFormats {
    fn new(dwrite: &IDWriteFactory) -> Result<Self> {
        let make = |size: f32, weight| -> Result<IDWriteTextFormat> {
            unsafe {
                let fmt = dwrite.CreateTextFormat(
                    windows::core::w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    windows::core::w!("es-MX"),
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trimming, Some(&sign));
                }
                Ok(fmt)
            }
        };
        Ok(Self {
            clock: make(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            idle_clock: make(26.0, DWRITE_FONT_WEIGHT_BOLD)?,
            lyric: make(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            song_title: make(16.0, DWRITE_FONT_WEIGHT_BOLD)?,
            label: make(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            sub: make(11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            title: make(15.5, DWRITE_FONT_WEIGHT_BOLD)?,
            weather_hero: make(22.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            temp_big: make(24.0, DWRITE_FONT_WEIGHT_BOLD)?,
            metric_val: make(14.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            metric_lbl: make(10.5, DWRITE_FONT_WEIGHT_REGULAR)?,
            tiny: make(9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            chip: make(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_title: make(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_sub: make(11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
        })
    }
}

pub struct D2dContext {
    _d3d_device: ID3D11Device,
    dxgi_device3: Option<IDXGIDevice3>,
    active_backend: &'static str,
    pub swap_chain: IDXGISwapChain1,
    _d2d_factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    pub dc: ID2D1DeviceContext,
    pub solid_brush: ID2D1SolidColorBrush,
    pub utf16_scratch: Vec<u16>,
    pub artwork_cache: Option<(u64, ID2D1Bitmap1)>,
    pub wash_cache: Option<(u64, ID2D1Bitmap1)>,
    pub launch_icon_cache: Option<(u64, ID2D1Bitmap1)>,
    pub game_cover_cache: Vec<(u64, ID2D1Bitmap1)>,
    target_bitmap: Option<ID2D1Bitmap1>,
    dwrite: IDWriteFactory,
    pub formats: TextFormats,
    width_px: u32,
    height_px: u32,
    dpi: f32,
}

impl D2dContext {
    pub fn new(width_px: u32, height_px: u32, dpi: f32, backend: RenderBackend) -> Result<Self> {
        let w = width_px.max(1);
        let h = height_px.max(1);

        let (d3d_device, active_backend) = create_d3d_device(backend)?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;
        if let Ok(dxgi1) = dxgi_device.cast::<IDXGIDevice1>() {
            unsafe {
                let _ = dxgi1.SetMaximumFrameLatency(1);
            }
        }
        let dxgi_device3 = dxgi_device.cast::<IDXGIDevice3>().ok();
        let adapter = unsafe { dxgi_device.GetAdapter()? };
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&dxgi_device, &desc, None)? };

        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device)? };
        let dc = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        let solid_brush = unsafe {
            dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )?
        };

        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let formats = TextFormats::new(&dwrite)?;

        let mut ctx = Self {
            _d3d_device: d3d_device,
            dxgi_device3,
            active_backend,
            swap_chain,
            _d2d_factory: d2d_factory,
            _d2d_device: d2d_device,
            dc,
            solid_brush,
            utf16_scratch: Vec::with_capacity(64),
            artwork_cache: None,
            wash_cache: None,
            launch_icon_cache: None,
            game_cover_cache: Vec::new(),
            target_bitmap: None,
            dwrite,
            formats,
            width_px: w,
            height_px: h,
            dpi,
        };
        ctx.attach_backbuffer(dpi)?;
        Ok(ctx)
    }

    pub fn backend_name(&self) -> &'static str {
        self.active_backend
    }

    pub fn trim(&self) {
        if let Some(dxgi3) = &self.dxgi_device3 {
            unsafe { dxgi3.Trim() };
        }
    }

    /// Uploads decoded PBGRA artwork to a cached D2D bitmap only when `art.id` changes.
    pub fn sync_artwork(&mut self, art: Option<&MediaArtwork>) {
        sync_cached_pbgra(&self.dc, &mut self.artwork_cache, art);
    }

    /// Uploads the tiny 16x12 blurred Album Aura wash texture only when `wash.id` changes.
    pub fn sync_aura_wash(&mut self, wash: Option<&MediaArtwork>) {
        sync_cached_pbgra(&self.dc, &mut self.wash_cache, wash);
    }

    /// Uploads the native app launch icon temporarily (cleared automatically when `art` is `None`).
    pub fn sync_launch_icon(&mut self, art: Option<&MediaArtwork>) {
        sync_cached_pbgra(&self.dc, &mut self.launch_icon_cache, art);
    }

    /// Lazily uploads game carousel covers (capped to 12 bitmaps, freed when Game Bar closes).
    pub fn sync_game_covers(&mut self, games: &[GameEntry]) {
        for g in games {
            let Some(ref art) = g.cover else {
                continue;
            };
            if self.game_cover_cache.iter().any(|(id, _)| *id == art.id) {
                continue;
            }
            if self.game_cover_cache.len() >= 12 {
                self.game_cover_cache.remove(0);
            }
            let mut slot = None;
            sync_cached_pbgra(&self.dc, &mut slot, Some(art));
            if let Some(pair) = slot {
                self.game_cover_cache.push(pair);
            }
        }
    }

    /// Immediately frees all Game Bar cover bitmaps from Direct2D memory.
    pub fn clear_game_covers(&mut self) {
        self.game_cover_cache.clear();
        self.game_cover_cache.shrink_to_fit();
    }

    /// Measures the single-line rendered width (in DIPs) needed for Nusa-style compact lyrics.
    pub fn measure_compact_lyric_width(&mut self, line: &str) -> f32 {
        measure_one_line(
            &self.dwrite,
            &mut self.utf16_scratch,
            line,
            &self.formats.lyric,
        )
    }

    /// Legacy dual-line measurement helper.
    pub fn measure_compact_text_width(&mut self, top: &str, sub: &str) -> f32 {
        let w_top = measure_one_line(
            &self.dwrite,
            &mut self.utf16_scratch,
            top,
            &self.formats.lyric,
        );
        let w_sub = measure_one_line(
            &self.dwrite,
            &mut self.utf16_scratch,
            sub,
            &self.formats.sub,
        );
        w_top.max(w_sub)
    }

    fn attach_backbuffer(&mut self, dpi: f32) -> Result<()> {
        let surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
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

    /// Safely resizes the swapchain by detaching and releasing the old target bitmap first.
    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        if w == self.width_px && h == self.height_px {
            if (dpi - self.dpi).abs() > 0.1 {
                unsafe { self.dc.SetDpi(dpi, dpi) };
                self.dpi = dpi;
            }
            return Ok(());
        }
        unsafe {
            self.dc.SetTarget(None);
        }
        self.target_bitmap = None;
        unsafe {
            self.swap_chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.width_px = w;
        self.height_px = h;
        self.attach_backbuffer(dpi)
    }

    pub fn present(&self, vsync: bool) -> Result<()> {
        let sync_interval = if vsync { 1 } else { 0 };
        unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)) }.ok()
    }
}

fn try_create_device(
    driver_type: windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE,
) -> Option<ID3D11Device> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED;
    let mut device = None;
    let hr = unsafe {
        D3D11CreateDevice(
            None,
            driver_type,
            windows::Win32::Foundation::HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    if hr.is_ok() {
        device
    } else {
        None
    }
}

fn create_d3d_device(backend: RenderBackend) -> Result<(ID3D11Device, &'static str)> {
    let order = match backend {
        RenderBackend::Warp => [
            (D3D_DRIVER_TYPE_WARP, "WARP"),
            (D3D_DRIVER_TYPE_HARDWARE, "Hardware"),
        ],
        RenderBackend::Hardware => [
            (D3D_DRIVER_TYPE_HARDWARE, "Hardware"),
            (D3D_DRIVER_TYPE_WARP, "WARP"),
        ],
    };
    for (driver, name) in order {
        if let Some(dev) = try_create_device(driver) {
            return Ok((dev, name));
        }
    }
    Err(windows::core::Error::from(
        windows::Win32::Foundation::E_FAIL,
    ))
}

fn sync_cached_pbgra(
    dc: &ID2D1DeviceContext,
    slot: &mut Option<(u64, ID2D1Bitmap1)>,
    art: Option<&MediaArtwork>,
) {
    let Some(a) = art else {
        *slot = None;
        return;
    };
    if a.width == 0 || a.height == 0 || a.pbgra.len() < (a.width * a.height * 4) as usize {
        *slot = None;
        return;
    }
    let needs_upload = match slot {
        Some((id, _)) => *id != a.id,
        None => true,
    };
    if needs_upload {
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
        let bmp = unsafe {
            dc.CreateBitmap(
                D2D_SIZE_U {
                    width: a.width,
                    height: a.height,
                },
                Some(a.pbgra.as_ptr().cast()),
                a.width * 4,
                &props,
            )
            .ok()
        };
        *slot = bmp.map(|b| (a.id, b));
    }
}

fn measure_one_line(
    dwrite: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    text: &str,
    format: &IDWriteTextFormat,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    scratch.clear();
    scratch.extend(text.encode_utf16());
    let Ok(layout) = (unsafe { dwrite.CreateTextLayout(scratch, format, 2000.0, 32.0) }) else {
        return 0.0;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        metrics.widthIncludingTrailingWhitespace.max(0.0)
    } else {
        0.0
    }
}
