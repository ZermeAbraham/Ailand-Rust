//! Level-A on-demand contextual matching (browsers by URL/domain, apps/launchers by exe/name)
//! and deterministic ranking with exact matches strictly first.

use crate::item::VaultItem;

/// Kind of input control focused when the Vault was invoked (on-demand UIAutomation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FocusedFieldKind {
    #[default]
    Unknown,
    Username,
    Password,
}

/// Snapshot of the previously active window captured once when invoking the Vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveContext {
    pub hwnd: isize,
    pub exe_name: String,
    pub window_title: String,
    pub browser_url: Option<String>,
    pub extracted_domain: Option<String>,
    pub is_browser: bool,
    pub focused_field: FocusedFieldKind,
    pub has_password_field: bool,
}

impl ActiveContext {
    pub fn short_label(&self) -> String {
        if let Some(ref d) = self.extracted_domain {
            return d.clone();
        }
        if !self.exe_name.is_empty() {
            return self.exe_name.clone();
        }
        self.window_title.chars().take(24).collect()
    }
}

/// Checks whether a process executable name belongs to a supported desktop browser.
pub fn is_browser_exe(exe_name: &str) -> bool {
    let stem = exe_stem(exe_name);
    matches!(
        stem.as_str(),
        "chrome"
            | "msedge"
            | "brave"
            | "firefox"
            | "opera"
            | "opera_gx"
            | "vivaldi"
            | "arc"
            | "zen"
            | "chromium"
            | "waterfox"
            | "librewolf"
            | "floorp"
            | "thorium"
    )
}

fn exe_stem(exe_name: &str) -> String {
    let base = exe_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe_name)
        .trim()
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// Maps well-known desktop apps and game launchers to canonical service domains/names.
pub fn known_app_domains(exe_name: &str) -> &'static [&'static str] {
    match exe_stem(exe_name).as_str() {
        "steam" | "steamwebhelper" => &["steampowered.com", "steamcommunity.com", "steam"],
        "epicgameslauncher" => &["epicgames.com", "unrealengine.com", "epic games"],
        "discord" | "discordcanary" | "discordptb" => &["discord.com", "discordapp.com", "discord"],
        "riotclientservices" | "riotclientux" | "valorant" | "valorant-win64-shipping" | "leagueclient" | "leagueclientux" => {
            &["riotgames.com", "playvalorant.com", "leagueoflegends.com", "riot"]
        }
        "battle.net" | "agent" => &["battle.net", "blizzard.com", "blizzard"],
        "eadesktop" | "ealauncher" | "origin" => &["ea.com", "origin.com", "electronic arts"],
        "upc" | "ubisoftconnect" => &["ubisoft.com", "ubi.com", "ubisoft"],
        "galaxyclient" => &["gog.com", "gog"],
        "playnite.desktopapp" | "playnite.fullscreenapp" => &["playnite"],
        "spotify" => &["spotify.com", "spotify"],
        "slack" => &["slack.com", "slack"],
        "telegram" => &["telegram.org", "telegram"],
        "whatsapp" => &["whatsapp.com", "whatsapp"],
        "obs64" | "twitch" => &["twitch.tv", "twitch"],
        "code" => &["github.com", "vscode.dev"],
        "plutonium" | "plutonium-launcher-win32" | "plutonium-bootstrapper-win32" | "plutonium_launcher" => {
            &["plutonium.pw", "plutonium"]
        }
        "prismlauncher" => &["prismlauncher.org", "minecraft.net", "prism"],
        "modrinth" | "modrinth app" => &["modrinth.com", "modrinth"],
        "parsec" | "parsecd" => &["parsec.app", "parsec"],
        "rockstarlauncher" | "launcherpatcher" => &["rockstargames.com", "rockstar"],
        "minecraftlauncher" => &["minecraft.net", "microsoft.com", "minecraft"],
        _ => &[],
    }
}

const APP_NOISE_TOKENS: &[&str] = &[
    "exe", "win32", "win64", "x64", "x86", "amd64", "arm64", "launcher", "bootstrapper",
    "client", "desktop", "app", "helper", "updater", "service", "services", "shipping", "game",
    "setup", "bin", "ui", "ux", "cef", "webview", "electron", "login", "sign", "signin",
    "window", "beta", "release",
];

fn app_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|part| {
            let low = part.to_ascii_lowercase();
            (low.len() >= 4 && !APP_NOISE_TOKENS.contains(&low.as_str())).then_some(low)
        })
        .collect()
}

