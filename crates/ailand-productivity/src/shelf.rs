//! Floating Drag & Drop Shelf manager (files, folders, images, and text snippets).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ailand_core::{ShelfItem, ShelfKind};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, SW_SHOWNORMAL,
};

use crate::clipboard::dib_to_png_bytes;

static SHELF_SEQ: AtomicU64 = AtomicU64::new(1);

fn sanitize_filename_token(raw: &str, fallback: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(40)
        .collect();
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean
    }
}

fn is_safe_open_url(url: &str) -> bool {
    let t = url.trim();
    if t.is_empty() || t.bytes().any(|b| b < 0x20 || b == 0x7F || b.is_ascii_whitespace()) {
        return false;
    }
    let low = t.to_ascii_lowercase();
    (low.starts_with("http://") || low.starts_with("https://"))
        && t.len() > 10
        || (low.starts_with("mailto:") && t.contains('@'))
}

fn is_executable_or_script(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "exe" | "bat" | "cmd" | "ps1" | "vbs" | "js" | "jse" | "wsf" | "msi" | "scr"
                    | "com" | "pif" | "lnk" | "hta"
            )
        })
}

fn default_shelf_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("AilandNative").join("shelf_files")
}

fn norm_key(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif"
            )
        })
        .unwrap_or(false)
}

/// Manages temporary items dropped or pasted into the floating Shelf.
pub struct ShelfService {
    shelf_dir: PathBuf,
    pub items: Vec<ShelfItem>,
}

impl Default for ShelfService {
    fn default() -> Self {
        Self::new()
    }
}

impl ShelfService {
    pub fn new() -> Self {
        let dir = default_shelf_dir();
        Self {
            shelf_dir: dir,
            items: Vec::new(),
        }
    }

    pub fn with_dir(shelf_dir: PathBuf) -> Self {
        Self {
            shelf_dir,
            items: Vec::new(),
        }
    }

    /// Removes orphan files left behind in `shelf_dir` from a previous crashed session.
    pub fn cleanup_orphan_files(&self) -> usize {
        let Ok(entries) = std::fs::read_dir(&self.shelf_dir) else {
            return 0;
        };
        let keep: std::collections::HashSet<String> = self
            .items
            .iter()
            .map(|it| norm_key(Path::new(&it.path)))
            .collect();
        let mut removed = 0usize;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && !keep.contains(&norm_key(&p)) && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    fn is_managed(&self, path: &Path) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        norm_key(parent) == norm_key(&self.shelf_dir)
    }

    fn ensure_dir(&self) -> bool {
        std::fs::create_dir_all(&self.shelf_dir).is_ok()
    }

