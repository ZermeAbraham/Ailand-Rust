//! Win32 island host window, explicit StageMode management, message dispatch,
//! and modular controllers for media, productivity, gaming (integrated Game Bar),
//! Smart Edge Peek, settings, timers, and customizable hotkeys.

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

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use ailand_core::{
    compute_stage_bounds_for_mode, stage_size_for_mode, AppLaunchKind, AppLaunchSpec,
    AppSettings, ColorRgba, DisplayAudioProfile, GameBarTab, HotkeyAction, HubTab, IslandModel,
    IslandState, ScreenRect, StageMode, ThemeId, ToastKind,
};
use ailand_gaming::{load_profiles, AppLaunchHook, ForegroundKind, GameTracker, GamepadInput};
use ailand_media::MediaService;
use ailand_productivity::{ClipboardService, ShelfService, WeatherService};
use ailand_render::{RenderBackend, RenderEngine};
use ailand_storage::Storage;
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetWindowLongPtrW, LoadCursorW,
    PostQuitMessage, RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCLIENT,
    HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_APP,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dnd::{DropEvent, OleGuard};
use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::services::{
    register_device_notifications, unregister_device_notifications, DownloadMonitor,
    NotificationService, PowerMonitor,
};
use crate::quick_ask_win::{QuickAskEvent, QuickAskWindow};
use crate::screenshot_win::{ScreenshotEvent, ScreenshotWindow};
use crate::settings_win::{SettingsEvent, SettingsWindow};
use crate::telemetry::{local_time_hhmm, sample_memory};
use crate::tray::{show_context_menu, TrayIcon, CMD_TOGGLE_EXPAND, WM_APP_TRAY};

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
pub(super) const WM_INPUT_MSG: u32 = 0x00FF;
pub(super) const WM_POWERBROADCAST_MSG: u32 = 0x0218;
pub(super) const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
pub(super) const WM_DEVICECHANGE_MSG: u32 = 0x0219;
pub(super) const WM_HOTKEY_MSG: u32 = 0x0312;
pub(super) const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;
pub(super) const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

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
    // Lazy Settings, Quick Ask & Screenshot windows (0 MB when closed)
    pub(super) settings_win: Option<SettingsWindow>,
    pub(super) settings_rx: Option<Receiver<SettingsEvent>>,
    pub(super) quick_ask_win: Option<QuickAskWindow>,
    pub(super) quick_ask_rx: Option<Receiver<QuickAskEvent>>,
    pub(super) screenshot_win: Option<ScreenshotWindow>,
    pub(super) screenshot_rx: Option<Receiver<ScreenshotEvent>>,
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
    pub(super) last_otp: Option<(String, Instant)>,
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
            quick_ask_win: None,
            quick_ask_rx: None,
            screenshot_win: None,
            screenshot_rx: None,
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
            last_otp: None,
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
        let flags = if matches!(mode, StageMode::TightPeek | StageMode::GameBarStage) {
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
        if self.model.in_game_hidden && next != IslandState::GameBar {
            return;
        }
        if self.model.state == IslandState::GameBar && next != IslandState::GameBar {
            self.on_exiting_gamebar();
        }
        self.cancel_hover_timers();
        // Avoid upsizing to FullStage on Compact <-> Peek so transitions stay silky smooth!
        match next {
            IslandState::GameBar => self.ensure_stage_mode(StageMode::GameBarStage),
            IslandState::Expanded | IslandState::Toast | IslandState::AppLaunch => {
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

pub(super) fn create_island_hwnd(x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("AilandNativeWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
    let ex_style =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            w!("Ailand Native"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            Some(HMENU::default()),
            Some(hinstance.into()),
            None,
        )?
    };
    let use_host_backdrop = BOOL::from(true);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&use_host_backdrop as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
    }
    Ok(hwnd)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppState;
    if !ptr.is_null() {
        let app = unsafe { &mut *ptr };
        match msg {
            WM_APP_MEDIA => { app.on_media_update(); return LRESULT(0); }
            WM_APP_WEATHER => { app.on_weather_update(); return LRESULT(0); }
            WM_APP_DND => { app.on_dnd_events(); return LRESULT(0); }
            WM_APP_SETTINGS => { app.on_settings_events(); return LRESULT(0); }
            WM_APP_GAME_STATE => { app.on_game_state_changed(); return LRESULT(0); }
            WM_APP_ASYNC_TOAST => { app.on_async_toast(); return LRESULT(0); }
            WM_APP_LAUNCH => { app.on_app_launch_events(); return LRESULT(0); }
            WM_APP_NOTIFICATION => { app.on_notification_events(); return LRESULT(0); }
            WM_APP_DOWNLOAD => { app.on_download_events(); return LRESULT(0); }
            WM_APP_QUICK_ASK => { app.on_quick_ask_events(); return LRESULT(0); }
            WM_APP_SCREENSHOT => { app.on_screenshot_events(); return LRESULT(0); }
            WM_INPUT_MSG => { app.on_raw_input(lparam); return LRESULT(0); }
            WM_POWERBROADCAST_MSG => {
                if wparam.0 == PBT_APMPOWERSTATUSCHANGE {
                    app.on_power_broadcast();
                }
                return LRESULT(0);
            }
            WM_DEVICECHANGE_MSG => { app.refresh_gamepad_presence(); return LRESULT(0); }
            WM_HOTKEY_MSG => { app.on_hotkey(wparam.0 as i32); return LRESULT(0); }
            WM_CLIPBOARDUPDATE_MSG => { app.on_clipboard_update_msg(); return LRESULT(0); }
            WM_TIMER => { app.on_timer(wparam.0); return LRESULT(0); }
            WM_KEYDOWN => {
                if app.model.state == IslandState::GameBar {
                    app.on_gamebar_key_down(wparam.0);
                    return LRESULT(0);
                }
            }
            WM_SETCURSOR => {
                let hit_test = (lparam.0 & 0xFFFF) as u32;
                if hit_test == HTCLIENT {
                    app.apply_cursor();
                    return LRESULT(1);
                }
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_move(x, y);
                return LRESULT(0);
            }
            WM_MOUSELEAVE_MSG => { app.on_mouse_leave(); return LRESULT(0); }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_down(x, y);
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_dblclk(x, y);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_left_click(x, y);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                app.on_mouse_wheel(delta);
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                show_context_menu(hwnd, app.model.state, app.model.theme);
                return LRESULT(0);
            }
            WM_APP_TRAY => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_LBUTTONUP {
                    app.on_command(CMD_TOGGLE_EXPAND);
                } else if event == WM_RBUTTONUP {
                    show_context_menu(hwnd, app.model.state, app.model.theme);
                }
                return LRESULT(0);
            }
            WM_COMMAND => { app.on_command(wparam.0 & 0xFFFF); return LRESULT(0); }
            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f32;
                app.on_dpi_changed(new_dpi);
                return LRESULT(0);
            }
            WM_DESTROY => {
                app.kill_all_timers();
                app.zip_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(qa) = app.quick_ask_win.take() {
                    qa.close();
                }
                if let Some(sc) = app.screenshot_win.take() {
                    sc.close();
                }
                if let Some(sw) = app.settings_win.take() {
                    sw.close();
                }
                app.stop_phase_c_services();
                app.stop_gaming_monitors();
                if let Some(h) = app.dev_notify_handle.take() {
                    unregister_device_notifications(h);
                }
                app.unregister_hotkeys();
                app.disable_productivity_hooks();
                app.media_service = None;
                app.storage = None;
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
    } else if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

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
    pub open_gamebar: bool,
    pub gamebar_tab: GameBarTab,
    pub demo_games: bool,
    pub start_peek: bool,
    pub demo_app_launch: bool,
    pub demo_app_launch_spin: bool,
    pub demo_toast: bool,
    pub hide_weather: bool,
    pub open_quick_ask: bool,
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
            open_gamebar: false,
            gamebar_tab: GameBarTab::Utilities,
            demo_games: false,
            start_peek: false,
            demo_app_launch: false,
            demo_app_launch_spin: false,
            demo_toast: false,
            hide_weather: false,
            open_quick_ask: false,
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
        if opts.open_settings {
            state.open_settings_window();
        }
        if opts.open_quick_ask {
            state.open_quick_ask("100 usd a mxn");
        }
        if opts.open_gamebar {
            state.open_gamebar(opts.gamebar_tab);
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
                    l.elapsed_sec = l.total_sec * 0.16; // Mid-spin circle!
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
            state.trigger_toast_kind(
                "OTP copiado · 482910",
                "Banco Digital (excluido de Win+V)",
                6.0,
                ToastKind::Otp,
                None,
                None,
            );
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
}
