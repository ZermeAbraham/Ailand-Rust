//! Win32 island host state, explicit StageMode management, and modular controllers for
//! media, productivity, gaming (integrated Game Bar), Quick Ask, Smart Edge Peek, settings,
//! timers, and customizable hotkeys.

mod battery_ctl;
mod bootstrap;
mod bridge_ctl;
mod click;
mod clipboard_ctl;
mod discord_actions;
mod discord_ctl;
mod doctor;
mod drag_out;
mod gamebar_ctl;
mod gaming_ctl;
mod hotkeys;
mod input;
mod lifecycle;
mod live_activity_ctl;
mod media_ctl;
mod modal_focus;
mod osd_ctl;
mod pointer_hook;
mod privacy_ctl;
mod probe;
mod productivity_ctl;
mod quick_ask_ctl;
mod quick_ask_v2;
mod render_ctl;
mod services_ctl;
mod settings_actions;
mod settings_ctl;
mod smart_clip_ctl;
mod smoke;
mod stage;
mod system_ctl;
mod timers;
mod tools_ctl;
mod updater_ctl;
mod vault_ctl;
mod weather_ctl;
mod wheel;
mod wndproc;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use ailand_core::{
    compute_stage_bounds_for_mode, AppSettings, BatteryAlertTracker, ColorRgba,
    DisplayAudioProfile, HotkeyAction, HubTab, IslandModel, IslandState, MediaArtwork,
    OtpDiagnostic, ScreenRect, StageMode, ThemeId,
};
use ailand_gaming::{
    load_profiles, AppLaunchHook, BluetoothBatteryService, DiscordService, ForegroundKind,
    GameTracker, GamepadInput,
};
use ailand_media::MediaService;
use ailand_productivity::{
    ClipboardService, GeminiCancel, GeminiStreamEvent, ImapOtpWatcher, ShelfService,
    WeatherService,
};
use ailand_render::{RenderBackend, RenderEngine};
use ailand_storage::Storage;
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::dnd::{DropEvent, DropTargetHandle};
use crate::screenshot::{PinImageWindow, ScreenshotEvent, ScreenshotWindow};
use crate::services::{DownloadMonitor, NotificationService, PowerMonitor, SmoothBridgeService};
use crate::settings_win::{SettingsEvent, SettingsWindow};
use crate::telemetry::{local_time_hhmm, sample_memory};

pub use bootstrap::{IslandApp, RunOptions};
pub use doctor::{append_error_log, attach_parent_console, show_fatal_error_dialog};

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
pub(super) const WM_APP_DISCORD: u32 = WM_APP + 15;
pub(super) const WM_APP_SMOOTH_BRIDGE: u32 = WM_APP + 16;
pub(super) const WM_APP_BT_BATTERY: u32 = WM_APP + 17;
pub(super) const WM_APP_CLIP_CAPTURED: u32 = WM_APP + 18;
pub(super) const WM_APP_PRIVACY: u32 = WM_APP + 19;
pub(super) const WM_APP_OSD: u32 = WM_APP + 20;
pub(super) const WM_APP_STEAM_DL: u32 = WM_APP + 21;
pub(super) const WM_APP_VAULT: u32 = WM_APP + 22;
pub(super) const WM_APP_MODAL_FOCUS: u32 = WM_APP + 23;

pub(super) enum AsyncToast {
    Show {
        title: String,
        body: String,
        tv_state: Option<bool>,
    },
    LiveProgress {
        title: String,
        progress: Option<u8>,
        ttl_secs: u64,
    },
    LiveClear,
    ShelfZipReady {
        path: std::path::PathBuf,
        ok: bool,
        msg: String,
    },
    GameCoversReady(Vec<(String, MediaArtwork, Option<ColorRgba>)>),
    ClipThumbsReady {
        gen: u64,
        thumbs: Vec<(i64, MediaArtwork)>,
    },
    WeatherCityResolved(Option<ailand_core::WeatherCity>),
    UpdateCheckReady(std::result::Result<ailand_productivity::UpdateInfo, String>),
    UpdateStaged(std::result::Result<(String, std::path::PathBuf), String>),
}

