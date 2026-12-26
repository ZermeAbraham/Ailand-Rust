//! Lazy Steam + Epic Games library scanner, WIC cover decoder, and Playnite launcher.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ailand_core::{extract_dominant_color, parse_json, ColorRgba, GameEntry, MediaArtwork};
use windows::core::{w, HSTRING, Interface, PCWSTR};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
};

const IGNORED_APPIDS: &[&str] = &[
    "228980", "431960", "1007", "1070560", "1391110", "1493710", "1628350",
];
const IGNORED_MARKERS: &[&str] = &[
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
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            Some(0),
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            key,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        );
        let _ = RegCloseKey(key);
        if ok.is_err() || len < 2 {
            return None;
        }
        let u16_len = (len as usize / 2).min(buf.len());
        let end = buf[..u16_len]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_len);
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

fn extract_vdf_kv(line: &str) -> Option<(&str, &str)> {
    let s = line.trim();
    let mut it = s.split('"');
    let _ = it.next()?;
    let k = it.next()?;
    let mid = it.next()?;
    if !mid.trim().is_empty() {
        return None;
    }
    let v = it.next()?;
    Some((k, v))
}

fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let mut seen = HashSet::new();
    let mut push_lib = |base: PathBuf| {
        let sa = if base
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("steamapps"))
        {
            base
        } else {
            base.join("steamapps")
        };
        if sa.is_dir() {
            let key = sa.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                libs.push(sa);
            }
        }
    };
    push_lib(root.to_path_buf());

    let vdf = root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(raw) = std::fs::read_to_string(vdf) {
        for line in raw.lines() {
            if let Some((k, v)) = extract_vdf_kv(line) {
                if k.eq_ignore_ascii_case("path") {
                    push_lib(PathBuf::from(v.replace("\\\\", "\\")));
                }
            }
        }
    }
    libs
}

fn parse_localconfig_playtimes(root: &Path) -> HashMap<String, (u32, i64)> {
    let mut out = HashMap::new();
    let userdata = root.join("userdata");
    let Ok(entries) = std::fs::read_dir(userdata) else {
        return out;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let cfg = entry.path().join("config").join("localconfig.vdf");
        let Ok(raw) = std::fs::read_to_string(cfg) else {
            continue;
        };
        let mut stack: Vec<String> = Vec::new();
        let mut pending: Option<String> = None;
        let mut apps_depth: Option<usize> = None;
        let mut cur_app: Option<String> = None;
        let mut cur_pt = 0u32;
        let mut cur_lp = 0i64;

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
                    if k.eq_ignore_ascii_case("playtime") {
                        cur_pt = v.parse().unwrap_or(0);
                    } else if k.eq_ignore_ascii_case("lastplayed") {
                        cur_lp = v.parse().unwrap_or(0);
                    }
                }
            } else if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
                pending = Some(s[1..s.len() - 1].to_string());
            }
        }
    }
    out
}

fn find_steam_cover(root: &Path, appid: &str) -> String {
    let cache = root.join("appcache").join("librarycache");
    if !cache.is_dir() {
        return String::new();
    }
    let priority = [
        "library_600x900_2x.jpg",
        "library_600x900.jpg",
        "library_capsule_2x.jpg",
        "library_capsule.jpg",
        "header.jpg",
    ];
    let app_dir = cache.join(appid);
    if app_dir.is_dir() {
        let mut dirs = vec![app_dir.clone()];
        if let Ok(read) = std::fs::read_dir(&app_dir) {
            for e in read.filter_map(|x| x.ok()) {
                if e.path().is_dir() {
                    dirs.push(e.path());
                }
            }
        }
        for name in priority {
            for d in &dirs {
                let cand = d.join(name);
                if cand.is_file() {
                    return cand.to_string_lossy().into_owned();
                }
            }
        }
    }
    for legacy in [
        format!("{appid}_library_600x900_2x.jpg"),
        format!("{appid}_library_600x900.jpg"),
        format!("{appid}_library_capsule.jpg"),
        format!("{appid}_header.jpg"),
    ] {
        let cand = cache.join(legacy);
        if cand.is_file() {
            return cand.to_string_lossy().into_owned();
        }
    }
    String::new()
}