fn has_whole_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn item_uri_primary_labels(item: &VaultItem) -> Vec<String> {
    let mut out = Vec::new();
    for u in &item.uris {
        if u.match_mode == Some(5) {
            continue;
        }
        if let Some(dom) = extract_registrable_domain(&u.uri) {
            if let Some(first) = dom.split('.').next() {
                if first.len() >= 3 {
                    out.push(first.to_ascii_lowercase());
                }
            }
        }
    }
    out
}

/// Extracts the normalized lowercase host (without scheme, credentials, port, or path).
pub fn extract_host(url_or_host: &str) -> Option<String> {
    let mut s = url_or_host.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((_scheme, rest)) = s.split_once("://") {
        s = rest;
    } else if s.to_ascii_lowercase().starts_with("androidapp://")
        || s.to_ascii_lowercase().starts_with("mailto:")
    {
        return None;
    }
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().map(|h| format!("{h}]"))?
    } else {
        host_port.split(':').next().unwrap_or("").to_string()
    };
    let clean = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean.contains(' ') {
        return None;
    }
    if clean == "localhost" || clean.contains('.') || clean.starts_with('[') {
        Some(clean)
    } else {
        None
    }
}

const COMPOUND_PUBLIC_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "gov.uk", "ac.uk",
    "com.mx", "org.mx", "edu.mx", "gob.mx",
    "com.br", "org.br", "gov.br",
    "com.ar", "org.ar", "com.co", "com.cl", "com.pe",
    "co.jp", "ne.jp", "or.jp",
    "com.au", "net.au", "org.au",
    "co.nz", "co.in", "co.za", "com.es", "com.cn", "com.tw",
];

/// Extracts a registrable base domain (e.g. `login.github.com` -> `github.com`,
/// `www.bbc.co.uk` -> `bbc.co.uk`). Handles `localhost` and IP literals directly.
pub fn extract_registrable_domain(url_or_host: &str) -> Option<String> {
    let host = extract_host(url_or_host)?;
    if host == "localhost" || host.starts_with('[') {
        return Some(host);
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Some(host);
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return Some(host);
    }
    let last2 = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    if COMPOUND_PUBLIC_SUFFIXES.contains(&last2.as_str()) && labels.len() >= 3 {
        Some(format!(
            "{}.{last2}",
            labels[labels.len() - 3]
        ))
    } else {
        Some(last2)
    }
}

fn uri_match_score(uri: &str, match_mode: Option<u8>, target_url: &str, target_host: &str, target_dom: &str) -> u32 {
    let mode = match_mode.unwrap_or(0); // Default Bitwarden = Domain (0)
    if mode == 5 {
        return 0; // Never
    }
    let uri_l = uri.trim().to_ascii_lowercase();
    let t_url_l = target_url.trim().to_ascii_lowercase();
    match mode {
        3 => {
            // Exact
            if !t_url_l.is_empty() && uri_l == t_url_l {
                1000
            } else {
                0
            }
        }
        2 => {
            // StartsWith
            if !t_url_l.is_empty() && t_url_l.starts_with(&uri_l) {
                920
            } else {
                0
            }
        }
        1 => {
            // Host
            let Some(uh) = extract_host(&uri_l) else { return 0 };
            if !target_host.is_empty() && uh == target_host {
                950
            } else {
                0
            }
        }
        _ => {
            // Domain (0) or fallback for Regex (4)
            let Some(uh) = extract_host(&uri_l) else { return 0 };
            if !target_host.is_empty() && uh == target_host {
                return 960;
            }
            let Some(ud) = extract_registrable_domain(&uh) else { return 0 };
            if !target_dom.is_empty() && ud == target_dom {
                860
            } else {
                0
            }
        }
    }
}

