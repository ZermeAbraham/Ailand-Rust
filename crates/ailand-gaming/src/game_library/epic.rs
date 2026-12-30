//! Epic Games manifest scanner.

use std::collections::HashSet;
use std::path::PathBuf;

use ailand_core::{parse_json, GameEntry};

use super::steam::IGNORED_MARKERS;

pub(super) fn scan_epic_games() -> Vec<GameEntry> {
    let base = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let dir = base.join("Epic").join("EpicGamesLauncher").join("Data").join("Manifests");
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in read.filter_map(|e| e.ok()) {
        if item.path().extension().and_then(|s| s.to_str()) != Some("item") { continue; }
        let Ok(raw) = std::fs::read_to_string(item.path()) else { continue };
        let Some(v) = parse_json(&raw) else { continue };
        if v.get("bIsIncompleteInstall").and_then(|x| x.as_bool()).unwrap_or(false) { continue; }
        let app_name = v.get("AppName").and_then(|x| x.as_str()).unwrap_or("").trim();
        let main_app = v.get("MainGameAppName").and_then(|x| x.as_str()).unwrap_or(app_name).trim();
        let title = v.get("DisplayName").and_then(|x| x.as_str()).unwrap_or("").trim();
        if app_name.is_empty()
            || title.is_empty()
            || app_name != main_app
            || IGNORED_MARKERS.iter().any(|m| title.to_ascii_lowercase().contains(m))
            || !seen.insert(app_name.to_string())
        {
            continue;
        }
        let ns = v.get("CatalogNamespace").and_then(|x| x.as_str()).unwrap_or("");
        let item_id = v.get("CatalogItemId").and_then(|x| x.as_str()).unwrap_or("");
        let launch_uri = if !ns.is_empty() && !item_id.is_empty() {
            format!("com.epicgames.launcher://apps/{ns}%3A{item_id}%3A{app_name}?action=launch&silent=true")
        } else {
            format!("com.epicgames.launcher://apps/{app_name}?action=launch&silent=true")
        };
        out.push(GameEntry {
            appid: app_name.to_string(),
            title: title.to_string(),
            playtime_minutes: 0,
            last_played: 0,
            cover_path: String::new(),
            launch_uri,
            store: "epic".into(),
            cover: None,
            accent: None,
        });
    }
    out
}
