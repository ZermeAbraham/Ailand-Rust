//! Chromium browser download discovery & lock-free `History` SQLite reader.
//! Zero background threads and zero polling: invoked only when `ReadDirectoryChangesW`
//! fires on a Chromium profile dir or while an active browser download is already running.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ailand_storage::{WinSqlite, SQLITE_ROW};

const CHROMIUM_PROFILES: &[&str] = &[
    r"BraveSoftware\Brave-Browser\User Data",
    r"Google\Chrome\User Data",
    r"Microsoft\Edge\User Data",
    r"Opera Software\Opera GX Stable",
    r"Opera Software\Opera Stable",
    r"Vivaldi\User Data",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActiveChromiumDownload {
    pub(super) target_path: String,
    pub(super) current_path: String,
    pub(super) file_name: String,
    pub(super) received_bytes: u64,
    pub(super) total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CompletedChromiumDownload {
    pub(super) target_path: String,
    pub(super) file_name: String,
    pub(super) total_bytes: u64,
}

/// Discovers installed Chromium profile directories containing `History` and any
/// custom `download.default_directory` / `savefile.default_directory` folders.
pub(super) fn discover_chromium_dirs() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return (Vec::new(), Vec::new());
    };
    let local = PathBuf::from(local);
    let mut profile_dirs = Vec::new();
    let mut custom_dl_dirs = Vec::new();
    let mut seen_p = HashSet::new();
    let mut seen_d = HashSet::new();

    for rel in CHROMIUM_PROFILES {
        let base = local.join(rel);
        if !base.is_dir() {
            continue;
        }
        let mut candidates = vec![base.clone(), base.join("Default")];
        if let Ok(rd) = std::fs::read_dir(&base) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.starts_with("profile ") {
                        candidates.push(p);
                    }
                }
            }
        }
        for cand in candidates {
            if cand.join("History").is_file()
                && seen_p.insert(cand.to_string_lossy().to_ascii_lowercase())
            {
                let prefs = cand.join("Preferences");
                if let Ok(text) = std::fs::read_to_string(&prefs) {
                    for dp in extract_chromium_download_dirs(&text) {
                        if dp.is_dir() && seen_d.insert(dp.to_string_lossy().to_ascii_lowercase()) {
                            custom_dl_dirs.push(dp);
                        }
                    }
                }
                profile_dirs.push(cand);
            }
        }
    }
    (profile_dirs, custom_dl_dirs)
}

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

fn skip_json_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = i.checked_add(2)?,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let pos = skip_ws(bytes, start);
    match *bytes.get(pos)? {
        b'"' => skip_json_string(bytes, pos),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = pos;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => i = skip_json_string(bytes, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        _ => {
            let mut i = pos;
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1;
            }
            (i > pos).then_some(i)
        }
    }
}

fn parse_hex4(bytes: &[u8], i: usize) -> Option<u16> {
    let slice = bytes.get(i..i + 4)?;
    let s = std::str::from_utf8(slice).ok()?;
    u16::from_str_radix(s, 16).ok()
}

fn decode_json_str(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return None;
    }
    let inner = &bytes[1..bytes.len() - 1];
    if !inner.contains(&b'\\') {
        return std::str::from_utf8(inner).ok().map(String::from);
    }
    let mut out = String::with_capacity(inner.len());
    let mut i = 0usize;
    let mut run_start = 0usize;
    while i < inner.len() {
        if inner[i] != b'\\' {
            i += 1;
            continue;
        }
        if i > run_start {
            out.push_str(std::str::from_utf8(&inner[run_start..i]).ok()?);
        }
        let esc = *inner.get(i + 1)?;
        i += 2;
        match esc {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let code = parse_hex4(inner, i)?;
                i += 4;
                if (0xD800..=0xDBFF).contains(&code) {
                    if inner.get(i..i + 2) != Some(b"\\u") {
                        return None;
                    }
                    let low = parse_hex4(inner, i + 2)?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return None;
                    }
                    i += 6;
                    let scalar = 0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                    out.push(char::from_u32(scalar)?);
                } else {
                    out.push(char::from_u32(code as u32)?);
                }
            }
            _ => return None,
        }
        run_start = i;
    }
    if run_start < inner.len() {
        out.push_str(std::str::from_utf8(&inner[run_start..]).ok()?);
    }
    Some(out)
}

fn scan_object_fields<'a>(raw: &'a str, mut on_field: impl FnMut(&str, &'a str)) {
    let bytes = raw.as_bytes();
    let mut pos = skip_ws(bytes, 0);
    if bytes.get(pos) != Some(&b'{') {
        return;
    }
    pos = skip_ws(bytes, pos + 1);
    if bytes.get(pos) == Some(&b'}') {
        return;
    }
    loop {
        if bytes.get(pos) != Some(&b'"') {
            return;
        }
        let Some(key_end) = skip_json_string(bytes, pos) else {
            return;
        };
        let key = &raw[pos + 1..key_end - 1];
        pos = skip_ws(bytes, key_end);
        if bytes.get(pos) != Some(&b':') {
            return;
        }
        let val_start = skip_ws(bytes, pos + 1);
        let Some(val_end) = skip_json_value(bytes, val_start) else {
            return;
        };
        on_field(key, &raw[val_start..val_end]);
        pos = skip_ws(bytes, val_end);
        match bytes.get(pos) {
            Some(b',') => pos = skip_ws(bytes, pos + 1),
            _ => return,
        }
    }
}

