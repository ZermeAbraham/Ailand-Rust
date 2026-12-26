#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs;
use std::path::PathBuf;

use ailand_core::{HubTab, ThemeId};
use ailand_platform::{IslandApp, RenderBackend, RunOptions};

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

fn parse_theme(args: &[String]) -> ThemeId {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let val = if arg == "--theme" {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix("--theme=")
        };
        if let Some(v) = val {
            if v.eq_ignore_ascii_case("aura") || v.eq_ignore_ascii_case("album-aura") {
                return ThemeId::AlbumAura;
            }
            if v.eq_ignore_ascii_case("oled") {
                return ThemeId::OledPure;
            }
            if v.eq_ignore_ascii_case("glass") {
                return ThemeId::LiquidGlass;
            }
        }
    }
    ThemeId::LiquidGlass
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
            if v.eq_ignore_ascii_case("home") || v.eq_ignore_ascii_case("inicio") {
                return HubTab::Home;
            }
        }
    }
    HubTab::Home
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let backend = parse_backend(&args);
    let start_expanded = args.iter().any(|a| a == "--start-expanded");
    let start_theme = parse_theme(&args);
    let start_tab = parse_tab(&args);
    let demo_media = args.iter().any(|a| a == "--demo-media");
    let demo_productivity = args.iter().any(|a| a == "--demo-productivity");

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
        demo_productivity,
    };
    if let Err(err) = IslandApp::run(opts) {
        eprintln!("Ailand Native failed to start: {err}");
        std::process::exit(1);
    }
}
