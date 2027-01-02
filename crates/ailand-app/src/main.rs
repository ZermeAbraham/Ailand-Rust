#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs;
use std::path::PathBuf;

use ailand_core::{GameBarTab, HubTab, ThemeId};
use ailand_platform::{
    append_error_log, attach_parent_console, run_context_probe_cli, run_vault_hello_cli,
    show_fatal_error_dialog, IslandApp, RenderBackend, RunOptions,
};

fn parse_report_path(args: &[String]) -> Option<PathBuf> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--report" {
            return iter.next().map(PathBuf::from);
        }
        if let Some(val) = arg.strip_prefix("--report=") {
            return Some(PathBuf::from(val));
        }
    }
    None
}

fn parse_backend(args: &[String]) -> RenderBackend {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let val = if arg == "--backend" {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix("--backend=")
        };
        if let Some(v) = val {
            if v.eq_ignore_ascii_case("hw") || v.eq_ignore_ascii_case("hardware") {
                return RenderBackend::Hardware;
            }
            if v.eq_ignore_ascii_case("warp") {
                return RenderBackend::Warp;
            }
        }
    }
    RenderBackend::Warp
}

fn parse_theme(args: &[String]) -> Option<ThemeId> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let val = if arg == "--theme" {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix("--theme=")
        };
        if let Some(v) = val {
            if v.eq_ignore_ascii_case("aura") || v.eq_ignore_ascii_case("album-aura") {
                return Some(ThemeId::AlbumAura);
            }
            if v.eq_ignore_ascii_case("oled") {
                return Some(ThemeId::OledPure);
            }
            if v.eq_ignore_ascii_case("glass") {
                return Some(ThemeId::LiquidGlass);
            }
        }
    }
    None
}

fn parse_tab(args: &[String]) -> HubTab {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let val = if arg == "--tab" {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix("--tab=")
        };
        if let Some(v) = val {
            if v.eq_ignore_ascii_case("clipboard") || v.eq_ignore_ascii_case("portapapeles") {
                return HubTab::Clipboard;
            }
            if v.eq_ignore_ascii_case("shelf") || v.eq_ignore_ascii_case("estante") {
                return HubTab::Shelf;
            }
            if v.eq_ignore_ascii_case("weather") || v.eq_ignore_ascii_case("clima") {
                return HubTab::Weather;
            }
            if v.eq_ignore_ascii_case("vault") || v.eq_ignore_ascii_case("boveda") {
                return HubTab::Vault;
            }
            if v.eq_ignore_ascii_case("home") || v.eq_ignore_ascii_case("inicio") {
                return HubTab::Home;
            }
        }
    }
    HubTab::Home
}

fn parse_gamebar_tab(args: &[String]) -> GameBarTab {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let val = if arg == "--gamebar-tab" {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix("--gamebar-tab=")
        };
        if let Some(v) = val {
            if v.eq_ignore_ascii_case("games") || v.eq_ignore_ascii_case("juegos") {
                return GameBarTab::Games;
            }
            if v.eq_ignore_ascii_case("discord") {
                return GameBarTab::Discord;
            }
        }
    }
    GameBarTab::Utilities
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        append_error_log("PANIC", &format!("{loc} | {payload}"));
    }));
}