fn context_score(item: &VaultItem, ctx: &ActiveContext) -> (u32, bool) {
    let name_l = item.name.to_ascii_lowercase();
    let mut best = 0u32;

    if let Some(ref url) = ctx.browser_url {
        let t_host = extract_host(url).unwrap_or_default();
        let t_dom = ctx
            .extracted_domain
            .clone()
            .or_else(|| extract_registrable_domain(url))
            .unwrap_or_default();
        for u in &item.uris {
            best = best.max(uri_match_score(&u.uri, u.match_mode, url, &t_host, &t_dom));
        }
        if best == 0 && !t_dom.is_empty() {
            let label = t_dom.split('.').next().unwrap_or("");
            if label.len() >= 3 && name_l.contains(label) {
                best = best.max(620);
            }
        }
    } else if let Some(ref dom) = ctx.extracted_domain {
        for u in &item.uris {
            best = best.max(uri_match_score(&u.uri, u.match_mode, dom, dom, dom));
        }
    }

    if !ctx.exe_name.is_empty() {
        let known = known_app_domains(&ctx.exe_name);
        if !known.is_empty() {
            for u in &item.uris {
                if u.match_mode == Some(5) {
                    continue;
                }
                if let Some(ud) = extract_registrable_domain(&u.uri) {
                    if known.iter().any(|k| *k == ud) {
                        best = best.max(940);
                    }
                }
            }
            if best < 800 {
                for k in known {
                    if !k.contains('.') && k.len() >= 3 && name_l.contains(k) {
                        best = best.max(850);
                    }
                }
            }
        }
        let stem = exe_stem(&ctx.exe_name);
        if !ctx.is_browser {
            let uri_labels = item_uri_primary_labels(item);
            if best < 920
                && stem.len() >= 3
                && (name_l == stem || uri_labels.iter().any(|l| l == &stem))
            {
                best = best.max(920);
            }
            for tok in app_tokens(&stem) {
                if uri_labels.iter().any(|l| l == &tok) {
                    best = best.max(910);
                } else if name_l == tok || has_whole_word(&name_l, &tok) {
                    best = best.max(860);
                }
            }
            if best < 800 && !ctx.window_title.is_empty() {
                for tok in app_tokens(&ctx.window_title) {
                    if uri_labels.iter().any(|l| l == &tok) {
                        best = best.max(850);
                    } else if (name_l.len() >= 4 && name_l == tok) || has_whole_word(&name_l, &tok) {
                        best = best.max(830);
                    }
                }
            }
        }
    }

    if best == 0 && !ctx.window_title.is_empty() {
        let title_l = ctx.window_title.to_ascii_lowercase();
        if name_l.len() >= 3 && title_l.contains(&name_l) {
            best = 520;
        }
    }

    (best, best >= 800)
}

fn query_score(item: &VaultItem, q: &str) -> u32 {
    if q.is_empty() {
        return 1;
    }
    let name_l = item.name.to_ascii_lowercase();
    let user_l = item.username.expose().to_ascii_lowercase();
    if name_l == q {
        return 500;
    }
    if name_l.starts_with(q) {
        return 350;
    }
    if name_l.contains(q) {
        return 260;
    }
    if user_l.contains(q) {
        return 180;
    }
    if item.uris.iter().any(|u| u.uri.to_ascii_lowercase().contains(q)) {
        return 160;
    }
    match ailand_core::fuzzy_match_score(q, &item.name) {
        Some(sc) if sc > 0 => sc.min(150) as u32,
        _ => 0,
    }
}

