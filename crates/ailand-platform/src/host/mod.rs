//! Win32 island host state, explicit StageMode management, and modular controllers for
//! media, productivity, gaming (integrated Game Bar), Quick Ask, Smart Edge Peek, settings,
//! timers, and customizable hotkeys.

mod bootstrap;
mod gaming_ctl;
mod hotkeys;
mod input;
mod media_ctl;
mod productivity_ctl;
mod services_ctl;
mod settings_ctl;
mod smoke;
mod timers;
mod tools_ctl;
mod wndproc;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use ailand_core::{
    compute_stage_bounds_for_mode, stage_size_for_mode, AppSettings, ColorRgba,
    DisplayAudioProfile, HotkeyAction, HubTab, IslandModel, IslandState, OtpDiagnostic,
    ScreenRect, StageMode, ThemeId, ToastKind,
};
use ailand_gaming::{load_profiles, AppLaunchHook, ForegroundKind, GameTracker, GamepadInput};
use ailand_media::MediaService;
use ailand_productivity::{
    ClipboardService, GeminiStreamEvent, ImapOtpWatcher, ShelfService, WeatherService,
};
use ailand_render::{RenderBackend, RenderEngine};
use ailand_storage::Storage;
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOZORDER, WM_APP,
};

use crate::dnd::DropEvent;
use crate::monitor::primary_monitor_metrics;
use crate::screenshot::{PinImageWindow, ScreenshotEvent, ScreenshotWindow};
use crate::services::{DownloadMonitor, NotificationService, PowerMonitor};
use crate::settings_win::{SettingsEvent, SettingsWindow};
use crate::telemetry::{local_time_hhmm, sample_memory};

pub use bootstrap::{IslandApp, RunOptions};

pub(super) const WM_APP_MEDIA: u32 = WM_APP + 2;
pub(super) const WM_APP_WEATHER: u32 = WM_APP + 3;
pub(super) const WM_APP_DND: u32 = WM_APP + 4;
pub(super) const WM_APP_SETTINGS: u32 = WM_APP + 5;
pub(super) const WM_APP_GAME_STATE: u32 = WM_APP + 7;
pub(super) const WM_APP_ASYNC_TOAST: u32 = WM_APP + 8;
pub(super) const WM_APP_LAUNCH: u32 = WM_APP + 9;
pub(super) const WM_APP_NOTIFICATION: u32 = WM_APP + 10;
pub(super) const WM_APP_DOWNLOAD: u32 = WM_APP + 11;
pub(super) const WM_APP_QUICK_ASK: u32 = WM_APP + 12;
pub(super) const WM_APP_SCREENSHOT: u32 = WM_APP + 13;
pub(super) const WM_APP_IMAP: u32 = WM_APP + 14;

pub(super) enum AsyncToast {
    Show {
        title: String,
        body: String,
        tv_state: Option<bool>,
    },
    ShelfZipReady {
        path: std::path::PathBuf,
        ok: bool,
        msg: String,
    },
}

