//! Event-driven clipboard history service with deduplication, self-ignore TTL, and incognito mode.

mod dib;
mod win32;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ailand_core::{sha256_hex, ClipboardFilter, ClipboardItem, ClipboardItemKind, Sha256Hasher};
use ailand_storage::{unix_now_sec, Storage};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{EmptyClipboard, IsClipboardFormatAvailable};

pub use dib::{decode_dib_to_bgra, dib_to_png_bytes, encode_bgra_to_png, MAX_IMAGE_DIM};
use dib::{decode_png_to_dib, maybe_downscale_bgra};
pub use win32::is_clipboard_excluded_from_monitor;
use win32::{
    is_clipboard_excluded_locked, read_global_bytes, read_hdrop_files_locked,
    read_unicode_text_locked, write_global_bytes, ClipboardGuard, CF_DIB, CF_DIBV5, CF_HDROP,
    CF_UNICODETEXT,
};

pub const DEFAULT_MAX_TEXTS: usize = 30;
pub const DEFAULT_MAX_IMAGES: usize = 10;
pub const MAX_TEXT_CHARS: usize = 20_000;
const IGNORE_HASH_TTL: Duration = Duration::from_millis(2500);

/// Raw clipboard snapshot captured quickly on the UI thread under `ClipboardGuard` so heavy
/// decode/downscale/SHA-256/WIC/SQLite work can execute off the UI thread.
pub enum RawClipboardCapture {
    Text(String),
    Dib(Vec<u8>),
}