pub(super) struct AppState {
    pub(super) hwnd: HWND,
    pub(super) model: IslandModel,
    pub(super) render: RenderEngine,
    pub(super) media_service: Option<MediaService>,
    pub(super) storage: Option<Arc<Storage>>,
    pub(super) clipboard: ClipboardService,
    pub(super) shelf: ShelfService,
    pub(super) weather: WeatherService,
    pub(super) dnd_rx: Option<Receiver<DropEvent>>,
    pub(super) dnd_handle: Option<DropTargetHandle>,
    pub(super) outgoing_drag: Arc<AtomicBool>,
    pub(super) drag_candidate: Option<(usize, f32, f32)>,
    pub(super) drag_all_candidate: Option<(f32, f32)>,
    pub(super) shelf_drag_captured: bool,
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
    pub(super) stage_origin_phys: (i32, i32),
    pub(super) click_through: bool,
    pub(super) peek_in_hitbox: bool,
    pub(super) peek_prox_active: bool,
    pub(super) peek_rearm_needed: bool,
    pub(super) anim_timer_active: bool,
    pub(super) media_timer_active: bool,
    pub(super) media_timer_ms: u32,
    pub(super) last_media_pos_sec: u64,
    pub(super) idle_trim_armed: bool,
    pub(super) pending_post_lazy_trim: bool,
    pub(super) last_move_paint: Option<Instant>,
    pub(super) clip_thumb_gen: u64,
    pub(super) peek_dwell_armed: bool,
    pub(super) hover_open_armed: bool,
    pub(super) leave_close_armed: bool,
    pub(super) clip_debounce_armed: bool,
    pub(super) drag_open_armed: bool,
    pub(super) fg_debounce_armed: bool,
    pub(super) shot_delay_armed: bool,
    pub(super) devchange_armed: bool,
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
    pub(super) clipboard_incognito_mode: u8,
    pub(super) clipboard_incognito_until: Option<Instant>,
    pub(super) alt_drag_start: Option<(i32, f32)>,
    pub(super) last_dl_progress_toast: Option<Instant>,
    // Lazy Settings & Screenshot windows (0 MB closed) + in-island Quick Ask streaming state
    pub(super) settings_win: Option<SettingsWindow>,
    pub(super) settings_rx: Option<Receiver<SettingsEvent>>,
    pub(super) quick_ask_ai_rx: Option<Receiver<GeminiStreamEvent>>,
    pub(super) quick_ask_cancel: Option<Arc<GeminiCancel>>,
    pub(super) quick_ask_api_key: Option<String>,
    pub(super) modal_focus: modal_focus::ModalFocusState,
    pub(super) quick_ask_esc_timer_active: bool,
    pub(super) quick_ask_esc_prev_down: bool,
    pub(super) quick_ask_esc_hotkey_ok: bool,
    pub(super) gamebar_esc_hotkey_ok: bool,
    pub(super) screenshot_win: Option<ScreenshotWindow>,
    pub(super) screenshot_rx: Option<Receiver<ScreenshotEvent>>,
    pub(super) screenshot_tx: Option<mpsc::Sender<ScreenshotEvent>>,
    pub(super) ocr_in_flight: usize,
    pub(super) pin_windows: Vec<PinImageWindow>,
    pub(super) zip_cancel: Arc<AtomicBool>,
    pub(super) zip_in_flight: Arc<AtomicBool>,
    pub(super) update_check_in_flight: Arc<AtomicBool>,
    pub(super) updater_state: updater_ctl::UpdaterHostState,
    pub(super) imap_test_in_flight: Arc<AtomicBool>,
    pub(super) clip_capture_in_flight: Arc<AtomicBool>,
    pub(super) clip_capture_rx: Option<Receiver<Option<ailand_core::ClipboardItem>>>,
    pub(super) shutdown_done: bool,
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
    pub(super) steam_dl_monitor: Option<crate::services::SteamDownloadMonitor>,
    pub(super) power_monitor: PowerMonitor,
    pub(super) power_saver_guard: Option<crate::services::PowerSaverNotifyGuard>,
    pub(super) imap_watcher: Option<ImapOtpWatcher>,
    pub(super) otp_diag: OtpDiagnostic,
    pub(super) active_otp: Option<services_ctl::ActiveOtp>,
    pub(super) recent_otp_hashes: Vec<(String, Instant)>,
    pub(super) active_magic_link: Option<services_ctl::ActiveMagicLink>,
    pub(super) recent_magic_hashes: Vec<(String, Instant)>,
    pub(super) display_switching: Arc<AtomicBool>,
    pub(super) next_pin_id: u64,
    pub(super) discord_service: Option<DiscordService>,
    pub(super) active_discord_game: Option<String>,
    pub(super) discord_toast_mode: u8,
    pub(super) discord_launched_by_ailand: bool,
    pub(super) discord_joined_for_game: bool,
    pub(super) discord_exit_check_step: u8,
    pub(super) tray_ptr: isize,
    // Smooth-Lite bridge, ailand-guard IPC, and precision battery alerts
    pub(super) smooth_bridge: Option<SmoothBridgeService>,
    pub(super) smooth_running_detected: bool,
    pub(super) smooth_closed_by_guard: bool,
    pub(super) smooth_last_accent: Option<ColorRgba>,
    pub(super) guard_attached_game: Option<String>,
    pub(super) guard_pid: Option<u32>,
    pub(super) last_guard_seq: u64,
    pub(super) last_guard_boot_id: u64,
    pub(super) bt_battery_service: Option<BluetoothBatteryService>,
    pub(super) battery_tracker: BatteryAlertTracker,
    pub(super) privacy_monitor: Option<crate::services::PrivacyMonitor>,
    pub(super) osd_monitor: Option<crate::services::OsdMonitor>,
    pub(super) brightness_guard: Option<crate::services::BrightnessNotifyGuard>,
    pub(super) brightness_initialized: bool,
    pub(super) cached_audio_devices: Vec<(String, String, bool)>,
    pub(super) cached_audio_at: Option<Instant>,
    pub(super) audio_switch_seq: Arc<std::sync::atomic::AtomicU64>,
    pub(super) audio_switch_suppress_until: Option<Instant>,
    pub(super) active_smart_clip: Option<ailand_core::SmartClipSuggestion>,
    pub(super) live_tick_armed: bool,
    pub(super) shell_progress_hwnd: Option<isize>,
    pub(super) shell_progress_timer_armed: bool,
    pub(super) shell_hook_registered: bool,
    pub(super) shell_progress_watcher: Option<crate::services::shell_progress::ShellProgressWatcher>,
    pub(super) pending_ram_suggest: Option<(String, u64)>,
    pub(super) vault_state: vault_ctl::VaultHostState,
    pub(super) vault_autolock_armed: bool,
    pub(super) vault_clip_clear_armed: bool,
    pub(super) vault_totp_armed: bool,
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
        let power_monitor = PowerMonitor::new();
        model.system_battery_saver = power_monitor.is_battery_saver_active();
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
            hwnd, phys_w as u32, phys_h as u32, dpi, model.theme, backend,
        )?;
        model.backdrop_mode = render.backdrop_mode();

        let (async_tx, async_rx) = mpsc::channel();
        let shelf = ShelfService::new();
        let _ = shelf.cleanup_orphan_files();
        let mut app = Self {
            hwnd,
            model,
            render,
            media_service: None,
            storage: None,
            clipboard: ClipboardService::new(),
            shelf,
            weather: WeatherService::new(),
            dnd_rx: None,
            dnd_handle: None,
            outgoing_drag: Arc::new(AtomicBool::new(false)),
            drag_candidate: None,
            drag_all_candidate: None,
            shelf_drag_captured: false,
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
            stage_origin_phys: (0, 0),
            click_through: false,
            peek_in_hitbox: false,
            peek_prox_active: false,
            peek_rearm_needed: false,
            anim_timer_active: false,
            media_timer_active: false,
            media_timer_ms: 0,
            last_media_pos_sec: u64::MAX,
            idle_trim_armed: false,
            pending_post_lazy_trim: false,
            last_move_paint: None,
            clip_thumb_gen: 0,
            peek_dwell_armed: false,
            hover_open_armed: false,
            leave_close_armed: false,
            clip_debounce_armed: false,
            drag_open_armed: false,
            fg_debounce_armed: false,
            shot_delay_armed: false,
            devchange_armed: false,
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
            clipboard_incognito_mode: 0,
            clipboard_incognito_until: None,
            alt_drag_start: None,
            last_dl_progress_toast: None,
            settings_win: None,
            settings_rx: None,
            quick_ask_ai_rx: None,
            quick_ask_cancel: None,
            quick_ask_api_key: None,
            modal_focus: modal_focus::ModalFocusState::default(),
            quick_ask_esc_timer_active: false,
            quick_ask_esc_prev_down: false,
            quick_ask_esc_hotkey_ok: false,
            gamebar_esc_hotkey_ok: false,
            screenshot_win: None,
            screenshot_rx: None,
            screenshot_tx: None,
            ocr_in_flight: 0,
            pin_windows: Vec::new(),
            zip_cancel: Arc::new(AtomicBool::new(false)),
            zip_in_flight: Arc::new(AtomicBool::new(false)),
            update_check_in_flight: Arc::new(AtomicBool::new(false)),
            updater_state: updater_ctl::UpdaterHostState::default(),
            imap_test_in_flight: Arc::new(AtomicBool::new(false)),
            clip_capture_in_flight: Arc::new(AtomicBool::new(false)),
            clip_capture_rx: None,
            shutdown_done: false,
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
            steam_dl_monitor: None,
            power_monitor,
            power_saver_guard: None,
            imap_watcher: None,
            otp_diag: OtpDiagnostic::default(),
            active_otp: None,
            recent_otp_hashes: Vec::new(),
            active_magic_link: None,
            recent_magic_hashes: Vec::new(),
            display_switching: Arc::new(AtomicBool::new(false)),
            next_pin_id: 80_000,
            discord_service: None,
            active_discord_game: None,
            discord_toast_mode: 0,
            discord_launched_by_ailand: false,
            discord_joined_for_game: false,
            discord_exit_check_step: 0,
            tray_ptr: 0,
            smooth_bridge: None,
            smooth_running_detected: false,
            smooth_closed_by_guard: false,
            smooth_last_accent: None,
            guard_attached_game: None,
            guard_pid: None,
            last_guard_seq: 0,
            last_guard_boot_id: 0,
            bt_battery_service: None,
            battery_tracker: BatteryAlertTracker::new(),
            privacy_monitor: None,
            osd_monitor: None,
            brightness_guard: None,
            brightness_initialized: false,
            cached_audio_devices: Vec::new(),
            cached_audio_at: None,
            audio_switch_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            audio_switch_suppress_until: None,
            active_smart_clip: None,
            live_tick_armed: false,
            shell_progress_hwnd: None,
            shell_progress_timer_armed: false,
            shell_hook_registered: false,
            shell_progress_watcher: None,
            pending_ram_suggest: None,
            vault_state: vault_ctl::VaultHostState::default(),
            vault_autolock_armed: false,
            vault_clip_clear_armed: false,
            vault_totp_armed: false,
        };
        app.force_stage_geometry(initial_mode);
        app.refresh_telemetry();
        app.render_now(true);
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
                if let Some(parsed) = AppSettings::from_json(&raw) { self.model.settings = parsed; }
            }
            self.profiles = load_profiles(&db);
        }
        if let Some(t) = theme_override { self.model.settings.theme = t; }
        self.model.theme = self.model.settings.theme;
        self.x_offset_dip = self.model.settings.x_offset_dip as f32;
        self.sync_oled_timer();
    }

    pub(super) fn island_monitor_label(&self) -> String {
        let idx = self.model.settings.monitor_index;
        if idx < 0 { String::from("Monitor: Principal") } else { format!("Monitor: #{}", idx + 1) }
    }

    pub(super) fn recenter_island(&mut self) {
        self.x_offset_dip = 0.0;
        self.model.settings.x_offset_dip = 0;
        let (_idx, met) = crate::monitor::monitor_for_index(self.model.settings.monitor_index);
        self.screen = met.screen;
        self.dpi = met.dpi;
        self.scale = met.scale;
        if let Some(ref handle) = self.dnd_handle {
            handle.set_dpi(self.scale);
        }
        self.persist_settings();
        self.force_stage_geometry(self.stage_mode);
        self.render_now(true);
    }

    pub(super) fn persist_settings(&mut self) {
        if self.demo_mode { return; }
        let encoded = self.model.settings.to_json();
        if let Some(db) = self.ensure_storage() { db.set_setting("app_settings", &encoded); }
    }

    pub(super) fn refresh_telemetry(&mut self) {
        let mem = sample_memory();
        self.model.private_mb = mem.private_mb;
        self.model.ws_mb = mem.working_set_mb;
        self.model.backdrop_mode = self.render.backdrop_mode();
    }

    pub(super) fn can_compact_idle_now(&self) -> bool {
        let media_idle_ok = self.model.state == IslandState::Peek
            || !(self.model.media.has_media && self.model.media.is_playing);
        matches!(self.model.state, IslandState::Compact | IslandState::Peek)
            && !self.anim_timer_active
            && self.model.is_settled()
            && media_idle_ok
            && !self.media_timer_active
            && !self.model.hovered
            && !self.model.drag_active
            && self.settings_win.is_none()
            && self.screenshot_win.is_none()
    }

    pub(super) fn trim_idle_resources_with_ws(&mut self, empty_ws: bool) {
        self.pending_post_lazy_trim = false;
        self.render.trim_idle();
        if let Some(db) = self.storage.take() { db.shrink_memory(); drop(db); }
        crate::memory::compact_idle_memory(empty_ws);
    }

    pub(super) fn trim_idle_resources(&mut self) {
        self.trim_idle_resources_with_ws(true);
    }
}