/// Zero-AST extractor for top-level `download.default_directory` and
/// `savefile.default_directory` in Chromium `Preferences` JSON.
fn extract_chromium_download_dirs(text: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    scan_object_fields(text, |key, val| {
        if (key == "download" || key == "savefile") && val.starts_with('{') {
            scan_object_fields(val, |sub_key, sub_val| {
                if sub_key == "default_directory" && sub_val.starts_with('"') {
                    if let Some(dir_s) = decode_json_str(sub_val) {
                        if !dir_s.is_empty() {
                            dirs.push(PathBuf::from(dir_s));
                        }
                    }
                }
            });
        }
    });
    dirs
}

fn open_history_ro(history_path: &Path) -> Option<WinSqlite> {
    WinSqlite::open_readonly_nolock(history_path)
        .or_else(|| WinSqlite::open_immutable_readonly(history_path))
}

fn file_basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| String::from("Descarga"))
}

/// Returns the most recent in-progress (`state = 0`) download in a single Chromium profile dir.
pub(super) fn query_active_chromium_download_in_dir(dir: &Path) -> Option<ActiveChromiumDownload> {
    let hist = dir.join("History");
    let db = open_history_ro(&hist)?;
    let stmt = db.prepare(
        "SELECT target_path, current_path, received_bytes, total_bytes \
         FROM downloads WHERE state = 0 ORDER BY start_time DESC LIMIT 1;",
    )?;
    if stmt.step() == SQLITE_ROW {
        let target_path = stmt.col_text(0);
        let current_path = stmt.col_text(1);
        let rec_db = stmt.col_int64(2).max(0) as u64;
        let total_bytes = stmt.col_int64(3).max(0) as u64;
        let disk_len = if !current_path.is_empty() {
            std::fs::metadata(&current_path).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        let received_bytes = rec_db.max(disk_len);
        let name_src = if !target_path.is_empty() {
            target_path.as_str()
        } else {
            current_path.as_str()
        };
        return Some(ActiveChromiumDownload {
            file_name: file_basename(name_src),
            target_path,
            current_path,
            received_bytes,
            total_bytes,
        });
    }
    None
}

/// Returns the most recent in-progress (`state = 0`) download across `profile_dirs`.
pub(super) fn query_active_chromium_download(profile_dirs: &[PathBuf]) -> Option<ActiveChromiumDownload> {
    for dir in profile_dirs {
        if let Some(cr) = query_active_chromium_download_in_dir(dir) {
            return Some(cr);
        }
    }
    None
}

/// Checks if a specific `target_path` reached `state = 1` (completed) in any Chromium `History`.
pub(super) fn check_chromium_completed(
    profile_dirs: &[PathBuf],
    target_path: &str,
) -> Option<CompletedChromiumDownload> {
    if target_path.is_empty() {
        return None;
    }
    for dir in profile_dirs {
        let hist = dir.join("History");
        let Some(db) = open_history_ro(&hist) else {
            continue;
        };
        let Some(stmt) = db.prepare(
            "SELECT total_bytes, received_bytes, state FROM downloads \
             WHERE target_path = ?1 ORDER BY start_time DESC LIMIT 1;",
        ) else {
            continue;
        };
        stmt.bind_text(1, target_path);
        if stmt.step() == SQLITE_ROW {
            let total = stmt.col_int64(0).max(0) as u64;
            let rec = stmt.col_int64(1).max(0) as u64;
            let state = stmt.col_int64(2);
            if state == 1 {
                let disk = std::fs::metadata(target_path).map(|m| m.len()).unwrap_or(0);
                return Some(CompletedChromiumDownload {
                    target_path: target_path.to_string(),
                    file_name: file_basename(target_path),
                    total_bytes: disk.max(total).max(rec),
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_only_top_level_download_and_savefile_dirs() {
        let prefs = r#"{
            "extensions": { "settings": { "download": { "default_directory": "C:\\Decoy\\Bad" } } },
            "other": { "nested": { "default_directory": "C:\\Decoy2" } },
            "download": { "prompt_for_download": false, "default_directory": "D:\\Descargas\\Juegos", "extra": { "default_directory": "C:\\Decoy3" } },
            "savefile": { "default_directory": "E:\\Capturas \u0026 Files" }
        }"#;
        let dirs = extract_chromium_download_dirs(prefs);
        assert_eq!(
            dirs,
            vec![
                PathBuf::from(r"D:\Descargas\Juegos"),
                PathBuf::from(r"E:\Capturas & Files"),
            ]
        );
    }
}