/// Ranks vault items returning `(item_index, score, is_exact_match)` with exact context matches first.
pub fn rank_items(
    items: &[VaultItem],
    ctx: Option<&ActiveContext>,
    query: &str,
) -> Vec<(usize, u32, bool)> {
    let q = query.trim().to_ascii_lowercase();
    let mut ranked = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let q_sc = query_score(item, &q);
        if !q.is_empty() && q_sc == 0 {
            continue;
        }
        let (c_sc, exact) = ctx.map(|c| context_score(item, c)).unwrap_or((0, false));
        let fav_bonus = if item.favorite { 25 } else { 0 };
        let total = if q.is_empty() {
            c_sc + fav_bonus
        } else {
            q_sc + c_sc / 2 + fav_bonus
        };
        ranked.push((idx, total, exact));
    }
    ranked.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| items[a.0].name.to_ascii_lowercase().cmp(&items[b.0].name.to_ascii_lowercase()))
    });
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{VaultItemKind, VaultUri};
    use crate::secret::SecretString;

    fn make_item(name: &str, user: &str, uri: &str, match_mode: Option<u8>, fav: bool) -> VaultItem {
        VaultItem {
            id: name.into(),
            folder_id: None,
            kind: VaultItemKind::Login,
            name: name.into(),
            favorite: fav,
            revision_date: String::new(),
            username: SecretString::from_str_copy(user),
            password: SecretString::from_str_copy("pw"),
            totp_seed: None,
            notes: SecretString::empty(),
            uris: if uri.is_empty() {
                Vec::new()
            } else {
                vec![VaultUri { uri: uri.into(), match_mode }]
            },
        }
    }

    #[test]
    fn extracts_hosts_and_registrable_domains() {
        assert_eq!(extract_registrable_domain("https://login.github.com:443/session?a=1").as_deref(), Some("github.com"));
        assert_eq!(extract_registrable_domain("https://www.bbc.co.uk/news").as_deref(), Some("bbc.co.uk"));
        assert_eq!(extract_registrable_domain("https://portal.sat.gob.mx/app").as_deref(), Some("sat.gob.mx"));
        assert_eq!(extract_registrable_domain("http://localhost:8080/vault").as_deref(), Some("localhost"));
        assert_eq!(extract_registrable_domain("http://192.168.1.10:8080").as_deref(), Some("192.168.1.10"));
        assert!(is_browser_exe("msedge.exe"));
        assert!(is_browser_exe("Zen.exe"));
        assert!(!is_browser_exe("steam.exe"));
    }

    #[test]
    fn ranks_exact_browser_and_launcher_matches_first_and_respects_never() {
        let items = vec![
            make_item("Alpha Bank", "u1", "https://bank.example", None, true),
            make_item("GitHub Never", "u2", "https://github.com/login", Some(5), false),
            make_item("GitHub Main", "me@gh", "https://github.com", None, false),
            make_item("Steam Alt", "gamer", "https://store.steampowered.com", None, false),
            make_item("Discord Work", "d@x", "https://discord.com/app", None, false),
        ];

        let browser_ctx = ActiveContext {
            hwnd: 1,
            exe_name: "chrome.exe".into(),
            window_title: "Sign in to GitHub".into(),
            browser_url: Some("https://github.com/login".into()),
            extracted_domain: Some("github.com".into()),
            is_browser: true,
            focused_field: FocusedFieldKind::Unknown,
            has_password_field: false,
        };
        let ranked = rank_items(&items, Some(&browser_ctx), "");
        assert_eq!(items[ranked[0].0].name, "GitHub Main");
        assert!(ranked[0].2);
        // Never match mode item must NOT be marked exact.
        let never_entry = ranked.iter().find(|r| items[r.0].name == "GitHub Never").unwrap();
        assert!(!never_entry.2);

        let steam_ctx = ActiveContext {
            hwnd: 2,
            exe_name: "steam.exe".into(),
            window_title: "Steam".into(),
            browser_url: None,
            extracted_domain: None,
            is_browser: false,
            focused_field: FocusedFieldKind::Unknown,
            has_password_field: false,
        };
        let ranked_steam = rank_items(&items, Some(&steam_ctx), "");
        assert_eq!(items[ranked_steam[0].0].name, "Steam Alt");
        assert!(ranked_steam[0].2);

        let discord_ctx = ActiveContext {
            hwnd: 3,
            exe_name: "Discord.exe".into(),
            window_title: "Discord".into(),
            browser_url: None,
            extracted_domain: None,
            is_browser: false,
            focused_field: FocusedFieldKind::Unknown,
            has_password_field: false,
        };
        let ranked_dc = rank_items(&items, Some(&discord_ctx), "");
        assert_eq!(items[ranked_dc[0].0].name, "Discord Work");
        assert!(ranked_dc[0].2);
    }

    #[test]
    fn matches_plutonium_and_generic_desktop_launchers_without_noise_fps() {
        let items = vec![
            make_item("Plutonium Forum", "gamer", "https://forum.plutonium.pw", None, false),
            make_item("MyGame", "player", "https://mygame.io/login", None, false),
            make_item("Epic Launcher", "e@x", "https://launcher.epic.example", None, false),
        ];

        let pluto_ctx = ActiveContext {
            hwnd: 10,
            exe_name: "plutonium-launcher-win32.exe".into(),
            window_title: "Plutonium".into(),
            is_browser: false,
            ..Default::default()
        };
        let ranked_pluto = rank_items(&items, Some(&pluto_ctx), "");
        assert_eq!(items[ranked_pluto[0].0].name, "Plutonium Forum");
        assert!(ranked_pluto[0].2);

        let custom_ctx = ActiveContext {
            hwnd: 11,
            exe_name: "custom-mygame-launcher-win64.exe".into(),
            window_title: "Login".into(),
            is_browser: false,
            ..Default::default()
        };
        let ranked_custom = rank_items(&items, Some(&custom_ctx), "");
        assert_eq!(items[ranked_custom[0].0].name, "MyGame");
        assert!(ranked_custom[0].2);

        // Noise tokens like "launcher" / "win32" must never produce false-positive exact matches.
        let noise_ctx = ActiveContext {
            hwnd: 12,
            exe_name: "some-launcher-win32.exe".into(),
            window_title: "App Window".into(),
            is_browser: false,
            ..Default::default()
        };
        let ranked_noise = rank_items(&items, Some(&noise_ctx), "");
        assert!(!ranked_noise.iter().any(|r| r.2));
    }
}