    pub fn add_files(&mut self, paths: &[PathBuf], temporary: bool) -> usize {
        let mut existing: std::collections::HashSet<String> = self
            .items
            .iter()
            .map(|it| norm_key(Path::new(&it.path)))
            .collect();
        let mut added = 0;

        for p in paths {
            if !p.exists() {
                continue;
            }
            let key = norm_key(p);
            if !existing.insert(key) {
                continue;
            }
            let meta = std::fs::metadata(p).ok();
            let kind = if p.is_dir() {
                ShelfKind::Folder
            } else if is_image_ext(p) {
                ShelfKind::Image
            } else {
                ShelfKind::File
            };
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_string_lossy().into_owned());
            let size_bytes = if kind == ShelfKind::Folder {
                0
            } else {
                meta.map(|m| m.len()).unwrap_or(0)
            };
            let id = format!("s_{}", SHELF_SEQ.fetch_add(1, Ordering::Relaxed));
            self.items.insert(
                0,
                ShelfItem {
                    id,
                    kind,
                    name,
                    path: p.to_string_lossy().into_owned(),
                    preview_text: String::new(),
                    size_bytes,
                    temporary,
                },
            );
            added += 1;
        }
        added
    }

    pub fn add_text_snippet(&mut self, text: &str) -> Option<ShelfItem> {
        let clean = text.trim();
        if clean.is_empty() || !self.ensure_dir() {
            return None;
        }
        let seq = SHELF_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("Nota_{seq}.txt");
        let out = self.shelf_dir.join(&name);
        std::fs::write(&out, clean.as_bytes()).ok()?;
        let preview = clean
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(120)
            .collect();
        let item = ShelfItem {
            id: format!("s_{seq}"),
            kind: ShelfKind::Text,
            name,
            path: out.to_string_lossy().into_owned(),
            preview_text: preview,
            size_bytes: clean.len() as u64,
            temporary: true,
        };
        self.items.insert(0, item.clone());
        Some(item)
    }

    pub fn add_png_image(&mut self, png_bytes: &[u8], prefix: &str) -> Option<ShelfItem> {
        if png_bytes.is_empty() || !self.ensure_dir() {
            return None;
        }
        let seq = SHELF_SEQ.fetch_add(1, Ordering::Relaxed);
        let safe_prefix = sanitize_filename_token(prefix, "Imagen");
        let name = format!("{safe_prefix}_{seq}.png");
        let out = self.shelf_dir.join(&name);
        std::fs::write(&out, png_bytes).ok()?;
        let item = ShelfItem {
            id: format!("s_{seq}"),
            kind: ShelfKind::Image,
            name,
            path: out.to_string_lossy().into_owned(),
            preview_text: String::new(),
            size_bytes: png_bytes.len() as u64,
            temporary: true,
        };
        self.items.insert(0, item.clone());
        Some(item)
    }

    pub fn add_dib_image(&mut self, dib_bytes: &[u8]) -> Option<ShelfItem> {
        let png = dib_to_png_bytes(dib_bytes)?;
        self.add_png_image(&png, "Recorte")
    }

    pub fn existing_paths(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .map(|it| PathBuf::from(&it.path))
            .filter(|p| p.exists())
            .collect()
    }

    pub fn next_zip_output_path(&self, stamp: &str) -> Option<PathBuf> {
        if !self.ensure_dir() {
            return None;
        }
        let clean_stamp = sanitize_filename_token(&stamp.replace(' ', "_"), "archivo");
        let base = self.shelf_dir.join(format!("Estante_{clean_stamp}.zip"));
        if !base.exists() {
            return Some(base);
        }
        for k in 2..999 {
            let cand = self.shelf_dir.join(format!("Estante_{clean_stamp}_{k}.zip"));
            if !cand.exists() {
                return Some(cand);
            }
        }
        Some(base)
    }

    pub fn remove_at(&mut self, idx: usize) -> bool {
        if idx >= self.items.len() {
            return false;
        }
        let item = self.items.remove(idx);
        let path = Path::new(&item.path);
        if self.is_managed(path) {
            let _ = std::fs::remove_file(path);
        }
        true
    }

    pub fn clear_all(&mut self) {
        let items = std::mem::take(&mut self.items);
        for item in items {
            let path = Path::new(&item.path);
            if self.is_managed(path) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Opens a validated `http://`, `https://`, or `mailto:` URL in the default browser/client
    /// without requiring `Path::exists()`.
    pub fn open_url(url: &str) -> bool {
        let trimmed = url.trim();
        if !is_safe_open_url(trimmed) {
            return false;
        }
        let url_w = HSTRING::from(trimmed);
        let res = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(url_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        (res.0 as isize) > 32
    }

    pub fn open_item(path: &str) {
        let target = Path::new(path);
        if path.is_empty() || !target.exists() {
            return;
        }
        if is_executable_or_script(target) {
            let fname = target
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string());
            let prompt = HSTRING::from(format!(
                "¿Seguro que quieres ejecutar este archivo?\n\n{fname}"
            ));
            let res = unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(prompt.as_ptr()),
                    w!("Ailand — Confirmar ejecución"),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                )
            };
            if res != IDYES {
                return;
            }
        }
        let path_w = HSTRING::from(path);
        unsafe {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    pub fn reveal_in_explorer(path: &str) {
        if path.is_empty() || !Path::new(path).exists() {
            return;
        }
        let path_w = HSTRING::from(path);
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let pidl = ILCreateFromPathW(PCWSTR(path_w.as_ptr()));
            if !pidl.is_null() {
                let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
                CoTaskMemFree(Some(pidl.cast()));
            }
            if com_ok {
                CoUninitialize();
            }
        }
    }
}

impl Drop for ShelfService {
    fn drop(&mut self) {
        self.clear_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_dedups_and_only_deletes_managed_files() {
        let dir = std::env::temp_dir().join(format!("ailand_shelf_test_{}", std::process::id()));
        let managed = dir.join("managed");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let ext_file = dir.join("user_keep.txt");
        std::fs::write(&ext_file, b"keep me").unwrap();

        let mut shelf = ShelfService::with_dir(managed.clone());
        assert_eq!(shelf.add_files(std::slice::from_ref(&ext_file), false), 1);
        assert_eq!(shelf.add_files(std::slice::from_ref(&ext_file), false), 0); // deduped

        let note = shelf.add_text_snippet("Hola estante").unwrap();
        assert!(Path::new(&note.path).exists());
        assert_eq!(shelf.items.len(), 2);

        shelf.clear_all();
        assert!(ext_file.exists(), "external file must never be deleted");
        assert!(!Path::new(&note.path).exists(), "managed note must be removed");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitizes_tokens_and_detects_executables() {
        assert_eq!(sanitize_filename_token("../evil\\name:1", "fb"), "evilname1");
        assert_eq!(sanitize_filename_token("///", "fb"), "fb");
        assert!(is_executable_or_script(Path::new("tool.exe")));
        assert!(is_executable_or_script(Path::new("run.PS1")));
        assert!(!is_executable_or_script(Path::new("photo.png")));
        assert!(is_safe_open_url("https://campus.uveg.edu.mx/auth"));
        assert!(is_safe_open_url("http://example.com"));
        assert!(is_safe_open_url("mailto:user@example.com"));
        assert!(!is_safe_open_url("file:///C:/Windows/cmd.exe"));
        assert!(!is_safe_open_url("https://bad.com/\r\nfoo"));
        assert!(!is_safe_open_url("javascript:alert(1)"));
    }
}