fn main() {
    install_panic_hook();
    let args: Vec<String> = env::args().skip(1).collect();
    // Headless ephemeral helpers: MUST run before attach_parent_console() and single-instance mutex
    // so UIA / WinRT Windows Hello DLLs never stay loaded in the resident process.
    if let Some(pos) = args.iter().position(|a| a == "--probe-context") {
        let hwnd_raw = args
            .get(pos + 1)
            .and_then(|s| s.parse::<isize>().ok())
            .unwrap_or(0);
        let is_browser = args.get(pos + 2).is_some_and(|s| s == "1");
        println!("{}", run_context_probe_cli(hwnd_raw, is_browser));
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--vault-hello") {
        let op = args.get(pos + 1).map(String::as_str).unwrap_or("");
        match run_vault_hello_cli(op) {
            Ok(out) => {
                println!("{out}");
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
        return;
    }
    let is_cli = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--doctor"
                | "--probe-gamepad"
                | "--probe-services"
                | "--smoke-test"
                | "--activity"
                | "--activity-done"
                | "--activity-clear"
        )
    });
    if is_cli {
        attach_parent_console();
    }
    let backend = parse_backend(&args);
    let start_expanded = args.iter().any(|a| a == "--start-expanded");
    let start_theme = parse_theme(&args);
    let start_tab = parse_tab(&args);
    let demo_media = args.iter().any(|a| a == "--demo-media");
    let demo_lyrics = args.iter().any(|a| a == "--demo-lyrics");
    let demo_productivity = args.iter().any(|a| a == "--demo-productivity");
    let open_settings = args.iter().any(|a| a == "--open-settings");
    let open_settings_integrations = args.iter().any(|a| a == "--open-settings-integrations");
    let open_gamebar = args.iter().any(|a| a == "--open-gamebar");
    let gamebar_tab = parse_gamebar_tab(&args);
    let demo_games = args.iter().any(|a| a == "--demo-games");
    let start_peek = args.iter().any(|a| a == "--start-peek");
    let demo_app_launch = args.iter().any(|a| a == "--demo-app-launch");
    let demo_app_launch_spin = args.iter().any(|a| a == "--demo-app-launch-spin");
    let demo_toast = args.iter().any(|a| a == "--demo-toast");
    let hide_weather = args.iter().any(|a| a == "--hide-weather");
    let open_quick_ask = args.iter().any(|a| a == "--open-quick-ask");
    let demo_screenshot_editor = args.iter().any(|a| a == "--demo-screenshot-editor");
    let demo_onboarding = args.iter().any(|a| a == "--demo-onboarding");

    if args.iter().any(|a| a == "--activity-done" || a == "--activity-clear") {
        match ailand_platform::send_live_activity_cli("", None, 1, true) {
            Ok(msg) => println!("{msg}"),
            Err(err) => {
                eprintln!("ACTIVITY_FAIL | {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--activity") {
        let title = args.get(pos + 1).cloned().unwrap_or_default();
        let progress = args
            .get(pos + 2)
            .and_then(|s| s.trim_end_matches('%').parse::<u8>().ok())
            .map(|p| p.min(100));
        let ttl_secs = args
            .iter()
            .position(|a| a == "--ttl")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(if progress == Some(100) { 3 } else { 30 });
        match ailand_platform::send_live_activity_cli(&title, progress, ttl_secs, false) {
            Ok(msg) => println!("{msg}"),
            Err(err) => {
                eprintln!("ACTIVITY_FAIL | {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--doctor") {
        let report_path = parse_report_path(&args);
        let out = IslandApp::run_doctor();
        if let Some(path) = report_path {
            let _ = fs::write(&path, format!("{out}\n"));
        }
        println!("{out}");
        return;
    }

    if args.iter().any(|a| a == "--probe-gamepad") {
        let report_path = parse_report_path(&args);
        let out = IslandApp::run_gamepad_probe();
        if let Some(path) = report_path {
            let _ = fs::write(&path, format!("{out}\n"));
        }
        println!("{out}");
        return;
    }

    if args.iter().any(|a| a == "--probe-services") {
        let report_path = parse_report_path(&args);
        let out = IslandApp::run_services_probe();
        if let Some(path) = report_path {
            let _ = fs::write(&path, format!("{out}\n"));
        }
        println!("{out}");
        return;
    }

    if args.iter().any(|a| a == "--smoke-test") {
        let report_path = parse_report_path(&args);
        let result = IslandApp::run_smoke_test(backend);
        match result {
            Ok(line) => {
                if let Some(path) = report_path {
                    let _ = fs::write(&path, format!("{line}\n"));
                }
                println!("{line}");
            }
            Err(err) => {
                let msg = format!("SMOKE_FAIL | error={err}");
                if let Some(path) = report_path {
                    let _ = fs::write(&path, format!("{msg}\n"));
                }
                eprintln!("{msg}");
                std::process::exit(1);
            }
        }
        return;
    }

    let opts = RunOptions {
        backend,
        start_expanded,
        start_theme,
        start_tab,
        demo_media,
        demo_lyrics,
        demo_productivity,
        open_settings,
        open_settings_integrations,
        open_gamebar,
        gamebar_tab,
        demo_games,
        start_peek,
        demo_app_launch,
        demo_app_launch_spin,
        demo_toast,
        hide_weather,
        open_quick_ask,
        demo_screenshot_editor,
        demo_onboarding,
    };
    if let Err(err) = IslandApp::run(opts) {
        let msg = format!("Ailand Native failed to start: {err}");
        append_error_log("STARTUP_ERROR", &msg);
        eprintln!("{msg}");
        #[cfg(not(debug_assertions))]
        show_fatal_error_dialog(&msg);
        #[cfg(debug_assertions)]
        let _ = show_fatal_error_dialog;
        std::process::exit(1);
    }
}
