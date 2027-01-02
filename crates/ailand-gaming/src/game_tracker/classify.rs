//! Pure, unit-testable foreground window classifier for `GameTracker`.

use super::ForegroundKind;

pub(super) const DESKTOP_CLASSES: &[&str] = &["progman", "workerw"];

const TRANSIENT_SHELL_CLASSES: &[&str] = &[
    "shell_traywnd",
    "shell_secondarytraywnd",
    "notifyiconoverflowwindow",
    "toplevelwindowforoverflowxamlisland",
    "xaml_windowedpopupclass",
    "windows.ui.core.corewindow",
    "foregroundstaging",
    "multitaskingviewframe",
    "tasklistthumbnailwnd",
];

const KNOWN_EMULATORS: &[(&str, &str)] = &[
    ("pcsx2-qt.exe", "PCSX2"),
    ("rpcs3.exe", "RPCS3"),
    ("shadps4.exe", "shadPS4"),
    ("dolphin.exe", "Dolphin"),
    ("cemu.exe", "Cemu"),
    ("ryujinx.exe", "Ryujinx"),
    ("yuzu.exe", "Yuzu"),
    ("retroarch.exe", "RetroArch"),
    ("duckstation-qt-x64-releaseltcg.exe", "DuckStation"),
    ("ppssppwindows64.exe", "PPSSPP"),
    ("xenia.exe", "Xenia"),
    ("xenia_canary.exe", "Xenia Canary"),
    ("vita3k.exe", "Vita3K"),
];

const TOP_TAB_BROWSER_EXES: &[&str] = &[
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "opera_gx.exe",
    "vivaldi.exe", "arc.exe", "zen.exe", "librewolf.exe", "waterfox.exe", "thorium.exe",
    "floorp.exe", "windowsterminal.exe",
];

const TRANSIENT_SHELL_EXES: &[&str] = &[
    "searchhost.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe",
    "textinputhost.exe", "screenclippinghost.exe", "snippingtool.exe",
];

const DESKTOP_SHELL_EXES: &[&str] = &[
    "smooth.exe", "wallpaper32.exe", "wallpaper64.exe", "rainmeter.exe", "yasb.exe",
    "zebar.exe", "komorebi.exe", "glazewm.exe", "windhawk.exe", "translucenttb.exe",
    "seelen-ui.exe", "nexus.exe", "nexus-ultimate.exe", "powertoys.exe",
    "powertoys.fancyzones.exe", "startallbackcfg.exe", "explorerpatcher.exe",
];

const NON_GAME_APP_EXES: &[&str] = &[
    "explorer.exe", "dwm.exe", "searchhost.exe", "shellexperiencehost.exe",
    "startmenuexperiencehost.exe", "applicationframehost.exe", "lockapp.exe",
    "textinputhost.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe",
    "opera.exe", "opera_gx.exe", "vivaldi.exe", "arc.exe", "zen.exe",
    "librewolf.exe", "waterfox.exe", "thorium.exe", "floorp.exe",
    "code.exe", "cursor.exe", "devenv.exe", "windowsterminal.exe",
    "powershell.exe", "pwsh.exe", "cmd.exe", "vlc.exe", "mpv.exe",
    "spotify.exe", "applemusic.exe", "tidal.exe", "youtube music.exe",
    "ytm-rs.exe", "youtube-music.exe", "youtubemusic.exe", "cider.exe",
    "foobar2000.exe", "musicbee.exe", "discord.exe", "slack.exe", "teams.exe",
    "ms-teams.exe", "telegram.exe", "whatsapp.exe", "obs64.exe", "notion.exe",
    "obsidian.exe", "winword.exe", "excel.exe", "powerpnt.exe", "photoshop.exe",
    "blender.exe", "unrealeditor.exe", "unity.exe", "aseprite.exe", "losslessscaling.exe",
    "krita.exe",
];

const GAME_DIR_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\gog games\",
    r"\ubisoft\",
    r"\ea games\",
    r"\origin games\",
    r"\riot games\",
];

const IGNORED_GAME_DIR_EXES: &[&str] = &[
    "playnite.desktopapp.exe", "playnite.fullscreenapp.exe", "crashpad_handler.exe",
    "crashreporter.exe", "unitycrashhandler64.exe", "unitycrashhandler32.exe",
    "easyanticheat.exe", "easyanticheat_eos.exe", "battleye.exe", "beservice.exe",
    "vcredist_x64.exe", "vcredist_x86.exe", "dxsetup.exe", "setup.exe",
    "unins000.exe", "updater.exe", "launcher.exe",
    "riotclientux.exe", "riotclientuxrender.exe", "riotclientservices.exe",
    "riotclientcrashhandler.exe", "battle.net.exe", "battle.net launcher.exe",
    "blizzardbrowser.exe", "epicgameslauncher.exe", "epicwebhelper.exe",
    "eadesktop.exe", "ealauncher.exe", "upc.exe", "ubisoftconnect.exe",
    "galaxyclient.exe", "steam.exe", "steamwebhelper.exe",
];

