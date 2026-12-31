//! Chromium browser download discovery & lock-free `History` SQLite reader.
//! Zero background threads and zero polling: invoked only when `ReadDirectoryChangesW`
//! fires on a Chromium profile dir or while an active browser download is already running.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ailand_core::parse_json;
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
                    if let Some(json) = parse_json(&text) {
                        for sect in ["download", "savefile"] {
                            if let Some(dir_s) = json
                                .get(sect)
                                .and_then(|o| o.get("default_directory"))
                                .and_then(|v| v.as_str())
                            {
                                let dp = PathBuf::from(dir_s);
                                if dp.is_dir()
                                    && seen_d.insert(dp.to_string_lossy().to_ascii_lowercase())
                                {
                                    custom_dl_dirs.push(dp);
                                }
                            }
                        }
                    }
                }
                profile_dirs.push(cand);
            }
        }
    }
    (profile_dirs, custom_dl_dirs)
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

/// Returns the most recent in-progress (`state = 0`) download across `profile_dirs`.
pub(super) fn query_active_chromium_download(profile_dirs: &[PathBuf]) -> Option<ActiveChromiumDownload> {
    for dir in profile_dirs {
        let hist = dir.join("History");
        let Some(db) = open_history_ro(&hist) else {
            continue;
        };
        let Some(stmt) = db.prepare(
            "SELECT target_path, current_path, received_bytes, total_bytes \
             FROM downloads WHERE state = 0 ORDER BY start_time DESC LIMIT 1;",
        ) else {
            continue;
        };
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
