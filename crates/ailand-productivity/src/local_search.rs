//! OneDrive-aware local app & file shortcut search (`SHGetKnownFolderPath`).
//! Uses a 5-min TTL in-RAM index populated off the UI thread so typing in Quick Ask does 0 disk I/O.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Programs,
    SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

const INDEX_TTL: Duration = Duration::from_secs(300);
const MAX_INDEX_ENTRIES: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSearchHit {
    pub name: String,
    pub subtitle: String,
    pub path: String,
}

#[derive(Clone)]
struct CachedEntry {
    disp_low: String,
    hit: LocalSearchHit,
}

struct IndexCache {
    built_at: Instant,
    entries: Vec<CachedEntry>,
}

fn cache_slot() -> &'static Mutex<Option<IndexCache>> {
    static SLOT: OnceLock<Mutex<Option<IndexCache>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast()));
        s.map(PathBuf::from).filter(|p| p.is_dir())
    }
}

fn index_dir(dir: &Path, label: &str, depth: usize, out: &mut Vec<CachedEntry>) {
    if out.len() >= MAX_INDEX_ENTRIES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        if out.len() >= MAX_INDEX_ENTRIES {
            return;
        }
        let path = ent.path();
        let Ok(ft) = ent.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let raw_name = ent.file_name().to_string_lossy().into_owned();
        if raw_name.starts_with('.') {
            continue;
        }
        if ft.is_dir() {
            if depth > 0 {
                index_dir(&path, label, depth - 1, out);
            }
            continue;
        }
        let low = raw_name.to_ascii_lowercase();
        if label == "App" && !(low.ends_with(".lnk") || low.ends_with(".url") || low.ends_with(".exe")) {
            continue;
        }
        if low.contains("uninstall") || low.contains("desinstalar") || low == "desktop.ini" {
            continue;
        }
        let display = raw_name
            .strip_suffix(".lnk")
            .or_else(|| raw_name.strip_suffix(".url"))
            .unwrap_or(&raw_name)
            .to_string();
        out.push(CachedEntry {
            disp_low: display.to_ascii_lowercase(),
            hit: LocalSearchHit {
                name: display,
                subtitle: label.to_string(),
                path: path.to_string_lossy().into_owned(),
            },
        });
    }
}

fn build_index() -> Vec<CachedEntry> {
    let mut entries = Vec::with_capacity(256);
    for (folder_id, label, depth) in [
        (&FOLDERID_Programs, "App", 2),
        (&FOLDERID_CommonPrograms, "App", 2),
        (&FOLDERID_Desktop, "Escritorio", 0),
        (&FOLDERID_Downloads, "Descargas", 0),
    ] {
        if let Some(dir) = known_folder(folder_id) {
            index_dir(&dir, label, depth, &mut entries);
        }
    }
    entries
}

static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct RefreshGuard;

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        REFRESH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// Refreshes the in-RAM local shortcut index on a background thread (never blocks UI typing).
pub fn spawn_prefetch_local_index() {
    let stale = cache_slot()
        .lock()
        .ok()
        .is_none_or(|g| g.as_ref().is_none_or(|c| c.built_at.elapsed() >= INDEX_TTL));
    if !stale {
        return;
    }
    if REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("ailand-localsearch".into())
        .stack_size(256 * 1024)
        .spawn(|| {
            let _guard = RefreshGuard;
            let entries = build_index();
            if let Ok(mut g) = cache_slot().lock() {
                *g = Some(IndexCache {
                    built_at: Instant::now(),
                    entries,
                });
            }
        });
    if spawned.is_err() {
        REFRESH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// Zero-disk-I/O query against the in-RAM cached index (returns empty while initial scan runs).
pub fn search_local_shortcuts(query: &str, max_results: usize) -> Vec<LocalSearchHit> {
    let q_low = query.trim().to_ascii_lowercase();
    if q_low.len() < 2 || max_results == 0 {
        return Vec::new();
    }
    let guard = match cache_slot().lock() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let Some(ref cache) = *guard else {
        drop(guard);
        spawn_prefetch_local_index();
        return Vec::new();
    };
    let needs_refresh = cache.built_at.elapsed() >= INDEX_TTL;
    let mut raw_hits: Vec<(i32, &LocalSearchHit)> = Vec::new();
    for entry in &cache.entries {
        let score = if entry.disp_low == q_low {
            0
        } else if entry.disp_low.starts_with(&q_low) {
            1
        } else if entry.disp_low.contains(&q_low) {
            2
        } else {
            continue;
        };
        raw_hits.push((score, &entry.hit));
    }
    raw_hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    let mut seen = HashSet::new();
    let results: Vec<LocalSearchHit> = raw_hits
        .into_iter()
        .filter(|(_, h)| seen.insert(h.name.to_ascii_lowercase()))
        .take(max_results)
        .map(|(_, h)| h.clone())
        .collect();
    drop(guard);
    if needs_refresh {
        spawn_prefetch_local_index();
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_cache_query_does_not_deadlock() {
        if let Ok(mut g) = cache_slot().lock() {
            *g = Some(IndexCache {
                built_at: Instant::now() - INDEX_TTL - Duration::from_secs(10),
                entries: vec![CachedEntry {
                    disp_low: "notepad".into(),
                    hit: LocalSearchHit {
                        name: "Notepad".into(),
                        subtitle: "App".into(),
                        path: r"C:\Windows\System32\notepad.exe".into(),
                    },
                }],
            });
        }
        let hits = search_local_shortcuts("note", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Notepad");
    }
}