const GAME_ENGINE_CLASSES: &[&str] = &[
    "unrealwindow", "unitywndclass", "sdl_app", "glfw30", "grcwindow", "rage",
    "valve001", "tankwindowclass", "gxwindowclass", "w2viewportclass", "cryengine",
    "frostbite", "direct3dwindowclass", "launchunrealuwindowsclient", "lwjgl",
    "respawn001", "snowdrop",
];

pub(super) fn classify_window_meta(
    class_name: &str,
    exe_path: &str,
    is_zoomed: bool,
    fullscreen: bool,
    covers_top_edge: bool,
    d3d_fullscreen: bool,
) -> Option<ForegroundKind> {
    let cls = class_name.to_ascii_lowercase();
    if DESKTOP_CLASSES.contains(&cls.as_str()) {
        return Some(ForegroundKind::Normal);
    }
    if TRANSIENT_SHELL_CLASSES.contains(&cls.as_str()) {
        return None;
    }
    let low = exe_path.to_ascii_lowercase();
    let exe_name = low.rsplit('\\').next().unwrap_or(&low);
    if TRANSIENT_SHELL_EXES.contains(&exe_name) {
        return None;
    }
    if DESKTOP_SHELL_EXES.contains(&exe_name) {
        return Some(ForegroundKind::Normal);
    }
    for (emu_exe, label) in KNOWN_EMULATORS {
        if exe_name == *emu_exe {
            return Some(ForegroundKind::Game((*label).to_string()));
        }
    }
    let is_ignored_helper = IGNORED_GAME_DIR_EXES.contains(&exe_name)
        || exe_name.contains("crashpad")
        || exe_name.contains("crashreport")
        || exe_name.contains("anticheat")
        || exe_name.contains("vcredist");
    if is_ignored_helper {
        return Some(ForegroundKind::Normal);
    }
    let is_non_game = NON_GAME_APP_EXES.contains(&exe_name);
    let in_game_dir = !is_non_game
        && !low.contains(r"\riot games\riot client\")
        && GAME_DIR_MARKERS.iter().any(|m| low.contains(m));
    let is_shipping_game = !is_non_game && exe_name.ends_with("-win64-shipping.exe");
    let is_game_engine_cls = !is_non_game && GAME_ENGINE_CLASSES.contains(&cls.as_str());
    if in_game_dir
        || is_shipping_game
        || (fullscreen && !is_non_game && (d3d_fullscreen || is_game_engine_cls))
    {
        let stem = exe_path
            .rsplit('\\')
            .next()
            .unwrap_or("Juego")
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE");
        return Some(ForegroundKind::Game(stem.to_string()));
    }
    if TOP_TAB_BROWSER_EXES.contains(&exe_name) && (is_zoomed || covers_top_edge) {
        return Some(ForegroundKind::TopEdgePeek);
    }
    if fullscreen && exe_name != "explorer.exe" {
        return Some(ForegroundKind::TopEdgePeek);
    }
    Some(ForegroundKind::Normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_hides_for_desktop_explorer_or_third_party_shells() {
        assert_eq!(classify_window_meta("Progman", r"C:\Windows\explorer.exe", false, true, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("WorkerW", r"C:\Windows\explorer.exe", false, true, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("CabinetWClass", r"C:\Windows\explorer.exe", true, true, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("SmoothShell", r"C:\Apps\Smooth\smooth.exe", false, true, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("Shell_TrayWnd", r"C:\Windows\explorer.exe", false, false, false, false), None);
    }

    #[test]
    fn classifies_browsers_media_games_and_filters_playnite_and_crash_handlers() {
        assert_eq!(classify_window_meta("Chrome_WidgetWin_1", r"C:\chrome.exe", true, false, true, false), Some(ForegroundKind::TopEdgePeek));
        assert_eq!(classify_window_meta("Qt6QWindowIcon", r"C:\Emus\pcsx2-qt.exe", false, false, false, false), Some(ForegroundKind::Game("PCSX2".into())));
        assert_eq!(classify_window_meta("UnityWndClass", r"D:\steamapps\common\Game\hollow.exe", false, true, true, false), Some(ForegroundKind::Game("hollow".into())));
        assert_eq!(classify_window_meta("AppWin", r"C:\Apps\Viewer\viewer.exe", false, true, true, false), Some(ForegroundKind::TopEdgePeek));
        assert_eq!(classify_window_meta("HwndWrapper", r"C:\Playnite\Playnite.DesktopApp.exe", true, false, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("CrashWin", r"D:\steamapps\common\Game\crashpad_handler.exe", false, true, true, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("Chrome_WidgetWin_1", r"C:\Riot Games\Riot Client\RiotClientUx.exe", false, false, false, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("Qt5QWindowIcon", r"C:\Program Files (x86)\Battle.net\Battle.net.exe", false, false, false, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("GHOST_WindowClass", r"D:\steamapps\common\Blender\blender.exe", false, true, true, false), Some(ForegroundKind::TopEdgePeek));
        assert_eq!(classify_window_meta("Window Class", r"C:\Users\u\AppData\Local\Programs\ytm-rs\ytm-rs.exe", false, false, false, false), Some(ForegroundKind::Normal));
        assert_eq!(classify_window_meta("Valve001", r"D:\Games\cs2.exe", false, true, true, false), Some(ForegroundKind::Game("cs2".into())));
    }
}
