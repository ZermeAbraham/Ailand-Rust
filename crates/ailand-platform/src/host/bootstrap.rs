//! Top-level `IslandApp` bootstrap, launch flags (`RunOptions`), and Win32 message loop.

use ailand_core::{
    compute_stage_bounds_for_mode, AppLaunchKind, AppLaunchSpec, ColorRgba, GameBarTab, HubTab,
    IslandState, StageMode, ThemeId,
};
use ailand_gaming::GamepadInput;
use ailand_render::RenderBackend;
use windows::core::Result;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA,
    MSG, SW_SHOWNOACTIVATE,
};

use crate::dnd::OleGuard;
use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::services::register_device_notifications;
use crate::tray::TrayIcon;

use super::wndproc::create_island_hwnd;
use super::{smoke, AppState};

/// Optional launch configuration for `IslandApp::run`.
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    pub backend: RenderBackend,
    pub start_expanded: bool,
    pub start_theme: Option<ThemeId>,
    pub start_tab: HubTab,
    pub demo_media: bool,
    pub demo_productivity: bool,
    pub open_settings: bool,
    pub open_settings_integrations: bool,
    pub open_gamebar: bool,
    pub gamebar_tab: GameBarTab,
    pub demo_games: bool,
    pub start_peek: bool,
    pub demo_app_launch: bool,
    pub demo_app_launch_spin: bool,
    pub demo_toast: bool,
    pub hide_weather: bool,
    pub open_quick_ask: bool,
    pub demo_screenshot_editor: bool,
    pub demo_onboarding: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            backend: RenderBackend::Warp,
            start_expanded: false,
            start_theme: None,
            start_tab: HubTab::Home,
            demo_media: false,
            demo_productivity: false,
            open_settings: false,
            open_settings_integrations: false,
            open_gamebar: false,
            gamebar_tab: GameBarTab::Utilities,
            demo_games: false,
            start_peek: false,
            demo_app_launch: false,
            demo_app_launch_spin: false,
            demo_toast: false,
            hide_weather: false,
            open_quick_ask: false,
            demo_screenshot_editor: false,
            demo_onboarding: false,
        }
    }
}

/// Top-level native Ailand host runner.
pub struct IslandApp;

impl IslandApp {
    pub fn run(opts: RunOptions) -> Result<()> {
        enable_per_monitor_dpi();
        let _ole = OleGuard::init()?;
        let metrics = primary_monitor_metrics();
        let mode = if opts.start_expanded {
            StageMode::FullStage
        } else if opts.start_peek {
            StageMode::TightPeek
        } else if opts.demo_media {
            StageMode::TightCompactMedia
        } else {
            StageMode::TightCompact
        };
        let (x, y, w, h) = compute_stage_bounds_for_mode(mode, metrics.screen, metrics.scale, 0.0);
        let hwnd = create_island_hwnd(x, y, w, h)?;

        let mut state = Box::new(AppState::new(
            hwnd,
            metrics.screen,
            metrics.dpi,
            metrics.scale,
            opts.backend,
            opts.start_expanded,
            opts.start_theme.unwrap_or(ThemeId::LiquidGlass),
            opts.start_tab,
        )?);
        state.demo_games = opts.demo_games;
        let state_ptr: *mut AppState = &mut *state;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

        let _tray = TrayIcon::add(hwnd);
        if opts.demo_productivity {
            state.demo_mode = true;
            smoke::populate_synthetic_productivity(&mut state.model);
            if let Some(t) = opts.start_theme {
                state.model.settings.theme = t;
                state.model.theme = t;
            }
        } else {
            state.load_persisted_state(opts.start_theme);
        }
        if opts.hide_weather {
            state.model.settings.mod_weather = false;
            if state.model.active_tab == HubTab::Weather {
                state.model.active_tab = HubTab::Home;
            }
        }
        if opts.demo_media {
            let snap = smoke::synthetic_media_snapshot();
            if state.model.state == IslandState::Compact {
                state.ensure_stage_mode(StageMode::TightCompactMedia);
            }
            state.model.apply_media_snapshot(snap);
            state.sync_compact_media_width();
            for _ in 0..90 {
                if !state.model.step(1.0 / 60.0) {
                    break;
                }
            }
            for _ in 0..20 {
                state.model.update_audio_aura(0.033);
            }
        } else {
            state.start_media_service();
        }
        if !opts.demo_productivity {
            state.enable_productivity_hooks();
            state.dev_notify_handle = register_device_notifications(hwnd);
            state.start_gaming_monitors();
            state.start_phase_c_services();
        }
        state.register_hotkeys();
        if opts.start_peek {
            state.model.manual_peek = true;
            state.model.snap_to_state(IslandState::Peek);
            state.force_stage_geometry(StageMode::TightPeek);
        }
        state.trim_idle_resources();
        state.refresh_telemetry();
        let _ = state.render.render(&state.model, true);
        state.render.trim_idle();
        state.schedule_minute_timer();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if opts.open_settings_integrations {
            state.open_settings_section(ailand_core::SettingsSection::Integrations);
        } else if opts.open_settings {
            state.open_settings_window();
        }
        if opts.open_quick_ask {
            state.open_quick_ask("100 usd a mxn");
        }
        if opts.open_gamebar {
            state.open_gamebar(opts.gamebar_tab);
        }
        if opts.demo_screenshot_editor {
            state.open_screenshot_overlay_mode(true);
        }
        if opts.demo_onboarding {
            state.model.onboarding_step = 0;
            state.ensure_stage_mode(StageMode::FullStage);
            state.model.snap_to_state(IslandState::Onboarding);
            let _ = state.render.render(&state.model, true);
        }
        if opts.demo_app_launch || opts.demo_app_launch_spin {
            state.ensure_stage_mode(StageMode::FullStage);
            let demo_exe = [
                r"C:\Windows\System32\notepad.exe",
                r"C:\Windows\explorer.exe",
            ]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
            .unwrap_or(r"C:\Windows\explorer.exe");
            let icon = ailand_gaming::extract_exe_icon_pbgra(demo_exe, 48);
            let spec = AppLaunchSpec {
                display_name: "VS Code".into(),
                subtitle: "Abriendo editor…".into(),
                accent: ColorRgba::from_hex(0x3B82F6, 1.0),
                kind: AppLaunchKind::Full,
                duration_sec: if opts.demo_app_launch_spin { 999.0 } else { 4.8 },
                icon,
            };
            state.model.trigger_app_launch(spec);
            if opts.demo_app_launch_spin {
                if let Some(ref mut l) = state.model.app_launch {
                    l.elapsed_sec = l.total_sec * 0.16;
                }
            } else {
                for _ in 0..175 {
                    state.model.step(1.0 / 60.0);
                }
            }
            let _ = state.render.render(&state.model, true);
            if !opts.demo_app_launch_spin {
                state.sync_anim_timer();
            }
        }
        if opts.demo_toast {
            state.trigger_demo_otp_banner();
            for _ in 0..35 {
                state.model.step(1.0 / 60.0);
            }
            let _ = state.render.render(&state.model, true);
        }

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        drop(state);
        Ok(())
    }

    pub fn run_smoke_test(backend: RenderBackend) -> Result<String> {
        smoke::run_smoke_test(backend)
    }

    pub fn run_gamepad_probe() -> String {
        match GamepadInput::try_load() {
            Some(mut gp) => gp.probe_report(),
            None => String::from("PROBE_FAIL | No gamepad backends available"),
        }
    }

    pub fn run_services_probe() -> String {
        smoke::run_services_probe()
    }
}
