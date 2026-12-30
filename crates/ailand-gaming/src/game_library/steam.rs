//! Steam library scanner (`libraryfolders.vdf`, `localconfig.vdf` playtimes, cover discovery).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ailand_core::GameEntry;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};

const IGNORED_APPIDS: &[&str] = &[
    "228980", "431960", "1007", "1070560", "1391110", "1493710", "1628350",
];
pub(super) const IGNORED_MARKERS: &[&str] = &[
    "redistributable",
    "steamworks common",
    "proton ",
    "steam linux runtime",
    "wallpaper engine",
    "dedicated server",
];

fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    let sub_w = HSTRING::from(subkey);
    let val_w = HSTRING::from(value_name);
    let mut key = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()), Some(0), KEY_READ, &mut key).is_err() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(key, PCWSTR(val_w.as_ptr()), None, None, Some(buf.as_mut_ptr().cast()), Some(&mut len));
        let _ = RegCloseKey(key);
        if ok.is_err() || len < 2 {
            return None;
        }
        let u16_len = (len as usize / 2).min(buf.len());
        let end = buf[..u16_len].iter().position(|&c| c == 0).unwrap_or(u16_len);
        Some(String::from_utf16_lossy(&buf[..end]).trim().to_string())
    }
}

fn steam_root() -> Option<PathBuf> {
    if let Some(val) = read_hkcu_string(r"Software\Valve\Steam", "SteamPath") {
        let p = PathBuf::from(val);
        if p.exists() {
            return Some(p);
        }
    }
    let fallback = PathBuf::from(r"C:\Program Files (x86)\Steam");
    fallback.exists().then_some(fallback)
}

fn read_vdf_quoted(s: &str) -> Option<(String, &str)> {
    let rest = s.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                if let Some((_, esc)) = chars.next() {
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => out.push(other),
                    }
                } else {
                    return None;
                }
            }
            '"' => return Some((out, &rest[i + 1..])),
            other => out.push(other),
        }
    }
    None
}

fn extract_vdf_kv(line: &str) -> Option<(String, String)> {
    let (k, after_k) = read_vdf_quoted(line)?;
    if after_k.is_empty() || !after_k.starts_with(char::is_whitespace) {
        return None;
    }
    let (v, tail) = read_vdf_quoted(after_k)?;
    let tail_trim = tail.trim();
    if !tail_trim.is_empty() && !tail_trim.starts_with("//") {
        return None;
    }
    Some((k, v))
}

fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let mut seen = HashSet::new();
    let mut push_lib = |base: PathBuf| {
        let sa = if base.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("steamapps")) {
            base
        } else {
            base.join("steamapps")
        };
        if sa.is_dir() && seen.insert(sa.to_string_lossy().to_ascii_lowercase()) {
            libs.push(sa);
        }
    };
    push_lib(root.to_path_buf());
    if let Ok(raw) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
        for line in raw.lines() {
            if let Some((k, v)) = extract_vdf_kv(line) {
                if k.eq_ignore_ascii_case("path") {
                    push_lib(PathBuf::from(v));
                }
            }
        }
    }
    libs
}

fn parse_localconfig_playtimes(root: &Path) -> HashMap<String, (u32, i64)> {
    let mut out = HashMap::new();
    let Ok(entries) = std::fs::read_dir(root.join("userdata")) else { return out };
    for entry in entries.filter_map(|e| e.ok()) {
        let Ok(raw) = std::fs::read_to_string(entry.path().join("config").join("localconfig.vdf")) else {
            continue;
        };
        let mut stack: Vec<String> = Vec::new();
        let mut pending: Option<String> = None;
        let mut apps_depth: Option<usize> = None;
        let mut cur_app: Option<String> = None;
        let (mut cur_pt, mut cur_lp) = (0u32, 0i64);
        for line in raw.lines() {
            let s = line.trim();
            if s == "{" {
                let key = pending.take().unwrap_or_default();
                stack.push(key.clone());
                if apps_depth.is_none()
                    && key.eq_ignore_ascii_case("apps")
                    && stack.len() >= 2
                    && stack[stack.len() - 2].eq_ignore_ascii_case("steam")
                {
                    apps_depth = Some(stack.len());
                } else if apps_depth.is_some_and(|d| stack.len() == d + 1)
                    && !key.is_empty()
                    && key.bytes().all(|b| b.is_ascii_digit())
                {
                    cur_app = Some(key);
                    cur_pt = 0;
                    cur_lp = 0;
                }
            } else if s == "}" {
                if let Some(d) = apps_depth {
                    if stack.len() == d + 1 {
                        if let Some(app) = cur_app.take() {
                            let e = out.entry(app).or_insert((0, 0));
                            e.0 = e.0.max(cur_pt);
                            e.1 = e.1.max(cur_lp);
                        }
                    } else if stack.len() == d {
                        apps_depth = None;
                    }
                }
                stack.pop();
                pending = None;
            } else if let Some((k, v)) = extract_vdf_kv(s) {
                pending = None;
                if cur_app.is_some() && apps_depth.is_some_and(|d| stack.len() == d + 1) {
                    if k.eq_ignore_ascii_case("playtime") { cur_pt = v.parse().unwrap_or(0); }
                    else if k.eq_ignore_ascii_case("lastplayed") { cur_lp = v.parse().unwrap_or(0); }
                }
            } else if let Some((tok, tail)) = read_vdf_quoted(s) {
                if tail.trim().is_empty() {
                    pending = Some(tok);
                }
            }
        }
    }
    out
}

