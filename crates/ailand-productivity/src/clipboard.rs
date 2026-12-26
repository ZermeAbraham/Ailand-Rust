//! Native Win32 clipboard monitor, WIC image codec (DIB <-> PNG), and Shelf paste reader.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};

use ailand_core::{sha256_hex, ClipboardFilter, ClipboardItem, ClipboardItemKind};
use ailand_storage::{unix_now_sec, Storage};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

pub const DEFAULT_MAX_TEXTS: usize = 30;
pub const DEFAULT_MAX_IMAGES: usize = 10;
pub const MAX_TEXT_CHARS: usize = 20_000;
pub const MAX_IMAGE_DIM: u32 = 1920;
const IGNORE_HASH_TTL: Duration = Duration::from_millis(2500);

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

/// Data extracted when pasting clipboard contents directly into the floating Shelf.
pub enum ShelfPasteData {
    Files(Vec<PathBuf>),
    ImagePng(Vec<u8>),
    Text(String),
}

pub fn clipboard_images_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("AilandNative").join("clipboard_images"))
}

/// Checks Windows standard exclusion formats set by password managers (KeePass, Bitwarden, 1Password, Win+V OTP).
pub fn is_clipboard_excluded_from_monitor() -> bool {
    unsafe {
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
        ] {
            let fmt = RegisterClipboardFormatW(name);
            if fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok() {
                return true;
            }
        }
    }
    false
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open(hwnd: HWND) -> Option<Self> {
        for attempt in 0..8 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            if attempt < 7 {
                std::thread::sleep(Duration::from_millis(6));
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn read_global_bytes(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = GetClipboardData(fmt).ok()?;
        let hmem = HGLOBAL(handle.0);
        let size = GlobalSize(hmem);
        if size == 0 || size > 64 * 1024 * 1024 {
            return None;
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let out = slice.to_vec();
        let _ = GlobalUnlock(hmem);
        Some(out)
    }
}

fn read_unicode_text_locked() -> Option<String> {
    let bytes = read_global_bytes(CF_UNICODETEXT)?;
    let u16_count = bytes.len() / 2;
    let mut wide = Vec::with_capacity(u16_count);
    for pair in bytes.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            break;
        }
        wide.push(code);
    }
    let text = String::from_utf16_lossy(&wide);
    (!text.trim().is_empty()).then_some(text)
}

fn read_hdrop_files_locked() -> Option<Vec<PathBuf>> {
    unsafe {
        let handle = GetClipboardData(CF_HDROP).ok()?;
        let hdrop = HDROP(handle.0);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        if count == 0 {
            return None;
        }
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf));
            if got > 0 {
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..got as usize])));
            }
        }
        (!paths.is_empty()).then_some(paths)
    }
}

fn write_global_bytes(fmt: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(fmt, Some(HANDLE(hmem.0))).is_err() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        true
    }
}

/// Decodes a Windows CF_DIB / CF_DIBV5 buffer (24/32bpp BI_RGB or BI_BITFIELDS) into top-down 32bpp BGRA.
pub fn decode_dib_to_bgra(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height_raw = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bpp = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);

    if width <= 0 || height_raw == 0 || width > 8192 || height_raw.unsigned_abs() > 8192 {
        return None;
    }
    let w = width as usize;
    let h = height_raw.unsigned_abs() as usize;
    let top_down = height_raw < 0;

    let mut mask_offset = header_size;
    if compression == BI_BITFIELDS && header_size == 40 {
        mask_offset = mask_offset.checked_add(12)?;
    }
    let palette_bytes = (colors_used as usize).checked_mul(4)?;
    let pixel_offset = mask_offset.checked_add(palette_bytes)?;
    if pixel_offset >= dib.len() {
        return None;
    }
    let pixels = &dib[pixel_offset..];

    let mut out = vec![0u8; w * h * 4];
    match bpp {
        32 if compression == BI_RGB || compression == BI_BITFIELDS => {
            let stride = w * 4;
            if pixels.len() < stride * h {
                return None;
            }
            for y in 0..h {
                let src_y = if top_down { y } else { h - 1 - y };
                let src_row = &pixels[src_y * stride..(src_y + 1) * stride];
                let dst_row = &mut out[y * stride..(y + 1) * stride];
                dst_row.copy_from_slice(src_row);
                // Many legacy apps leave alpha byte zeroed for opaque screenshots.
                let any_alpha = dst_row.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                if !any_alpha {
                    for px in dst_row.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
            }
            Some((w as u32, h as u32, out))
        }
        24 if compression == BI_RGB => {
            let stride = (w * 3 + 3) & !3;
            if pixels.len() < stride * h {
                return None;
            }
            for y in 0..h {
                let src_y = if top_down { y } else { h - 1 - y };
                let src_row = &pixels[src_y * stride..src_y * stride + w * 3];
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    dst_row[x * 4] = src_row[x * 3];
                    dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                    dst_row[x * 4 + 2] = src_row[x * 3 + 2];
                    dst_row[x * 4 + 3] = 255;
                }
            }
            Some((w as u32, h as u32, out))
        }
        _ => None,
    }
}