pub(super) struct AppState {
    pub(super) hwnd: HWND,
    pub(super) backend: RenderBackend,
    pub(super) model: IslandModel,
    pub(super) render: RenderEngine,
    pub(super) media_service: Option<MediaService>,
    pub(super) storage: Option<Arc<Storage>>,
    pub(super) clipboard: ClipboardService,
    pub(super) shelf: ShelfService,
    pub(super) weather: WeatherService,
    pub(super) dnd_rx: Option<Receiver<DropEvent>>,
    pub(super) outgoing_drag: Arc<AtomicBool>,
    pub(super) drag_candidate: Option<(usize, f32, f32)>,
    pub(super) drag_all_candidate: Option<(f32, f32)>,
    pub(super) drag_started: bool,
    pub(super) peek_wake_until: Option<Instant>,
    pub(super) demo_mode: bool,
    pub(super) demo_games: bool,
    pub(super) clip_listener_added: bool,
    pub(super) drop_target_added: bool,
    pub(super) screen: ScreenRect,
    pub(super) dpi: f32,
    pub(super) scale: f32,
    pub(super) stage_mode: StageMode,
    pub(super) anim_timer_active: bool,
    pub(super) media_timer_active: bool,
    pub(super) media_timer_ms: u32,
    pub(super) media_trim_accum_sec: f32,
    pub(super) hover_open_armed: bool,
    pub(super) leave_close_armed: bool,
    pub(super) clip_debounce_armed: bool,
    pub(super) drag_open_armed: bool,
    pub(super) fg_debounce_armed: bool,
    pub(super) pending_fg_kind: Option<ForegroundKind>,
    pub(super) oled_timer_active: bool,
    pub(super) oled_shift_idx: usize,
    pub(super) gp_combo_armed: bool,
    pub(super) gamebar_timer_active: bool,
    pub(super) tracking_leave: bool,
    pub(super) last_tick: Instant,
    pub(super) last_media_tick: Instant,
    pub(super) last_wheel: Instant,
    pub(super) x_offset_dip: f32,
    // Lazy Settings & Screenshot windows (0 MB closed) + in-island Quick Ask streaming state
    pub(super) settings_win: Option<SettingsWindow>,
    pub(super) settings_rx: Option<Receiver<SettingsEvent>>,
    pub(super) quick_ask_ai_rx: Option<Receiver<GeminiStreamEvent>>,
    pub(super) quick_ask_cancel: Option<Arc<AtomicBool>>,
    pub(super) quick_ask_api_key: Option<String>,
    pub(super) quick_ask_was_active: bool,
    pub(super) screenshot_win: Option<ScreenshotWindow>,
    pub(super) screenshot_rx: Option<Receiver<ScreenshotEvent>>,
    pub(super) pin_windows: Vec<PinImageWindow>,
    pub(super) zip_cancel: Arc<AtomicBool>,
    pub(super) async_rx: Receiver<AsyncToast>,
    pub(super) async_tx: mpsc::Sender<AsyncToast>,
    pub(super) game_tracker: Option<GameTracker>,
    pub(super) gamepad: Option<GamepadInput>,
    pub(super) raw_input_registered: bool,
    pub(super) dev_notify_handle: Option<isize>,
    pub(super) gamepad_initialized: bool,
    pub(super) last_raw_home: Option<Instant>,
    pub(super) profiles: Vec<DisplayAudioProfile>,
    pub(super) tv_mode_active: bool,
    pub(super) hotkey_statuses: Vec<(HotkeyAction, bool, String)>,
    pub(super) hotkeys_registered: bool,
    // Phase C event-driven services
    pub(super) app_launch_hook: Option<AppLaunchHook>,
    pub(super) notif_service: Option<NotificationService>,
    pub(super) notif_status: String,
    pub(super) download_monitor: Option<DownloadMonitor>,
    pub(super) power_monitor: PowerMonitor,
    pub(super) imap_watcher: Option<ImapOtpWatcher>,
    pub(super) otp_diag: OtpDiagnostic,
    pub(super) active_otp: Option<services_ctl::ActiveOtp>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        hwnd: HWND,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        start_expanded: bool,
        start_theme: ThemeId,
        start_tab: HubTab,
    ) -> Result<Self> {
        let mut model = IslandModel::new();
        model.theme = start_theme;
        model.settings.theme = start_theme;
        model.active_tab = start_tab;
        let initial_mode = if start_expanded {
            model.snap_to_state(IslandState::Expanded);
            StageMode::FullStage
        } else {
            StageMode::TightCompact
        };
        let (clock, _ms) = local_time_hhmm();
        model.clock_text = clock;
        let mem = sample_memory();
        model.private_mb = mem.private_mb;
        model.ws_mb = mem.working_set_mb;

        let (_x, _y, phys_w, phys_h) =
            compute_stage_bounds_for_mode(initial_mode, screen, scale, 0.0);
        let render = RenderEngine::new(
            hwnd,
            phys_w as u32,
            phys_h as u32,
            dpi,
            model.theme,
            backend,
        )?;
        model.backdrop_mode = render.backdrop_mode();

        let (async_tx, async_rx) = mpsc::channel();
        let mut app = Self {
            hwnd,
            backend,
            model,
            render,
            media_service: None,
            storage: None,
            clipboard: ClipboardService::new(),
            shelf: ShelfService::new(),
            weather: WeatherService::new(),
            dnd_rx: None,
            outgoing_drag: Arc::new(AtomicBool::new(false)),
            drag_candidate: None,
            drag_all_candidate: None,
            drag_started: false,
            peek_wake_until: None,
            demo_mode: false,
            demo_games: false,
            clip_listener_added: false,
            drop_target_added: false,
            screen,
            dpi,
            scale,
            stage_mode: initial_mode,
            anim_timer_active: false,
            media_timer_active: false,
            media_timer_ms: 0,
            media_trim_accum_sec: 0.0,
            hover_open_armed: false,
            leave_close_armed: false,
            clip_debounce_armed: false,
            drag_open_armed: false,
            fg_debounce_armed: false,
            pending_fg_kind: None,
            oled_timer_active: false,
            oled_shift_idx: 0,
            gp_combo_armed: false,
            gamebar_timer_active: false,
            tracking_leave: false,
            last_tick: Instant::now(),
            last_media_tick: Instant::now(),
            last_wheel: Instant::now(),
            x_offset_dip: 0.0,
            settings_win: None,
            settings_rx: None,
            quick_ask_ai_rx: None,
            quick_ask_cancel: None,
            quick_ask_api_key: None,
            quick_ask_was_active: false,
            screenshot_win: None,
            screenshot_rx: None,
            pin_windows: Vec::new(),
            zip_cancel: Arc::new(AtomicBool::new(false)),
            async_rx,
            async_tx,
            game_tracker: None,
            gamepad: None,
            raw_input_registered: false,
            dev_notify_handle: None,
            gamepad_initialized: false,
            last_raw_home: None,
            profiles: Vec::new(),
            tv_mode_active: false,
            hotkey_statuses: Vec::new(),
            hotkeys_registered: false,
            app_launch_hook: None,
            notif_service: None,
            notif_status: String::from("Desactivado"),
            download_monitor: None,
            power_monitor: PowerMonitor::new(),
            imap_watcher: None,
            otp_diag: OtpDiagnostic::default(),
            active_otp: None,
        };
        app.force_stage_geometry(initial_mode);
        app.refresh_telemetry();
        let _ = app.render.render(&app.model, true);
        Ok(app)
    }

    pub(super) fn ensure_storage(&mut self) -> Option<Arc<Storage>> {
        if self.storage.is_none() {
            self.storage = Storage::open_default().map(Arc::new);
        }
        self.storage.clone()
    }

    pub(super) fn load_persisted_state(&mut self, theme_override: Option<ThemeId>) {
        if let Some(db) = self.ensure_storage() {
            if let Some(raw) = db.get_setting("app_settings") {
                if let Some(parsed) = AppSettings::from_json(&raw) {
                    self.model.settings = parsed;
                }
            }
            self.profiles = load_profiles(&db);
        }
        if let Some(t) = theme_override {
            self.model.settings.theme = t;
        }
        self.model.theme = self.model.settings.theme;
        self.sync_oled_timer();
    }

    pub(super) fn persist_settings(&mut self) {
        if self.demo_mode {
            return;
        }
        let encoded = self.model.settings.to_json();
        if let Some(db) = self.ensure_storage() {
            db.set_setting("app_settings", &encoded);
        }
    }

    pub(super) fn refresh_telemetry(&mut self) {
        let mem = sample_memory();
        self.model.private_mb = mem.private_mb;
        self.model.ws_mb = mem.working_set_mb;
        self.model.backdrop_mode = self.render.backdrop_mode();
    }

    pub(super) fn trim_idle_resources(&mut self) {
        self.render.trim_idle();
        if let Some(db) = self.storage.take() {
            db.shrink_memory();
            drop(db);
        }
    }

    pub(super) fn force_stage_geometry(&mut self, mode: StageMode) {
        self.stage_mode = mode;
        let (x, y, phys_w, phys_h) =
            compute_stage_bounds_for_mode(mode, self.screen, self.scale, self.x_offset_dip);
        let (dip_w, dip_h) = stage_size_for_mode(mode);
        self.model.sync_stage_size(dip_w, dip_h);
        let flags = if matches!(
            mode,
            StageMode::TightPeek | StageMode::QuickAskStage | StageMode::GameBarStage
        ) {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_NOZORDER
        };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, phys_w, phys_h, flags);
        }
        let _ = self.render.resize(phys_w as u32, phys_h as u32, self.dpi);
    }

    pub(super) fn ensure_stage_mode(&mut self, target: StageMode) {
        if self.stage_mode == target {
            return;
        }
        self.force_stage_geometry(target);
    }

    pub(super) fn idle_return_state(&self) -> IslandState {
        if self.model.manual_peek || self.model.smart_peek_active {
            IslandState::Peek
        } else {
            IslandState::Compact
        }
    }

    pub(super) fn transition_to(&mut self, next: IslandState) {
        if self.model.in_game_hidden && !matches!(next, IslandState::GameBar | IslandState::QuickAsk) {
            return;
        }
        if self.model.state == IslandState::GameBar && next != IslandState::GameBar {
            self.on_exiting_gamebar();
        }
        if self.model.state == IslandState::QuickAsk && next != IslandState::QuickAsk {
            self.on_exiting_quick_ask();
        }
        self.cancel_hover_timers();
        match next {
            IslandState::GameBar => self.ensure_stage_mode(StageMode::GameBarStage),
            IslandState::QuickAsk => self.ensure_stage_mode(StageMode::QuickAskStage),
            IslandState::Expanded
            | IslandState::Onboarding
            | IslandState::Toast
            | IslandState::AppLaunch => {
                self.ensure_stage_mode(StageMode::FullStage);
            }
            IslandState::Compact => {
                if self.stage_mode == StageMode::TightPeek {
                    let target = if self.model.media.has_media {
                        StageMode::TightCompactMedia
                    } else {
                        StageMode::TightCompact
                    };
                    self.ensure_stage_mode(target);
                }
            }
            IslandState::Peek => {
                // Keep current stage while shrinking; on_anim_tick trims to TightPeek once settled.
            }
        }
        self.model.transition_to(next);
        if next == IslandState::Expanded {
            self.model.peek_hover_wake = false;
            self.activate_tab(self.model.active_tab);
        }
        if next == IslandState::Peek {
            self.model.peek_hover_wake = false;
        }
        self.refresh_telemetry();
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
        self.sync_media_timer();
    }

    pub(super) fn trigger_toast(&mut self, title: &str, subtitle: &str, dur_sec: f32) {
        self.trigger_toast_kind(title, subtitle, dur_sec, ToastKind::Info, None, None);
    }

    pub(super) fn trigger_toast_kind(
        &mut self,
        title: &str,
        subtitle: &str,
        dur_sec: f32,
        kind: ToastKind,
        accent: Option<ColorRgba>,
        action_path: Option<String>,
    ) {
        if self.model.in_game_hidden {
            return;
        }
        self.cancel_hover_timers();
        self.ensure_stage_mode(StageMode::FullStage);
        self.model
            .trigger_toast_kind(title, subtitle, dur_sec, kind, accent, action_path);
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    pub(super) fn on_async_toast(&mut self) {
        let items: Vec<AsyncToast> = self.async_rx.try_iter().collect();
        for item in items {
            match item {
                AsyncToast::Show {
                    title,
                    body,
                    tv_state,
                } => {
                    if let Some(tv_on) = tv_state {
                        self.tv_mode_active = tv_on;
                        self.model.gamebar.tv_mode_active = tv_on;
                        self.model.gamebar.status_text = body.clone();
                    }
                    if self.settings_win.is_some() {
                        self.push_settings_update(body.clone());
                    }
                    if self.model.state == IslandState::GameBar {
                        let _ = self.render.render(&self.model, true);
                    } else {
                        self.trigger_toast(&title, &body, 2.8);
                    }
                }
                AsyncToast::ShelfZipReady { path, ok, msg } => {
                    if ok {
                        self.shelf.add_files(&[path], true);
                        self.sync_shelf_items();
                        self.model.active_tab = HubTab::Shelf;
                        self.trigger_toast("ZIP creado", &msg, 3.0);
                    } else {
                        self.trigger_toast("Error ZIP", &msg, 3.0);
                    }
                }
            }
        }
    }

    pub(super) fn on_dpi_changed(&mut self, new_dpi: f32) {
        self.dpi = new_dpi.max(48.0);
        self.scale = (self.dpi / 96.0).max(0.5);
        self.screen = primary_monitor_metrics().screen;
        self.force_stage_geometry(self.stage_mode);
        let _ = self.render.render(&self.model, true);
    }
}