fn scan_steam_games() -> Vec<GameEntry> {
    let Some(root) = steam_root() else {
        return Vec::new();
    };
    let playtimes = parse_localconfig_playtimes(&root);
    let mut entries = Vec::new();
    let mut seen = HashSet::new();

    for lib in steam_libraries(&root) {
        let Ok(read) = std::fs::read_dir(lib) else {
            continue;
        };
        for item in read.filter_map(|e| e.ok()) {
            let name = item.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(item.path()) else {
                continue;
            };
            let mut appid = String::new();
            let mut title = String::new();
            let mut last_played = 0i64;
            for line in raw.lines() {
                if let Some((k, v)) = extract_vdf_kv(line) {
                    if k.eq_ignore_ascii_case("appid") {
                        appid = v.to_string();
                    } else if k.eq_ignore_ascii_case("name") {
                        title = v.to_string();
                    } else if k.eq_ignore_ascii_case("lastplayed") {
                        last_played = v.parse().unwrap_or(0);
                    }
                }
            }
            if appid.is_empty()
                || title.is_empty()
                || IGNORED_APPIDS.contains(&appid.as_str())
                || IGNORED_MARKERS
                    .iter()
                    .any(|m| title.to_ascii_lowercase().contains(m))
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

fn scan_epic_games() -> Vec<GameEntry> {
    let base = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let dir = base
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in read.filter_map(|e| e.ok()) {
        if item.path().extension().and_then(|s| s.to_str()) != Some("item") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(item.path()) else {
            continue;
        };
        let Some(v) = parse_json(&raw) else {
            continue;
        };
        if v.get("bIsIncompleteInstall")
            .and_then(|x| x.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let app_name = v
            .get("AppName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim();
        let main_app = v
            .get("MainGameAppName")
            .and_then(|x| x.as_str())
            .unwrap_or(app_name)
            .trim();
        let title = v
            .get("DisplayName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim();
        if app_name.is_empty()
            || title.is_empty()
            || app_name != main_app
            || IGNORED_MARKERS
                .iter()
                .any(|m| title.to_ascii_lowercase().contains(m))
            || !seen.insert(app_name.to_string())
        {
            continue;
        }
        let ns = v
            .get("CatalogNamespace")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let item_id = v
            .get("CatalogItemId")
            .and_then(|x| x.as_str())
            .unwrap_or("");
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

/// Scans Steam and Epic Games libraries lazily and returns top entries sorted by recency & playtime.
pub fn scan_installed_games(max_games: usize) -> Vec<GameEntry> {
    let mut all = scan_steam_games();
    all.extend(scan_epic_games());
    all.sort_by(|a, b| {
        b.last_played
            .cmp(&a.last_played)
            .then_with(|| b.playtime_minutes.cmp(&a.playtime_minutes))
            .then_with(|| a.title.cmp(&b.title))
    });
    all.truncate(max_games);
    all
}

/// Decodes a game cover file via WIC into a crisp `124x172` PBGRA bitmap + dominant accent color.
pub fn decode_game_cover_wic(path: &str, id: u64) -> Option<(MediaArtwork, Option<ColorRgba>)> {
    const W: u32 = 124;
    const H: u32 = 172;
    if path.is_empty() || !Path::new(path).is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, W, H, WICBitmapInterpolationModeFant)
            .ok()?;
        let src: IWICBitmapSource = scaler.cast().ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &src,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let stride = W * 4;
        let mut pbgra = vec![0u8; (stride * H) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut pbgra).ok()?;
        let accent = extract_dominant_color(&pbgra);
        Some((
            MediaArtwork {
                id,
                width: W,
                height: H,
                pbgra,
            },
            accent,
        ))
    }
}

pub fn find_playnite_exe(custom_path: &str) -> Option<PathBuf> {
    if !custom_path.trim().is_empty() {
        let p = PathBuf::from(custom_path.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local).join("Playnite");
        for name in ["Playnite.FullscreenApp.exe", "Playnite.DesktopApp.exe"] {
            let cand = base.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn launch_or_focus_playnite(custom_path: &str) -> (bool, String) {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct FindCtx {
        found: Option<HWND>,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return TRUE;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != 0 {
            if let Ok(h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                let ok = unsafe {
                    QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        windows::core::PWSTR(buf.as_mut_ptr()),
                        &mut len,
                    )
                };
                let _ = unsafe { windows::Win32::Foundation::CloseHandle(h) };
                if ok.is_ok() && len > 0 {
                    let s = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
                    if s.contains("playnite.") {
                        let ctx = unsafe { &mut *(lparam.0 as *mut FindCtx) };
                        ctx.found = Some(hwnd);
                        return BOOL(0);
                    }
                }
            }
        }
        TRUE
    }

    let mut ctx = FindCtx { found: None };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut FindCtx) as isize));
        if let Some(hwnd) = ctx.found {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
            return (true, "Playnite enfocado".into());
        }
    }

    let Some(exe) = find_playnite_exe(custom_path) else {
        return (false, "Playnite no encontrado".into());
    };
    let w_exe = HSTRING::from(exe.to_string_lossy().as_ref());
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(w_exe.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
    (true, "Iniciando Playnite…".into())
}

pub fn launch_game(entry: &GameEntry) -> bool {
    if entry.launch_uri.is_empty() {
        return false;
    }
    let w_uri = HSTRING::from(&entry.launch_uri);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(w_uri.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}