fn find_steam_cover(root: &Path, appid: &str) -> String {
    let cache = root.join("appcache").join("librarycache");
    if !cache.is_dir() { return String::new(); }
    let priority = ["library_600x900_2x.jpg", "library_600x900.jpg", "library_capsule_2x.jpg", "library_capsule.jpg", "header.jpg"];
    let app_dir = cache.join(appid);
    if app_dir.is_dir() {
        let mut dirs = vec![app_dir.clone()];
        if let Ok(read) = std::fs::read_dir(&app_dir) {
            for e in read.filter_map(|x| x.ok()) {
                if e.path().is_dir() { dirs.push(e.path()); }
            }
        }
        for name in priority {
            for d in &dirs {
                let cand = d.join(name);
                if cand.is_file() { return cand.to_string_lossy().into_owned(); }
            }
        }
    }
    for legacy in [format!("{appid}_library_600x900_2x.jpg"), format!("{appid}_library_600x900.jpg"), format!("{appid}_library_capsule.jpg"), format!("{appid}_header.jpg")] {
        let cand = cache.join(legacy);
        if cand.is_file() { return cand.to_string_lossy().into_owned(); }
    }
    String::new()
}

pub(super) fn scan_steam_games() -> Vec<GameEntry> {
    let Some(root) = steam_root() else { return Vec::new() };
    let playtimes = parse_localconfig_playtimes(&root);
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for lib in steam_libraries(&root) {
        let Ok(read) = std::fs::read_dir(lib) else { continue };
        for item in read.filter_map(|e| e.ok()) {
            let name = item.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) { continue; }
            let Ok(raw) = std::fs::read_to_string(item.path()) else { continue };
            let (mut appid, mut title, mut last_played, mut state_flags) =
                (String::new(), String::new(), 0i64, None::<u32>);
            for line in raw.lines() {
                if let Some((k, v)) = extract_vdf_kv(line) {
                    if k.eq_ignore_ascii_case("appid") { appid = v; }
                    else if k.eq_ignore_ascii_case("name") { title = v; }
                    else if k.eq_ignore_ascii_case("lastplayed") { last_played = v.parse().unwrap_or(0); }
                    else if k.eq_ignore_ascii_case("stateflags") { state_flags = v.parse().ok(); }
                }
            }
            if !state_flags.is_some_and(|f| (f & 4) != 0)
                || appid.is_empty()
                || title.is_empty()
                || IGNORED_APPIDS.contains(&appid.as_str())
                || IGNORED_MARKERS.iter().any(|m| title.to_ascii_lowercase().contains(m))
                || !seen.insert(appid.clone())
            {
                continue;
            }
            let (pt_min, lc_lp) = playtimes.get(&appid).copied().unwrap_or((0, 0));
            entries.push(GameEntry {
                launch_uri: format!("steam://rungameid/{appid}"),
                cover_path: find_steam_cover(&root, &appid),
                appid,
                title,
                playtime_minutes: pt_min,
                last_played: last_played.max(lc_lp),
                store: "steam".into(),
                cover: None,
                accent: None,
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdf_parser_handles_escapes_and_comments() {
        assert_eq!(
            extract_vdf_kv(r#""name"  "Game \"Quoted\" \\ Path" // comment"#),
            Some(("name".into(), "Game \"Quoted\" \\ Path".into()))
        );
        assert_eq!(
            extract_vdf_kv(r#""path" "D:\\SteamLibrary""#),
            Some(("path".into(), r"D:\SteamLibrary".into()))
        );
        assert_eq!(extract_vdf_kv(r#""only_key""#), None);
    }
}
