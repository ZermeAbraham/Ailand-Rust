//! Foreground process classifier mapping exes/paths to Full or Pulse launch animations.

use crate::theme::ColorRgba;

use super::{AppLaunchKind, AppLaunchSpec};

const IGNORED_EXES: &[&str] = &[
    "ailand.exe", "ailand-guard.exe", "smooth.exe", "dwm.exe", "searchhost.exe",
    "shellexperiencehost.exe", "startmenuexperiencehost.exe", "lockapp.exe",
    "textinputhost.exe", "applicationframehost.exe", "screenclippinghost.exe",
    "snippingtool.exe", "conhost.exe", "svchost.exe", "runtimebroker.exe",
    "smartscreen.exe", "consent.exe", "taskmgr.exe",
];

const FULL_APPS: &[(&str, &str, &str, u32)] = &[
    ("discord.exe", "Discord", "Abriendo voz y chat…", 0x5865F2),
    ("steam.exe", "Steam", "Iniciando biblioteca…", 0x66C0F4),
    ("steamwebhelper.exe", "Steam", "Iniciando biblioteca…", 0x66C0F4),
    ("epicgameslauncher.exe", "Epic Games", "Cargando tienda…", 0x8E92A4),
    ("playnite.fullscreenapp.exe", "Playnite", "Modo consola…", 0x38BDF8),
    ("playnite.desktopapp.exe", "Playnite", "Cargando biblioteca…", 0x38BDF8),
    ("code.exe", "VS Code", "Abriendo editor…", 0x3B82F6),
    ("cursor.exe", "Cursor", "Preparando entorno IA…", 0xA855F7),
    ("devenv.exe", "Visual Studio", "Cargando IDE…", 0x9333EA),
    ("blender.exe", "Blender", "Inicializando escena 3D…", 0xF97316),
    ("obs64.exe", "OBS Studio", "Preparando transmisión…", 0x818CF8),
    ("photoshop.exe", "Photoshop", "Cargando lienzo…", 0x38BDF8),
    ("adobe premiere pro.exe", "Premiere Pro", "Abriendo línea de tiempo…", 0xA78BFA),
    ("resolve.exe", "DaVinci Resolve", "Inicializando motor…", 0xF43F5E),
    ("spotify.exe", "Spotify", "Preparando tu música…", 0x1DB954),
    ("applemusic.exe", "Apple Music", "Abriendo biblioteca…", 0xFA243C),
    ("tidal.exe", "TIDAL", "Audio Hi-Fi listo…", 0x22D3EE),
];

const EMULATOR_APPS: &[(&str, &str, u32)] = &[
    ("pcsx2-qt.exe", "PCSX2", 0x60A5FA),
    ("rpcs3.exe", "RPCS3", 0x818CF8),
    ("shadps4.exe", "shadPS4", 0x38BDF8),
    ("dolphin.exe", "Dolphin", 0x34D399),
    ("cemu.exe", "Cemu", 0x22D3EE),
    ("ryujinx.exe", "Ryujinx", 0xF43F5E),
    ("yuzu.exe", "Yuzu", 0xF97316),
    ("retroarch.exe", "RetroArch", 0xA78BFA),
    ("ppssppwindows64.exe", "PPSSPP", 0x38BDF8),
    ("xenia.exe", "Xenia", 0x4ADE80),
    ("xenia_canary.exe", "Xenia Canary", 0x4ADE80),
];

const PULSE_APPS: &[(&str, &str, u32)] = &[
    ("chrome.exe", "Chrome", 0x60A5FA),
    ("msedge.exe", "Edge", 0x22D3EE),
    ("firefox.exe", "Firefox", 0xF97316),
    ("brave.exe", "Brave", 0xFB923C),
    ("opera.exe", "Opera", 0xF43F5E),
    ("opera_gx.exe", "Opera GX", 0xEC4899),
    ("arc.exe", "Arc", 0xF472B6),
    ("zen.exe", "Zen Browser", 0xC084FC),
    ("windowsterminal.exe", "Terminal", 0x34D399),
    ("notion.exe", "Notion", 0xE2E8F0),
    ("obsidian.exe", "Obsidian", 0xA78BFA),
    ("telegram.exe", "Telegram", 0x38BDF8),
    ("whatsapp.exe", "WhatsApp", 0x22C55E),
    ("slack.exe", "Slack", 0xE879F9),
    ("ms-teams.exe", "Teams", 0x818CF8),
    ("teams.exe", "Teams", 0x818CF8),
    ("winword.exe", "Word", 0x3B82F6),
    ("excel.exe", "Excel", 0x22C55E),
    ("powerpnt.exe", "PowerPoint", 0xF97316),
];

const GAME_DIR_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\ubisoft\",
    r"\ea games\",
    r"\origin games\",
    r"\riot games\",
    r"\battle.net\",
];

pub fn classify_app_launch(exe_name: &str, full_path: &str) -> Option<AppLaunchSpec> {
    let exe_low = exe_name.trim().to_ascii_lowercase();
    if exe_low.is_empty() || IGNORED_EXES.contains(&exe_low.as_str()) {
        return None;
    }
    let path_low = full_path.to_ascii_lowercase();

    for &(k, name, sub, hex) in FULL_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: sub.into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Full,
                duration_sec: 2.4,
                icon: None,
            });
        }
    }
    for &(k, name, hex) in EMULATOR_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: "Iniciando emulador…".into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Full,
                duration_sec: 2.45,
                icon: None,
            });
        }
    }
    if GAME_DIR_MARKERS.iter().any(|m| path_low.contains(m))
        && !exe_low.contains("crash")
        && !exe_low.contains("unins")
        && !exe_low.contains("setup")
        && !exe_low.contains("launcher")
        && !exe_low.contains("helper")
    {
        let stem = exe_name
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .replace(['_', '-'], " ");
        let display = if stem.is_empty() { "Juego".into() } else { stem };
        return Some(AppLaunchSpec {
            display_name: display,
            subtitle: "Iniciando juego…".into(),
            accent: ColorRgba::from_hex(0x818CF8, 1.0),
            kind: AppLaunchKind::Full,
            duration_sec: 2.5,
            icon: None,
        });
    }
    for &(k, name, hex) in PULSE_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: "Abriendo…".into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Pulse,
                duration_sec: 1.3,
                icon: None,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_full_pulse_games_and_ignores_system() {
        let vs = classify_app_launch("Code.exe", r"C:\Users\me\Code.exe").expect("vscode");
        assert_eq!(vs.kind, AppLaunchKind::Full);
        assert_eq!(vs.display_name, "VS Code");
        let game = classify_app_launch(
            "Hades2.exe",
            r"C:\Program Files (x86)\Steam\steamapps\common\Hades II\Hades2.exe",
        )
        .expect("steam game");
        assert_eq!(game.kind, AppLaunchKind::Full);
        assert_eq!(classify_app_launch("chrome.exe", r"C:\chrome.exe").unwrap().kind, AppLaunchKind::Pulse);
        assert!(classify_app_launch("ailand.exe", r"C:\ailand.exe").is_none());
    }
}
