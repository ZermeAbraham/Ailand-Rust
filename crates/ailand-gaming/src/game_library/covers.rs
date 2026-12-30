//! WIC game cover decoder (124×172 PBGRA + dominant accent).

use std::path::Path;

use ailand_core::{extract_dominant_color, ColorRgba, MediaArtwork};
use windows::core::Interface;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Decodes a game cover file via WIC into a crisp `124x172` PBGRA bitmap + dominant accent color.
pub fn decode_game_cover_wic(path: &str, id: u64) -> Option<(MediaArtwork, Option<ColorRgba>)> {
    const W: u32 = 124;
    const H: u32 = 172;
    if path.is_empty() || !Path::new(path).is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let _com = crate::com_guard::ComGuard::init_mta();
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, W, H, WICBitmapInterpolationModeFant).ok()?;
        let src: IWICBitmapSource = scaler.cast().ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &src,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let stride = W * 4;
        let mut pbgra = vec![0u8; (stride * H) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut pbgra).ok()?;
        let accent = extract_dominant_color(&pbgra);
        Some((MediaArtwork { id, width: W, height: H, pbgra }, accent))
    }
}
