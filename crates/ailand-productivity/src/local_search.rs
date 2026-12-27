//! Zero-RAM on-demand local app & file shortcut search (Start Menu + Desktop + Downloads).
//! No background indexer or persistent cache — 0 MB when Quick Ask is closed.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSearchHit {
    pub name: String,
    pub subtitle: String,
    pub path: String,
}

fn push_env_dir(out: &mut Vec<(&'static str, PathBuf, usize)>, var: &str, suffix: &str, label: &'static str, depth: usize) {
    if let Some(base) = std::env::var_os(var) {
        let p = PathBuf::from(base).join(suffix);
        if p.is_dir() {
            out.push((label, p, depth));
        }
    }
}

fn scan_dir(
    dir: &Path,
    label: &str,
    q_low: &str,
    depth: usize,
    hits: &mut Vec<(i32, LocalSearchHit)>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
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
                scan_dir(&path, label, q_low, depth - 1, hits);
            }
            continue;
        }
        let low = raw_name.to_ascii_lowercase();
        let display = if let Some(stem) = raw_name.strip_suffix(".lnk").or_else(|| raw_name.strip_suffix(".url")) {
            stem.to_string()
        } else {
            raw_name.clone()
        };
        let disp_low = display.to_ascii_lowercase();
        if label == "App" && !(low.ends_with(".lnk") || low.ends_with(".url") || low.ends_with(".exe")) {
            continue;
        }
        if low.contains("uninstall") || low.contains("desinstalar") || low == "desktop.ini" {
            continue;
        }
        let score = if disp_low == q_low {
            0
        } else if disp_low.starts_with(q_low) {
            1
        } else if disp_low.contains(q_low) {
            2
        } else {
            continue;
        };
        hits.push((
            score,
            LocalSearchHit {
                name: display,
                subtitle: label.to_string(),
                path: path.to_string_lossy().into_owned(),
            },
        ));
        if hits.len() >= 120 {
            return;
        }
    }
}

/// Searches Start Menu shortcuts, Desktop, and Downloads directly on demand.
pub fn search_local_shortcuts(query: &str, max_results: usize) -> Vec<LocalSearchHit> {
    let q_low = query.trim().to_ascii_lowercase();
    if q_low.len() < 2 || max_results == 0 {
        return Vec::new();
    }
    let mut roots = Vec::new();
    push_env_dir(
        &mut roots,
        "APPDATA",
        r"Microsoft\Windows\Start Menu\Programs",
        "App",
        2,
    );
    push_env_dir(
        &mut roots,
        "PROGRAMDATA",
        r"Microsoft\Windows\Start Menu\Programs",
        "App",
        2,
    );
    push_env_dir(&mut roots, "USERPROFILE", "Desktop", "Escritorio", 0);
    push_env_dir(&mut roots, "USERPROFILE", "Downloads", "Descargas", 0);

    let mut raw_hits = Vec::new();
    for (label, dir, depth) in roots {
        scan_dir(&dir, label, &q_low, depth, &mut raw_hits);
    }
    raw_hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));

    let mut seen = std::collections::HashSet::new();
    raw_hits
        .into_iter()
        .filter(|(_, h)| seen.insert(h.name.to_ascii_lowercase()))
        .take(max_results)
        .map(|(_, h)| h)
        .collect()
}