/// Scales top-down BGRA image down if larger than `max_dim` (nearest/box lightweight downscale).
fn maybe_downscale_bgra(w: u32, h: u32, bgra: Vec<u8>, max_dim: u32) -> (u32, u32, Vec<u8>) {
    let max_side = w.max(h);
    if max_side <= max_dim || w == 0 || h == 0 {
        return (w, h, bgra);
    }
    let scale = max_dim as f32 / max_side as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let sy = ((y as u64 * h as u64) / nh as u64).min(h as u64 - 1) as usize;
        for x in 0..nw {
            let sx = ((x as u64 * w as u64) / nw as u64).min(w as u64 - 1) as usize;
            let si = (sy * w as usize + sx) * 4;
            let di = (y as usize * nw as usize + x as usize) * 4;
            out[di..di + 4].copy_from_slice(&bgra[si..si + 4]);
        }
    }
    (nw, nh, out)
}

/// Encodes top-down 32bpp BGRA pixels to PNG bytes using Windows Imaging Component (WIC).
pub fn encode_bgra_to_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || bgra.len() < (width * height * 4) as usize {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        let stride = width * 4;
        frame.WritePixels(height, stride, bgra).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let hmem = GetHGlobalFromStream(&stream).ok()?;
        let size = GlobalSize(hmem);
        if size == 0 {
            return None;
        }
        let locked = GlobalLock(hmem);
        if locked.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(locked.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(hmem);
        Some(out)
    }
}

/// Decodes a PNG file from disk into a bottom-up 32bpp `CF_DIB` buffer for clipboard copy.
fn decode_png_to_dib(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wic_stream = factory.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&wic_stream, ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let scaler = factory.CreateBitmapScaler().ok()?;
        let (dw, dh) = if w.max(h) > MAX_IMAGE_DIM {
            let s = MAX_IMAGE_DIM as f32 / w.max(h) as f32;
            (
                ((w as f32 * s).round() as u32).max(1),
                ((h as f32 * s).round() as u32).max(1),
            )
        } else {
            (w, h)
        };
        scaler
            .Initialize(&frame, dw, dh, WICBitmapInterpolationModeFant)
            .ok()?;
        let src: IWICBitmapSource = scaler.cast().ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &src,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let stride = (dw * 4) as usize;
        let mut top_down = vec![0u8; stride * dh as usize];
        conv.CopyPixels(ptr::null(), dw * 4, &mut top_down).ok()?;

        // Pack 40-byte BITMAPINFOHEADER + bottom-up BGRA pixels.
        let img_bytes = top_down.len();
        let mut dib = Vec::with_capacity(40 + img_bytes);
        dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&(dw as i32).to_le_bytes()); // biWidth
        dib.extend_from_slice(&(dh as i32).to_le_bytes()); // biHeight (+ = bottom-up)
        dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
        dib.extend_from_slice(&BI_RGB.to_le_bytes()); // biCompression
        dib.extend_from_slice(&(img_bytes as u32).to_le_bytes()); // biSizeImage
        dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
        dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
        dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
        dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
        for y in (0..dh as usize).rev() {
            dib.extend_from_slice(&top_down[y * stride..(y + 1) * stride]);
        }
        Some(dib)
    }
}

pub fn dib_to_png_bytes(dib: &[u8]) -> Option<Vec<u8>> {
    let (w, h, bgra) = decode_dib_to_bgra(dib)?;
    let (dw, dh, scaled) = maybe_downscale_bgra(w, h, bgra, MAX_IMAGE_DIM);
    encode_bgra_to_png(dw, dh, &scaled)
}

