//! Crisp 256×256 center-cropped WIC PBGRA artwork decoder with cached factory
//! and chunked stream fallback when `stream.Size() == 0`.

use std::sync::atomic::{AtomicU64, Ordering};

use ailand_core::MediaArtwork;
use windows::core::Interface;
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

const ARTWORK_DIM: u32 = 256;
const MAX_THUMB_BYTES: usize = 4 * 1024 * 1024;
const CHUNK_BYTES: u32 = 64 * 1024;
static ARTWORK_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct ArtworkDecoder {
    wic: Option<IWICImagingFactory>,
}

impl ArtworkDecoder {
    pub fn new() -> Self {
        Self { wic: None }
    }

    pub fn release(&mut self) {
        self.wic = None;
    }

    pub fn decode(&mut self, thumb: &IRandomAccessStreamReference) -> Option<MediaArtwork> {
        let bytes = read_thumbnail_bytes(thumb)?;
        let factory = match self.wic.as_ref() {
            Some(f) => f,
            None => {
                self.wic = unsafe {
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
                };
                self.wic.as_ref()?
            }
        };

        unsafe {
            let wic_stream = factory.CreateStream().ok()?;
            wic_stream.InitializeFromMemory(&bytes).ok()?;
            let decoder = factory
                .CreateDecoderFromStream(
                    &wic_stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnLoad,
                )
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;

            let mut src_w = 0u32;
            let mut src_h = 0u32;
            frame.GetSize(&mut src_w, &mut src_h).ok()?;
            if src_w == 0 || src_h == 0 {
                return None;
            }

            // Center-crop to a square before scaling so 16:9 YouTube thumbnails never stretch.
            let crop_sz = src_w.min(src_h);
            let crop_x = (src_w - crop_sz) / 2;
            let crop_y = (src_h - crop_sz) / 2;
            let source_to_scale: IWICBitmapSource = if src_w != src_h {
                let clipper = factory.CreateBitmapClipper().ok()?;
                let rect = WICRect {
                    X: crop_x as i32,
                    Y: crop_y as i32,
                    Width: crop_sz as i32,
                    Height: crop_sz as i32,
                };
                clipper.Initialize(&frame, &rect).ok()?;
                clipper.cast().ok()?
            } else {
                frame.cast().ok()?
            };

            let target = ARTWORK_DIM.min(crop_sz.max(64));
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&source_to_scale, target, target, WICBitmapInterpolationModeFant)
                .ok()?;
            let converter = factory.CreateFormatConverter().ok()?;
            let scaler_src = scaler.cast::<IWICBitmapSource>().ok()?;
            converter
                .Initialize(
                    &scaler_src,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            let stride = target * 4;
            let mut pbgra = vec![0u8; (stride * target) as usize];
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pbgra)
                .ok()?;
            Some(MediaArtwork {
                id: ARTWORK_SEQ.fetch_add(1, Ordering::Relaxed),
                width: target,
                height: target,
                pbgra,
            })
        }
    }
}

fn read_thumbnail_bytes(thumb: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().unwrap_or(0);
    if size > MAX_THUMB_BYTES as u64 {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    if size > 0 {
        let len = size as u32;
        let loaded = reader.LoadAsync(len).ok()?.join().ok()?;
        if loaded == 0 {
            return None;
        }
        let mut bytes = vec![0u8; loaded as usize];
        reader.ReadBytes(&mut bytes).ok()?;
        return Some(bytes);
    }

    // Fallback for providers reporting Size() == 0: read in 64 KB chunks until EOF.
    let mut out = Vec::new();
    loop {
        if out.len() >= MAX_THUMB_BYTES {
            break;
        }
        let want = CHUNK_BYTES.min((MAX_THUMB_BYTES - out.len()) as u32);
        let Ok(loaded) = reader.LoadAsync(want).and_then(|op| op.join()) else {
            break;
        };
        if loaded == 0 {
            break;
        }
        let mut chunk = vec![0u8; loaded as usize];
        if reader.ReadBytes(&mut chunk).is_err() {
            break;
        }
        out.extend_from_slice(&chunk);
        if loaded < want {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}