struct ComGuard(bool);
impl ComGuard {
    fn init_mta() -> Self {
        let ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        Self(ok)
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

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

fn unlink_paths(paths: &[String]) {
    for p in paths {
        if !p.is_empty() {
            let _ = std::fs::remove_file(p);
        }
    }
}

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

    pub fn is_incognito(&self) -> bool { self.incognito }
    pub fn set_incognito(&mut self, enabled: bool) { self.incognito = enabled; }
    pub fn toggle_incognito(&mut self) -> bool { self.incognito = !self.incognito; self.incognito }

    fn set_ignore_hash(&mut self, hash: String) {
        self.ignore_hash = Some((hash, Instant::now() + IGNORE_HASH_TTL));
    }

    pub fn consume_if_ignored(&mut self, hash: &str) -> bool {
        let Some((ref h, until)) = self.ignore_hash else { return false };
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

    pub fn active_ignore_hash(&mut self) -> Option<String> {
        let (h, until) = self.ignore_hash.as_ref()?;
        if Instant::now() > *until {
            self.ignore_hash = None;
            return None;
        }
        Some(h.clone())
    }

    pub fn cleanup_orphans_once(&mut self, storage: &Storage) {
        if self.cleaned_orphans { return; }
        self.cleaned_orphans = true;
        let Some(dir) = clipboard_images_dir() else { return };
        if !dir.exists() { return; }
        let referenced: HashSet<String> = storage
            .list_clipboard_image_paths()
            .into_iter()
            .map(|p| p.to_ascii_lowercase())
            .collect();
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("clip_") && name.ends_with(".png")
                && !referenced.contains(&path.to_string_lossy().to_ascii_lowercase())
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Fast UI-thread snapshot under `ClipboardGuard` (checks `CanIncludeInClipboardHistory == 0`
    /// inside the lock and bounds `CF_UNICODETEXT` reads before cloning).
    pub fn snapshot_os_clipboard(&mut self, hwnd: HWND) -> Option<RawClipboardCapture> {
        if self.incognito {
            return None;
        }
        let _guard = ClipboardGuard::open(hwnd)?;
        if is_clipboard_excluded_locked() {
            return None;
        }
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
            return Some(RawClipboardCapture::Dib(raw_dib));
        }
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_ok() {
            let text = read_unicode_text_locked(MAX_TEXT_CHARS)?;
            return Some(RawClipboardCapture::Text(text));
        }
        None
    }

    /// Heavy off-UI-thread processing: decode DIB, downscale, SHA-256, WIC PNG encode, SQLite upsert.
    pub fn process_raw_capture(
        raw: RawClipboardCapture,
        ignore_hash: Option<&str>,
        storage: &Storage,
        max_texts: usize,
        max_images: usize,
    ) -> Option<ClipboardItem> {
        match raw {
            RawClipboardCapture::Dib(raw_dib) => {
                let _com = ComGuard::init_mta();
                let (w, h, bgra) = decode_dib_to_bgra(&raw_dib)?;
                let (dw, dh, scaled) = maybe_downscale_bgra(w, h, bgra, MAX_IMAGE_DIM);
                let mut hasher = Sha256Hasher::new();
                hasher.update(&dw.to_le_bytes());
                hasher.update(b"x");
                hasher.update(&dh.to_le_bytes());
                hasher.update(b":");
                hasher.update(&scaled);
                let digest = hasher.finalize_hex();
                if ignore_hash == Some(digest.as_str()) {
                    return None;
                }
                let label = format!("Imagen {dw}×{dh} px");
                let (id, image_path) = if let Some(hit) = storage.touch_clipboard_by_hash(ClipboardItemKind::Image, &digest) {
                    if !hit.1.is_empty() && Path::new(&hit.1).exists() {
                        hit
                    } else {
                        // Cached PNG file was removed externally; re-encode and restore it.
                        let png = encode_bgra_to_png(dw, dh, &scaled)?;
                        let target = if !hit.1.is_empty() {
                            PathBuf::from(&hit.1)
                        } else {
                            let dir = clipboard_images_dir()?;
                            let _ = std::fs::create_dir_all(&dir);
                            dir.join(format!("clip_{}.png", &digest[..12]))
                        };
                        if let Some(parent) = target.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        std::fs::write(&target, &png).ok()?;
                        let out_str = target.to_string_lossy().into_owned();
                        let (new_id, pruned) = storage.upsert_clipboard_item(
                            ClipboardItemKind::Image, &digest, &label, &out_str, dw, dh, max_images.max(1),
                        )?;
                        unlink_paths(&pruned);
                        (new_id, out_str)
                    }
                } else {
                    let png = encode_bgra_to_png(dw, dh, &scaled)?;
                    let dir = clipboard_images_dir()?;
                    let _ = std::fs::create_dir_all(&dir);
                    let out_path = dir.join(format!("clip_{}.png", &digest[..12]));
                    std::fs::write(&out_path, &png).ok()?;
                    let out_str = out_path.to_string_lossy().into_owned();
                    let (new_id, pruned) = storage.upsert_clipboard_item(
                        ClipboardItemKind::Image, &digest, &label, &out_str, dw, dh, max_images.max(1),
                    )?;
                    unlink_paths(&pruned);
                    (new_id, out_str)
                };
                Some(ClipboardItem {
                    id, kind: ClipboardItemKind::Image, content_text: label, image_path,
                    content_hash: digest, width: dw, height: dh, pinned: false, created_at: unix_now_sec(),
                })
            }
            RawClipboardCapture::Text(mut text) => {
                if text.chars().count() > MAX_TEXT_CHARS {
                    text = text.chars().take(MAX_TEXT_CHARS).collect();
                }
                let digest = sha256_hex(text.as_bytes());
                if ignore_hash == Some(digest.as_str()) {
                    return None;
                }
                let (id, _) = storage.upsert_clipboard_item(
                    ClipboardItemKind::Text, &digest, &text, "", 0, 0, max_texts.max(1),
                )?;
                Some(ClipboardItem {
                    id, kind: ClipboardItemKind::Text, content_text: text, image_path: String::new(),
                    content_hash: digest, width: 0, height: 0, pinned: false, created_at: unix_now_sec(),
                })
            }
        }
    }

    pub fn capture_from_os_clipboard(
        &mut self,
        hwnd: HWND,
        storage: &Storage,
        max_texts: usize,
        max_images: usize,
    ) -> Option<ClipboardItem> {
        if self.incognito {
            return None;
        }
        self.cleanup_orphans_once(storage);
        let raw = self.snapshot_os_clipboard(hwnd)?;
        let ignore = self.active_ignore_hash();
        let item = Self::process_raw_capture(raw, ignore.as_deref(), storage, max_texts, max_images)?;
        let _ = self.consume_if_ignored(&item.content_hash);
        Some(item)
    }

    pub fn list_items(&self, storage: &Storage, filter: ClipboardFilter) -> Vec<ClipboardItem> {
        storage.list_clipboard_items(filter)
    }

    pub fn copy_text_to_clipboard(&mut self, hwnd: HWND, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.set_ignore_hash(sha256_hex(text.as_bytes()));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
        let Some(_guard) = ClipboardGuard::open(hwnd) else { return false };
        unsafe { if EmptyClipboard().is_err() { return false; } }
        write_global_bytes(CF_UNICODETEXT, &bytes)
    }

    pub fn copy_item_to_clipboard(&mut self, hwnd: HWND, item: &ClipboardItem) -> bool {
        match item.kind {
            ClipboardItemKind::Text => self.copy_text_to_clipboard(hwnd, &item.content_text),
            ClipboardItemKind::Image => {
                let path = Path::new(&item.image_path);
                if item.image_path.is_empty() || !path.exists() { return false; }
                let Some(dib) = decode_png_to_dib(path) else { return false };
                if !item.content_hash.is_empty() { self.set_ignore_hash(item.content_hash.clone()); }
                let Some(_guard) = ClipboardGuard::open(hwnd) else { return false };
                unsafe { if EmptyClipboard().is_err() { return false; } }
                write_global_bytes(CF_DIB, &dib)
            }
        }
    }

    pub fn toggle_pin(&self, storage: &Storage, id: i64) -> bool { storage.toggle_clipboard_pin(id) }

    pub fn delete_item(&self, storage: &Storage, id: i64) {
        if let Some(img) = storage.delete_clipboard_item(id) {
            let _ = std::fs::remove_file(img);
        }
    }

    pub fn clear_unpinned(&self, storage: &Storage) {
        unlink_paths(&storage.clear_unpinned_clipboard());
    }

    pub fn read_clipboard_for_shelf(hwnd: HWND) -> Option<ShelfPasteData> {
        let _guard = ClipboardGuard::open(hwnd)?;
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
                if let Some(files) = read_hdrop_files_locked() {
                    return Some(ShelfPasteData::Files(files));
                }
            }
            if IsClipboardFormatAvailable(CF_DIBV5).is_ok() || IsClipboardFormatAvailable(CF_DIB).is_ok() {
                if let Some(raw_dib) = read_global_bytes(CF_DIBV5).or_else(|| read_global_bytes(CF_DIB)) {
                    if let Some(png) = dib_to_png_bytes(&raw_dib) {
                        return Some(ShelfPasteData::ImagePng(png));
                    }
                }
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
                if let Some(text) = read_unicode_text_locked(MAX_TEXT_CHARS) {
                    return Some(ShelfPasteData::Text(text));
                }
            }
        }
        None
    }
}