fn unlink_paths(paths: &[String]) {
    for p in paths {
        if !p.is_empty() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Event-driven clipboard history service with deduplication, self-ignore TTL, and incognito mode.
pub struct ClipboardService {
    incognito: bool,
    ignore_hash: Option<(String, Instant)>,
    cleaned_orphans: bool,
}

impl Default for ClipboardService {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardService {
    pub fn new() -> Self {
        Self {
            incognito: false,
            ignore_hash: None,
            cleaned_orphans: false,
        }
    }

    pub fn is_incognito(&self) -> bool {
        self.incognito
    }

    pub fn set_incognito(&mut self, enabled: bool) {
        self.incognito = enabled;
    }

    pub fn toggle_incognito(&mut self) -> bool {
        self.incognito = !self.incognito;
        self.incognito
    }

    fn set_ignore_hash(&mut self, hash: String) {
        self.ignore_hash = Some((hash, Instant::now() + IGNORE_HASH_TTL));
    }

    fn consume_if_ignored(&mut self, hash: &str) -> bool {
        let Some((ref h, until)) = self.ignore_hash else {
            return false;
        };
        if Instant::now() > until {
            self.ignore_hash = None;
            return false;
        }
        if h == hash {
            self.ignore_hash = None;
            return true;
        }
        false
    }

    pub fn cleanup_orphans_once(&mut self, storage: &Storage) {
        if self.cleaned_orphans {
            return;
        }
        self.cleaned_orphans = true;
        let Some(dir) = clipboard_images_dir() else {
            return;
        };
        if !dir.exists() {
            return;
        }
        let referenced: HashSet<String> = storage
            .list_clipboard_image_paths()
            .into_iter()
            .map(|p| p.to_ascii_lowercase())
            .collect();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("clip_") && name.ends_with(".png") {
                let key = path.to_string_lossy().to_ascii_lowercase();
                if !referenced.contains(&key) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }

    /// Reads the OS clipboard on `WM_CLIPBOARDUPDATE` (debounced) and persists to `storage`.
    pub fn capture_from_os_clipboard(
        &mut self,
        hwnd: HWND,
        storage: &Storage,
    ) -> Option<ClipboardItem> {
        if self.incognito || is_clipboard_excluded_from_monitor() {
            return None;
        }
        self.cleanup_orphans_once(storage);

        let _guard = ClipboardGuard::open(hwnd)?;

        // Prefer image over text when a bitmap screenshot is placed on the clipboard.
        let dib = unsafe {
            if IsClipboardFormatAvailable(CF_DIBV5).is_ok() {
                read_global_bytes(CF_DIBV5).or_else(|| read_global_bytes(CF_DIB))
            } else if IsClipboardFormatAvailable(CF_DIB).is_ok() {
                read_global_bytes(CF_DIB)
            } else {
                None
            }
        };
        if let Some(raw_dib) = dib {
            if let Some((w, h, bgra)) = decode_dib_to_bgra(&raw_dib) {
                let (dw, dh, scaled) = maybe_downscale_bgra(w, h, bgra, MAX_IMAGE_DIM);
                let mut hash_buf = Vec::with_capacity(24 + scaled.len());
                hash_buf.extend_from_slice(format!("{dw}x{dh}:").as_bytes());
                hash_buf.extend_from_slice(&scaled);
                let digest = sha256_hex(&hash_buf);
                if self.consume_if_ignored(&digest) {
                    return None;
                }
                let label = format!("Imagen {dw}×{dh} px");
                let (id, image_path) = if let Some(hit) =
                    storage.touch_clipboard_by_hash(ClipboardItemKind::Image, &digest)
                {
                    hit
                } else {
                    let png = encode_bgra_to_png(dw, dh, &scaled)?;
                    let dir = clipboard_images_dir()?;
                    let _ = std::fs::create_dir_all(&dir);
                    let out_path = dir.join(format!("clip_{}.png", &digest[..12]));
                    std::fs::write(&out_path, &png).ok()?;
                    let out_str = out_path.to_string_lossy().into_owned();
                    let (new_id, pruned) = storage.upsert_clipboard_item(
                        ClipboardItemKind::Image,
                        &digest,
                        &label,
                        &out_str,
                        dw,
                        dh,
                        DEFAULT_MAX_IMAGES,
                    )?;
                    unlink_paths(&pruned);
                    (new_id, out_str)
                };
                return Some(ClipboardItem {
                    id,
                    kind: ClipboardItemKind::Image,
                    content_text: label,
                    image_path,
                    content_hash: digest,
                    width: dw,
                    height: dh,
                    pinned: false,
                    created_at: unix_now_sec(),
                });
            }
        }

        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_ok() {
            let mut text = read_unicode_text_locked()?;
            if text.chars().count() > MAX_TEXT_CHARS {
                text = text.chars().take(MAX_TEXT_CHARS).collect();
            }
            let digest = sha256_hex(text.as_bytes());
            if self.consume_if_ignored(&digest) {
                return None;
            }
            let (id, _) = storage.upsert_clipboard_item(
                ClipboardItemKind::Text,
                &digest,
                &text,
                "",
                0,
                0,
                DEFAULT_MAX_TEXTS,
            )?;
            return Some(ClipboardItem {
                id,
                kind: ClipboardItemKind::Text,
                content_text: text,
                image_path: String::new(),
                content_hash: digest,
                width: 0,
                height: 0,
                pinned: false,
                created_at: unix_now_sec(),
            });
        }
        None
    }

    pub fn list_items(&self, storage: &Storage, filter: ClipboardFilter) -> Vec<ClipboardItem> {
        storage.list_clipboard_items(filter)
    }

    pub fn copy_item_to_clipboard(&mut self, hwnd: HWND, item: &ClipboardItem) -> bool {
        match item.kind {
            ClipboardItemKind::Text => {
                if item.content_text.is_empty() {
                    return false;
                }
                let digest = sha256_hex(item.content_text.as_bytes());
                self.set_ignore_hash(digest);
                let mut wide: Vec<u16> = item.content_text.encode_utf16().collect();
                wide.push(0);
                let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
                let Some(_guard) = ClipboardGuard::open(hwnd) else {
                    return false;
                };
                unsafe {
                    if EmptyClipboard().is_err() {
                        return false;
                    }
                }
                write_global_bytes(CF_UNICODETEXT, &bytes)
            }
            ClipboardItemKind::Image => {
                let path = Path::new(&item.image_path);
                if item.image_path.is_empty() || !path.exists() {
                    return false;
                }
                let Some(dib) = decode_png_to_dib(path) else {
                    return false;
                };
                if !item.content_hash.is_empty() {
                    self.set_ignore_hash(item.content_hash.clone());
                }
                let Some(_guard) = ClipboardGuard::open(hwnd) else {
                    return false;
                };
                unsafe {
                    if EmptyClipboard().is_err() {
                        return false;
                    }
                }
                write_global_bytes(CF_DIB, &dib)
            }
        }
    }

    pub fn toggle_pin(&self, storage: &Storage, id: i64) -> bool {
        storage.toggle_clipboard_pin(id)
    }

    pub fn delete_item(&self, storage: &Storage, id: i64) {
        if let Some(img) = storage.delete_clipboard_item(id) {
            let _ = std::fs::remove_file(img);
        }
    }

    pub fn clear_unpinned(&self, storage: &Storage) {
        let pruned = storage.clear_unpinned_clipboard();
        unlink_paths(&pruned);
    }

    /// Reads files, DIB image, or text from the OS clipboard for one-click Shelf paste.
    pub fn read_clipboard_for_shelf(hwnd: HWND) -> Option<ShelfPasteData> {
        let _guard = ClipboardGuard::open(hwnd)?;
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
                if let Some(files) = read_hdrop_files_locked() {
                    return Some(ShelfPasteData::Files(files));
                }
            }
            if IsClipboardFormatAvailable(CF_DIBV5).is_ok()
                || IsClipboardFormatAvailable(CF_DIB).is_ok()
            {
                let dib = read_global_bytes(CF_DIBV5).or_else(|| read_global_bytes(CF_DIB));
                if let Some(raw_dib) = dib {
                    if let Some(png) = dib_to_png_bytes(&raw_dib) {
                        return Some(ShelfPasteData::ImagePng(png));
                    }
                }
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
                if let Some(text) = read_unicode_text_locked() {
                    return Some(ShelfPasteData::Text(text));
                }
            }
        }
        None
    }
}
