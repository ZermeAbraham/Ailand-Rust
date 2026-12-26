//! Win32 island host window, explicit StageMode management, SMTC media,
//! clipboard monitor (`WM_CLIPBOARDUPDATE`), OLE Drag & Drop, lazy Weather,
//! Settings window, lightweight 2-tab Game Bar, GameTracker, XInput hotplug, and OLED Care.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use ailand_core::{
    build_aura_wash, compute_compact_media_width, compute_stage_bounds_for_mode,
    extract_aura_palette, extract_dominant_color, hit_test_expanded_hub, parse_lrc,
    rounded_rect_contains, stage_size_for_mode, AppSettings, ClipboardItem, ClipboardItemKind,
    DisplayAudioProfile, ExpandedAction, ExpandedHeaderLayout, GameBarTab, HubTab, IslandModel,
    IslandState, MediaArtwork, MediaCommand, MediaSnapshot, ScreenRect, ShelfItem, ShelfKind,
    ShelfLayout, StageMode, ThemeId, WeatherDay, WeatherHour, WeatherSnapshot,
    CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
use ailand_gaming::{
    apply_profile, capture_current_profile, load_profiles, save_profiles, toggle_monitor_hdr,
    GameTracker, GamepadInput,
};
use ailand_media::MediaService;
use ailand_productivity::{ClipboardService, ShelfPasteData, ShelfService, WeatherService};
use ailand_render::{RenderBackend, RenderEngine, SettingsAction};
use ailand_storage::{unix_now_sec, Storage};
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_DPICHANGED, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dnd::{
    register_drop_target, revoke_drop_target, start_shelf_drag_out, DropEvent, OleGuard,
};
use crate::gamebar_win::{GameBarEvent, GameBarWindow};
use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::settings_win::{SettingsEvent, SettingsWindow};
use crate::telemetry::{local_time_hhmm, sample_memory};
use crate::tray::{
    show_context_menu, TrayIcon, CMD_MODE_ORB, CMD_OPEN_GAMEBAR, CMD_OPEN_SETTINGS, CMD_QUIT,
    CMD_THEME_AURA, CMD_THEME_GLASS, CMD_THEME_OLED, CMD_TOGGLE_EXPAND, CMD_TOGGLE_HDR,
    WM_APP_TRAY,
};

const WM_APP_MEDIA: u32 = WM_APP + 2;
const WM_APP_WEATHER: u32 = WM_APP + 3;
const WM_APP_DND: u32 = WM_APP + 4;
const WM_APP_SETTINGS: u32 = WM_APP + 5;
const WM_APP_GAMEBAR: u32 = WM_APP + 6;
const WM_APP_GAME_STATE: u32 = WM_APP + 7;
const WM_APP_ASYNC_TOAST: u32 = WM_APP + 8;
const WM_DEVICECHANGE_MSG: u32 = 0x0219;
const WM_HOTKEY_MSG: u32 = 0x0312;
const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const TIMER_ANIM: usize = 1;
const TIMER_MINUTE: usize = 2;
const TIMER_HOVER_OPEN: usize = 3;
const TIMER_LEAVE_CLOSE: usize = 4;
const TIMER_MEDIA_UI: usize = 5;
const TIMER_CLIP_DEBOUNCE: usize = 6;
const TIMER_DRAG_OPEN: usize = 7;
const TIMER_OLED_SHIFT: usize = 8;
const TIMER_GP_COMBO: usize = 9;

const HK_GAMEBAR: i32 = 1; // Ctrl+Alt+G
const HK_ORB: i32 = 2; // Ctrl+Alt+S
const HK_HDR: i32 = 3; // Ctrl+Alt+Shift+H

const ANIM_INTERVAL_MS: u32 = 8;
const HOVER_OPEN_DELAY_MS: u32 = 260;
const LEAVE_CLOSE_DELAY_MS: u32 = 220;
const MEDIA_UI_INTERVAL_MS: u32 = 33; // ~30 Hz only while audio is actively playing.
const CLIP_DEBOUNCE_MS: u32 = 65;
const DRAG_OPEN_DELAY_MS: u32 = 120;
const OLED_SHIFT_INTERVAL_MS: u32 = 180_000;
const GP_COMBO_INTERVAL_MS: u32 = 160;
const WHEEL_TAB_DEBOUNCE_MS: u128 = 85;

const OLED_SHIFT_PATTERN: [(f32, f32); 5] = [
    (0.0, 0.0),
    (1.2, 0.6),
    (0.6, 1.4),
    (-1.2, 0.8),
    (-0.8, -1.0),
];

enum AsyncToast {
    Show {
        title: String,
        body: String,
        tv_state: Option<bool>,
    },
}

struct AppState {
    hwnd: HWND,
    backend: RenderBackend,
    model: IslandModel,
    render: RenderEngine,
    media_service: Option<MediaService>,
    storage: Option<Arc<Storage>>,
    clipboard: ClipboardService,
    shelf: ShelfService,
    weather: WeatherService,
    dnd_rx: Option<Receiver<DropEvent>>,
    outgoing_drag: Arc<AtomicBool>,
    drag_candidate: Option<(usize, f32, f32)>,
    drag_started: bool,
    demo_mode: bool,
    demo_games: bool,
    clip_listener_added: bool,
    drop_target_added: bool,
    screen: ScreenRect,
    dpi: f32,
    scale: f32,
    stage_mode: StageMode,
    anim_timer_active: bool,
    media_timer_active: bool,
    hover_open_armed: bool,
    leave_close_armed: bool,
    clip_debounce_armed: bool,
    drag_open_armed: bool,
    oled_timer_active: bool,
    oled_shift_idx: usize,
    gp_combo_armed: bool,
    tracking_leave: bool,
    last_tick: Instant,
    last_media_tick: Instant,
    last_wheel: Instant,
    x_offset_dip: f32,
    // Hito 2 + lazy windows (0 MB when closed)
    settings_win: Option<SettingsWindow>,
    settings_rx: Option<Receiver<SettingsEvent>>,
    gamebar_win: Option<GameBarWindow>,
    gamebar_rx: Option<Receiver<GameBarEvent>>,
    async_rx: Receiver<AsyncToast>,
    async_tx: mpsc::Sender<AsyncToast>,
    game_tracker: Option<GameTracker>,
    gamepad: Option<GamepadInput>,
    profiles: Vec<DisplayAudioProfile>,
    tv_mode_active: bool,
    hotkeys_registered: bool,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    fn new(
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
            drag_started: false,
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
            hover_open_armed: false,
            leave_close_armed: false,
            clip_debounce_armed: false,
            drag_open_armed: false,
            oled_timer_active: false,
            oled_shift_idx: 0,
            gp_combo_armed: false,
            tracking_leave: false,
            last_tick: Instant::now(),
            last_media_tick: Instant::now(),
            last_wheel: Instant::now(),
            x_offset_dip: 0.0,
            settings_win: None,
            settings_rx: None,
            gamebar_win: None,
            gamebar_rx: None,
            async_rx,
            async_tx,
            game_tracker: None,
            gamepad: None,
            profiles: Vec::new(),
            tv_mode_active: false,
            hotkeys_registered: false,
        };
        app.force_stage_geometry(initial_mode);
        app.refresh_telemetry();
        let _ = app.render.render(&app.model, true);
        Ok(app)
    }

    fn ensure_storage(&mut self) -> Option<Arc<Storage>> {
        if self.storage.is_none() {
            self.storage = Storage::open_default().map(Arc::new);
        }
        self.storage.clone()
    }

    fn load_persisted_state(&mut self, theme_override: Option<ThemeId>) {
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

    fn persist_settings(&mut self) {
        if self.demo_mode {
            return;
        }
        let encoded = self.model.settings.to_json();
        if let Some(db) = self.ensure_storage() {
            db.set_setting("app_settings", &encoded);
        }
    }

    fn register_hotkeys(&mut self) {
        if self.hotkeys_registered {
            return;
        }
        let ca = MOD_CONTROL | MOD_ALT;
        let cas: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_SHIFT;
        unsafe {
            let _ = RegisterHotKey(Some(self.hwnd), HK_GAMEBAR, ca, b'G' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), HK_ORB, ca, b'S' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), HK_HDR, cas, b'H' as u32);
        }
        self.hotkeys_registered = true;
    }

    fn unregister_hotkeys(&mut self) {
        if !self.hotkeys_registered {
            return;
        }
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HK_GAMEBAR);
            let _ = UnregisterHotKey(Some(self.hwnd), HK_ORB);
            let _ = UnregisterHotKey(Some(self.hwnd), HK_HDR);
        }
        self.hotkeys_registered = false;
    }

    fn start_media_service(&mut self) {
        if self.media_service.is_none() {
            let svc = MediaService::start(self.hwnd.0 as isize, WM_APP_MEDIA);
            self.media_service = Some(svc);
        }
    }

    fn enable_productivity_hooks(&mut self) {
        if !self.clip_listener_added {
            unsafe {
                self.clip_listener_added = AddClipboardFormatListener(self.hwnd).is_ok();
            }
        }
        if !self.drop_target_added {
            let (tx, rx) = mpsc::channel();
            if register_drop_target(
                self.hwnd,
                WM_APP_DND,
                self.scale,
                tx,
                Arc::clone(&self.outgoing_drag),
            )
            .is_ok()
            {
                self.dnd_rx = Some(rx);
                self.drop_target_added = true;
            }
        }
    }

    fn disable_productivity_hooks(&mut self) {
        if self.clip_listener_added {
            unsafe {
                let _ = RemoveClipboardFormatListener(self.hwnd);
            }
            self.clip_listener_added = false;
        }
        if self.drop_target_added {
            revoke_drop_target(self.hwnd);
            self.dnd_rx = None;
            self.drop_target_added = false;
        }
    }

    fn start_gaming_monitors(&mut self) {
        if self.game_tracker.is_none() && self.model.settings.mod_gaming {
            self.game_tracker = GameTracker::start(self.hwnd.0 as isize, WM_APP_GAME_STATE);
        }
        self.refresh_gamepad_presence();
    }

    fn stop_gaming_monitors(&mut self) {
        self.game_tracker = None;
        if self.gp_combo_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_GP_COMBO);
            }
            self.gp_combo_armed = false;
        }
        self.gamepad = None;
    }

    fn refresh_gamepad_presence(&mut self) {
        if !self.model.settings.mod_gaming {
            if self.gp_combo_armed {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_GP_COMBO);
                }
                self.gp_combo_armed = false;
            }
            self.gamepad = None;
            return;
        }
        if self.gamepad.is_none() {
            self.gamepad = GamepadInput::try_load();
        }
        let connected = self
            .gamepad
            .as_ref()
            .is_some_and(GamepadInput::has_any_connected);
        if connected && !self.gp_combo_armed {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_GP_COMBO, GP_COMBO_INTERVAL_MS, None);
            }
            self.gp_combo_armed = true;
        } else if !connected && self.gp_combo_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_GP_COMBO);
            }
            self.gp_combo_armed = false;
        }
    }

    fn sync_oled_timer(&mut self) {
        let want = self.model.theme == ThemeId::OledPure
            && self.model.settings.oled_care
            && !self.model.in_game_hidden;
        if want && !self.oled_timer_active {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_OLED_SHIFT, OLED_SHIFT_INTERVAL_MS, None);
            }
            self.oled_timer_active = true;
        } else if !want && self.oled_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_OLED_SHIFT);
            }
            self.oled_timer_active = false;
            self.model.oled_shift_dip = (0.0, 0.0);
        }
    }

    fn reload_clipboard_list(&mut self) {
        if self.demo_mode {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            let items = self.clipboard.list_items(&db, self.model.clipboard_filter);
            let max_scroll = items.len().saturating_sub(CLIPBOARD_VISIBLE_ROWS);
            self.model.clipboard_scroll = self.model.clipboard_scroll.min(max_scroll);
            self.model.clipboard_items = items;
        }
    }

    fn sync_shelf_items(&mut self) {
        let items = self.shelf.items.clone();
        let max_scroll = items.len().saturating_sub(SHELF_VISIBLE_TILES);
        self.model.shelf_scroll = self.model.shelf_scroll.min(max_scroll);
        self.model.shelf_items = items;
    }

    fn activate_tab(&mut self, tab: HubTab) {
        self.model.active_tab = tab;
        self.model.hovered_action = None;
        match tab {
            HubTab::Clipboard => {
                self.reload_clipboard_list();
            }
            HubTab::Shelf => {
                if !self.demo_mode {
                    self.sync_shelf_items();
                }
            }
            HubTab::Weather => {
                if !self.demo_mode {
                    if let Some(db) = self.ensure_storage() {
                        let (cached, unit) = self.weather.load_from_storage(&db);
                        self.model.weather_unit = unit;
                        if self.model.weather.is_none() {
                            self.model.weather = cached;
                        }
                        let (clock, _) = local_time_hhmm();
                        let started = self.weather.refresh_if_needed(
                            Some(db),
                            clock,
                            self.hwnd.0 as isize,
                            WM_APP_WEATHER,
                            false,
                        );
                        if started {
                            self.model.weather_loading = true;
                        }
                    }
                }
            }
            HubTab::Home => {}
        }
    }

    fn refresh_telemetry(&mut self) {
        let mem = sample_memory();
        self.model.private_mb = mem.private_mb;
        self.model.ws_mb = mem.working_set_mb;
        self.model.backdrop_mode = self.render.backdrop_mode();
    }

    fn trim_idle_resources(&mut self) {
        self.render.trim_idle();
        if let Some(db) = self.storage.take() {
            db.shrink_memory();
            // Drop cached Arc when no longer needed so SQLite releases idle buffers.
            drop(db);
        }
    }

    fn schedule_minute_timer(&self) {
        let (_text, ms) = local_time_hhmm();
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None);
        }
    }

    fn cancel_hover_timers(&mut self) {
        if self.hover_open_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_HOVER_OPEN);
            }
            self.hover_open_armed = false;
        }
        if self.leave_close_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE);
            }
            self.leave_close_armed = false;
        }
    }

    fn arm_hover_open(&mut self) {
        if self.model.settings.hover_to_open && !self.hover_open_armed {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_HOVER_OPEN, HOVER_OPEN_DELAY_MS, None);
            }
            self.hover_open_armed = true;
        }
    }

    fn arm_leave_close(&mut self) {
        if self.model.settings.auto_close_on_leave
            && !self.leave_close_armed
            && !self.outgoing_drag.load(Ordering::Relaxed)
            && !self.model.drag_active
        {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE, LEAVE_CLOSE_DELAY_MS, None);
            }
            self.leave_close_armed = true;
        }
    }

    fn sync_anim_timer(&mut self) {
        let want = !self.model.in_game_hidden && self.model.needs_animation_timer();
        if want && !self.anim_timer_active {
            self.last_tick = Instant::now();
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_ANIM, ANIM_INTERVAL_MS, None);
            }
            self.anim_timer_active = true;
        } else if !want && self.anim_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
            self.anim_timer_active = false;
        }
    }

    fn sync_media_timer(&mut self) {
        let want = !self.model.in_game_hidden
            && self.model.media.has_media
            && self.model.media.is_playing;
        if want && !self.media_timer_active {
            self.last_media_tick = Instant::now();
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_MEDIA_UI, MEDIA_UI_INTERVAL_MS, None);
            }
            self.media_timer_active = true;
        } else if !want && self.media_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_MEDIA_UI);
            }
            self.media_timer_active = false;
        }
    }

    fn force_stage_geometry(&mut self, mode: StageMode) {
        self.stage_mode = mode;
        let (x, y, phys_w, phys_h) =
            compute_stage_bounds_for_mode(mode, self.screen, self.scale, self.x_offset_dip);
        let (dip_w, dip_h) = stage_size_for_mode(mode);
        self.model.sync_stage_size(dip_w, dip_h);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                phys_w,
                phys_h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        let _ = self.render.resize(phys_w as u32, phys_h as u32, self.dpi);
    }

    fn ensure_stage_mode(&mut self, target: StageMode) {
        if self.stage_mode == target {
            return;
        }
        self.force_stage_geometry(target);
    }

    fn desired_cursor_is_hand(&self) -> bool {
        self.model.hovered
            && (self.model.state != IslandState::Expanded || self.model.hovered_action.is_some())
    }

    fn apply_cursor(&self) {
        let cid = if self.desired_cursor_is_hand() {
            IDC_HAND
        } else {
            IDC_ARROW
        };
        if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
            unsafe {
                SetCursor(Some(cur));
            }
        }
    }

    fn sync_compact_media_width(&mut self) {
        let Some(line) = self.model.active_compact_lyric_line() else {
            return;
        };
        if line == self.model.last_compact_text {
            return;
        }
        let measured = self.render.measure_compact_lyric_width(&line);
        let target_w = compute_compact_media_width(measured);
        self.model.last_compact_text = line;
        self.model.set_compact_media_width(target_w);
        self.sync_anim_timer();
    }

    fn on_media_update(&mut self) {
        let Some(svc) = &self.media_service else {
            return;
        };
        let snap = svc.snapshot();
        let had_media = self.model.media.has_media;
        let has_media = snap.has_media;
        if had_media != has_media && self.model.state == IslandState::Compact && has_media {
            self.ensure_stage_mode(StageMode::TightCompactMedia);
        }
        self.model.apply_media_snapshot(snap);
        self.sync_compact_media_width();
        self.sync_media_timer();
        self.sync_anim_timer();
        if !self.model.in_game_hidden {
            self.render.trim_idle();
            self.refresh_telemetry();
            let _ = self.render.render(&self.model, false);
        }
    }

    fn on_media_ui_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_media_tick).as_secs_f32();
        self.last_media_tick = now;
        if !self.model.media.is_playing || self.model.in_game_hidden {
            self.model.update_audio_aura(dt);
            self.sync_media_timer();
            return;
        }
        self.model.playback_elapsed_sec += dt.clamp(0.0, 0.25);
        if let Some(svc) = &self.media_service {
            self.model.media.audio_bars = svc.audio_bars();
        }
        self.model.update_audio_aura(dt);
        self.sync_compact_media_width();
        let _ = self.render.render(&self.model, false);
    }

    fn on_clipboard_captured(&mut self) {
        if self.demo_mode || !self.model.settings.mod_clipboard || self.clipboard.is_incognito() {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            if let Some(item) = self.clipboard.capture_from_os_clipboard(self.hwnd, &db) {
                self.model.recent_clip = Some(item);
                if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
                    if self.model.active_tab == HubTab::Clipboard {
                        self.reload_clipboard_list();
                    }
                    let _ = self.render.render(&self.model, false);
                }
            }
        }
    }

    fn on_weather_update(&mut self) {
        let (snap, loading, err) = self.weather.state();
        self.model.weather = snap;
        self.model.weather_loading = loading;
        self.model.weather_error = err;
        if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
            let _ = self.render.render(&self.model, false);
        }
    }

    fn on_game_state_changed(&mut self) {
        if !self.model.settings.game_mode_hide_island {
            if self.model.in_game_hidden {
                self.restore_island_from_game();
            }
            return;
        }
        let active_game = self.game_tracker.as_ref().and_then(GameTracker::current_game);
        if active_game.is_some() && !self.model.in_game_hidden {
            self.model.in_game_hidden = true;
            self.cancel_hover_timers();
            self.sync_anim_timer();
            self.sync_media_timer();
            self.sync_oled_timer();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.trim_idle_resources();
        } else if active_game.is_none() && self.model.in_game_hidden {
            self.restore_island_from_game();
        }
    }

    fn restore_island_from_game(&mut self) {
        self.model.in_game_hidden = false;
        self.sync_oled_timer();
        self.sync_media_timer();
        self.sync_anim_timer();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = self.render.render(&self.model, true);
    }

    fn on_dnd_events(&mut self) {
        let events: Vec<DropEvent> = match self.dnd_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        let mut dirty = false;
        for ev in events {
            match ev {
                DropEvent::Enter(x, y) => {
                    self.model.drag_active = true;
                    self.model.drag_pos_dip = Some((x, y));
                    if self.model.state == IslandState::Expanded {
                        self.model.active_tab = HubTab::Shelf;
                    } else if !self.drag_open_armed {
                        unsafe {
                            let _ = SetTimer(
                                Some(self.hwnd),
                                TIMER_DRAG_OPEN,
                                DRAG_OPEN_DELAY_MS,
                                None,
                            );
                        }
                        self.drag_open_armed = true;
                    }
                    dirty = true;
                }
                DropEvent::Over(x, y) => {
                    self.model.drag_active = true;
                    self.model.drag_pos_dip = Some((x, y));
                    dirty = true;
                }
                DropEvent::Leave => {
                    self.cancel_drag_open_timer();
                    self.model.drag_active = false;
                    self.model.drag_pos_dip = None;
                    dirty = true;
                }
                DropEvent::DropFiles(paths, x, y) => {
                    self.cancel_drag_open_timer();
                    let added = self.shelf.add_files(&paths, false);
                    if added > 0 {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
                DropEvent::DropDib(dib, x, y) => {
                    self.cancel_drag_open_timer();
                    if self.shelf.add_dib_image(&dib).is_some() {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
                DropEvent::DropText(text, x, y) => {
                    self.cancel_drag_open_timer();
                    if self.shelf.add_text_snippet(&text).is_some() {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
            }
        }
        if dirty {
            self.sync_anim_timer();
            let _ = self.render.render(&self.model, false);
        }
    }

    fn cancel_drag_open_timer(&mut self) {
        if self.drag_open_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_DRAG_OPEN);
            }
            self.drag_open_armed = false;
        }
    }

    fn finish_drop(&mut self, x: f32, y: f32) {
        self.demo_mode = false;
        self.sync_shelf_items();
        self.model.active_tab = HubTab::Shelf;
        self.model.trigger_drop_burst(Some((x, y)));
        if self.model.state != IslandState::Expanded {
            self.ensure_stage_mode(StageMode::FullStage);
            self.model.transition_to(IslandState::Expanded);
        }
        self.sync_anim_timer();
    }

    fn transition_to(&mut self, next: IslandState) {
        if self.model.in_game_hidden {
            return;
        }
        self.cancel_hover_timers();
        self.ensure_stage_mode(StageMode::FullStage);
        self.model.transition_to(next);
        if next == IslandState::Expanded {
            self.activate_tab(self.model.active_tab);
        }
        self.refresh_telemetry();
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    fn trigger_toast(&mut self, title: &str, subtitle: &str, dur_sec: f32) {
        if self.model.in_game_hidden {
            return;
        }
        self.cancel_hover_timers();
        self.ensure_stage_mode(StageMode::FullStage);
        self.model.trigger_toast(title, subtitle, dur_sec);
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    fn on_anim_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let still_animating = self.model.step(dt);
        let mut should_trim = false;
        if !still_animating {
            if !self.model.hovered {
                let needed = self.model.required_stage_mode();
                if needed != self.stage_mode {
                    self.ensure_stage_mode(needed);
                }
            }
            should_trim = true;
        }
        if should_trim {
            self.trim_idle_resources();
            self.refresh_telemetry();
        }
        let _ = self.render.render(&self.model, true);
        if should_trim {
            self.render.trim_idle();
        }
        self.sync_anim_timer();
    }

    fn on_minute_tick(&mut self) {
        let (text, ms) = local_time_hhmm();
        self.model.clock_text = text;
        if !self.model.in_game_hidden {
            self.refresh_telemetry();
            let _ = self.render.render(&self.model, false);
        }
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None);
        }
    }

    fn on_oled_shift_tick(&mut self) {
        if self.model.theme != ThemeId::OledPure || !self.model.settings.oled_care {
            self.sync_oled_timer();
            return;
        }
        self.oled_shift_idx = (self.oled_shift_idx + 1) % OLED_SHIFT_PATTERN.len();
        self.model.oled_shift_dip = OLED_SHIFT_PATTERN[self.oled_shift_idx];
        if !self.model.in_game_hidden {
            let _ = self.render.render(&self.model, false);
        }
    }

    fn on_async_toast(&mut self) {
        let items: Vec<AsyncToast> = self.async_rx.try_iter().collect();
        for item in items {
            let AsyncToast::Show {
                title,
                body,
                tv_state,
            } = item;
            if let Some(tv_on) = tv_state {
                self.tv_mode_active = tv_on;
                if let Some(ref gb) = self.gamebar_win {
                    gb.set_tv_mode(tv_on, body.clone());
                }
            }
            if let Some(ref sw) = self.settings_win {
                sw.update_state(
                    self.model.settings.clone(),
                    self.profiles.clone(),
                    body.clone(),
                );
            }
            self.trigger_toast(&title, &body, 2.4);
        }
    }

    // ── Lazy Settings Window (0 MB when closed) ────────────────────────────

    fn open_settings_window(&mut self) {
        if let Some(ref sw) = self.settings_win {
            sw.focus();
            return;
        }
        let (tx, rx) = mpsc::channel();
        if let Ok(sw) = SettingsWindow::open(
            self.hwnd,
            WM_APP_SETTINGS,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
            self.model.settings.clone(),
            self.profiles.clone(),
        ) {
            self.settings_win = Some(sw);
            self.settings_rx = Some(rx);
        }
    }

    fn on_settings_events(&mut self) {
        let events: Vec<SettingsEvent> = match self.settings_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in events {
            match ev {
                SettingsEvent::Closed => {
                    self.settings_win = None;
                    self.settings_rx = None;
                    self.trim_idle_resources();
                }
                SettingsEvent::Action(act) => self.handle_settings_action(act),
            }
        }
    }

    fn handle_settings_action(&mut self, act: SettingsAction) {
        let mut status = String::new();
        let mut persist = true;
        match act {
            SettingsAction::SetTheme(theme) => {
                self.model.settings.theme = theme;
                self.model.theme = theme;
                self.sync_oled_timer();
            }
            SettingsAction::ToggleShowLyrics => {
                self.model.settings.show_lyrics = !self.model.settings.show_lyrics;
                self.model.last_compact_text.clear();
                self.sync_compact_media_width();
            }
            SettingsAction::ToggleAudioWaves => {
                self.model.settings.audio_reactive_waves = !self.model.settings.audio_reactive_waves;
            }
            SettingsAction::CycleAuraIntensity => {
                self.model.settings.cycle_aura_intensity();
            }
            SettingsAction::ToggleHoverOpen => {
                self.model.settings.hover_to_open = !self.model.settings.hover_to_open;
            }
            SettingsAction::ToggleAutoClose => {
                self.model.settings.auto_close_on_leave = !self.model.settings.auto_close_on_leave;
            }
            SettingsAction::ToggleOledCare => {
                self.model.settings.oled_care = !self.model.settings.oled_care;
                self.sync_oled_timer();
            }
            SettingsAction::ToggleGameHide => {
                self.model.settings.game_mode_hide_island = !self.model.settings.game_mode_hide_island;
                if !self.model.settings.game_mode_hide_island && self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
            }
            SettingsAction::ToggleHaptics => {
                self.model.settings.gamepad_haptics = !self.model.settings.gamepad_haptics;
            }
            SettingsAction::CycleClipTexts => {
                self.model.settings.clipboard_max_texts = match self.model.settings.clipboard_max_texts {
                    0..=19 => 30,
                    20..=44 => 60,
                    45..=89 => 120,
                    _ => 15,
                };
            }
            SettingsAction::CycleClipImages => {
                self.model.settings.clipboard_max_images = match self.model.settings.clipboard_max_images {
                    0..=7 => 10,
                    8..=14 => 20,
                    15..=29 => 40,
                    _ => 5,
                };
            }
            SettingsAction::ToggleModClipboard => {
                self.model.settings.mod_clipboard = !self.model.settings.mod_clipboard;
            }
            SettingsAction::ToggleModShelf => {
                self.model.settings.mod_shelf = !self.model.settings.mod_shelf;
            }
            SettingsAction::ToggleModWeather => {
                self.model.settings.mod_weather = !self.model.settings.mod_weather;
            }
            SettingsAction::ToggleModGaming => {
                self.model.settings.mod_gaming = !self.model.settings.mod_gaming;
                if self.model.settings.mod_gaming {
                    self.start_gaming_monitors();
                } else {
                    self.stop_gaming_monitors();
                }
            }
            SettingsAction::ToggleModOtp => {
                self.model.settings.mod_otp = !self.model.settings.mod_otp;
            }
            SettingsAction::ToggleModDiscord => {
                self.model.settings.mod_discord = !self.model.settings.mod_discord;
            }
            SettingsAction::ToggleHdrAll => {
                persist = false;
                self.spawn_hdr_toggle();
                status = "Alternando HDR...".into();
            }
            SettingsAction::CaptureProfile => {
                let n = self.profiles.len() + 1;
                let id = format!("profile_{}", unix_now_sec());
                let name = format!("Perfil {n}");
                let prof = capture_current_profile(&id, &name);
                self.profiles.push(prof);
                if let Some(db) = self.ensure_storage() {
                    save_profiles(&db, &self.profiles);
                }
                status = format!("Guardado «{name}»");
            }
            SettingsAction::ApplyProfile(idx) => {
                persist = false;
                if let Some(p) = self.profiles.get(idx).cloned() {
                    let is_tv = !self.model.settings.tv_profile_id.is_empty()
                        && p.id == self.model.settings.tv_profile_id;
                    self.spawn_apply_profile(p, Some(is_tv));
                    status = "Aplicando perfil...".into();
                }
            }
            SettingsAction::SetTvProfile(idx) => {
                if let Some(p) = self.profiles.get(idx) {
                    self.model.settings.tv_profile_id = p.id.clone();
                    status = format!("«{}» marcado como TV", p.name);
                }
            }
            SettingsAction::SetDesktopProfile(idx) => {
                if let Some(p) = self.profiles.get(idx) {
                    self.model.settings.desktop_profile_id = p.id.clone();
                    status = format!("«{}» marcado como Escritorio", p.name);
                }
            }
            SettingsAction::DeleteProfile(idx) => {
                if idx < self.profiles.len() {
                    let removed = self.profiles.remove(idx);
                    if self.model.settings.tv_profile_id == removed.id {
                        self.model.settings.tv_profile_id.clear();
                    }
                    if self.model.settings.desktop_profile_id == removed.id {
                        self.model.settings.desktop_profile_id.clear();
                    }
                    if let Some(db) = self.ensure_storage() {
                        save_profiles(&db, &self.profiles);
                    }
                    status = format!("Eliminado «{}»", removed.name);
                }
            }
            SettingsAction::OpenGameBar => {
                persist = false;
                self.toggle_gamebar(GameBarTab::Utilities);
            }
            SettingsAction::Close | SettingsAction::Minimize | SettingsAction::SelectSection(_) => {
                persist = false;
            }
        }
        if persist {
            self.persist_settings();
        }
        if let Some(ref sw) = self.settings_win {
            sw.update_state(
                self.model.settings.clone(),
                self.profiles.clone(),
                status,
            );
        }
        if !self.model.in_game_hidden {
            self.refresh_telemetry();
            let _ = self.render.render(&self.model, true);
        }
    }

    // ── Lightweight 2-Tab Game Bar (0 MB when closed) ────────────────────────

    fn toggle_gamebar(&mut self, start_tab: GameBarTab) {
        if let Some(gb) = self.gamebar_win.take() {
            gb.close();
            self.gamebar_rx = None;
            return;
        }
        let tv_label = self
            .profiles
            .iter()
            .find(|p| p.id == self.model.settings.tv_profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let game_name = self
            .game_tracker
            .as_ref()
            .and_then(GameTracker::current_game)
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        if let Ok(gb) = GameBarWindow::open(
            self.hwnd,
            WM_APP_GAMEBAR,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
            self.model.theme,
            start_tab,
            self.tv_mode_active,
            tv_label,
            game_name,
            self.model.settings.playnite_path.clone(),
            self.model.settings.gamepad_haptics,
            self.demo_games,
        ) {
            self.gamebar_win = Some(gb);
            self.gamebar_rx = Some(rx);
        }
    }

    fn on_gamebar_events(&mut self) {
        let events: Vec<GameBarEvent> = match self.gamebar_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in events {
            match ev {
                GameBarEvent::Closed => {
                    self.gamebar_win = None;
                    self.gamebar_rx = None;
                    self.trim_idle_resources();
                }
                GameBarEvent::ToggleTvMode => self.toggle_tv_mode(),
                GameBarEvent::StatusToast(title, body) => {
                    self.trigger_toast(&title, &body, 2.2);
                }
            }
        }
    }

    fn toggle_tv_mode(&mut self) {
        if self.demo_games {
            self.tv_mode_active = !self.tv_mode_active;
            let msg = if self.tv_mode_active {
                "Modo TV activo (demo)"
            } else {
                "Escritorio activo (demo)"
            };
            if let Some(ref gb) = self.gamebar_win {
                gb.set_tv_mode(self.tv_mode_active, msg.into());
            }
            return;
        }
        let target_id = if self.tv_mode_active {
            &self.model.settings.desktop_profile_id
        } else {
            &self.model.settings.tv_profile_id
        };
        let profile = self
            .profiles
            .iter()
            .find(|p| !target_id.is_empty() && p.id == *target_id)
            .cloned()
            .or_else(|| {
                if self.tv_mode_active {
                    self.profiles.first().cloned()
                } else {
                    self.profiles.iter().find(|p| {
                        let low = p.name.to_ascii_lowercase();
                        low.contains("tv") || low.contains("tele") || low.contains("sala")
                    }).cloned()
                }
            });
        let Some(prof) = profile else {
            let msg = "Configura perfiles TV/Escritorio en Configuración";
            if let Some(ref gb) = self.gamebar_win {
                gb.set_tv_mode(self.tv_mode_active, msg.into());
            }
            self.trigger_toast("Modo TV", msg, 2.6);
            return;
        };
        let next_tv = !self.tv_mode_active;
        self.spawn_apply_profile(prof, Some(next_tv));
    }

    fn spawn_apply_profile(&self, profile: DisplayAudioProfile, next_tv: Option<bool>) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = apply_profile(&profile);
            let _ = tx.send(AsyncToast::Show {
                title: if ok { "Pantalla".into() } else { "Error pantalla".into() },
                body: msg,
                tv_state: ok.then_some(next_tv).flatten(),
            });
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_ASYNC_TOAST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn spawn_hdr_toggle(&self) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = toggle_monitor_hdr(None);
            let _ = tx.send(AsyncToast::Show {
                title: if ok { "HDR".into() } else { "HDR no disponible".into() },
                body: msg,
                tv_state: None,
            });
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_ASYNC_TOAST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    // ── Hit-Testing & Pointer Input ────────────────────────────────────────

    fn hit_test_current_hub(&self, px: f32, py: f32) -> Option<ExpandedAction> {
        let pill = self.model.current_pill();
        hit_test_expanded_hub(
            pill.rect,
            self.model.active_tab,
            self.model.media.has_media,
            self.model.recent_clip.is_some(),
            self.model.visible_clipboard_count(),
            self.model.visible_shelf_count(),
            px,
            py,
        )
    }

    fn on_mouse_down(&mut self, px_phys: f32, py_phys: f32) {
        self.drag_candidate = None;
        self.drag_started = false;
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Shelf {
            let px = px_phys / self.scale;
            let py = py_phys / self.scale;
            if let Some(ExpandedAction::ShelfTile(vis_idx)) = self.hit_test_current_hub(px, py) {
                let abs_idx = self.model.shelf_scroll + vis_idx;
                if abs_idx < self.model.shelf_items.len() {
                    self.drag_candidate = Some((abs_idx, px, py));
                }
            }
        }
    }

    fn on_mouse_dblclk(&mut self, px_phys: f32, py_phys: f32) {
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Shelf {
            let px = px_phys / self.scale;
            let py = py_phys / self.scale;
            let layout = ShelfLayout::for_pill(self.model.current_pill().rect);
            let count = self.model.visible_shelf_count();
            for (i, tr) in layout.tiles.iter().enumerate().take(count) {
                if rounded_rect_contains(tr.tile_rect, 11.0, px, py) {
                    let abs_idx = self.model.shelf_scroll + i;
                    if let Some(item) = self.model.shelf_items.get(abs_idx) {
                        ShelfService::open_item(&item.path);
                    }
                    break;
                }
            }
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.model.state != IslandState::Expanded {
            return;
        }
        let step_up = delta > 0;
        let in_header = self.model.cursor_dip.is_some_and(|(cx, cy)| {
            ExpandedHeaderLayout::for_pill(self.model.current_pill().rect)
                .header_band
                .contains(cx, cy)
        });
        if in_header || matches!(self.model.active_tab, HubTab::Home | HubTab::Weather) {
            if self.last_wheel.elapsed().as_millis() >= WHEEL_TAB_DEBOUNCE_MS {
                self.last_wheel = Instant::now();
                let next = self.model.active_tab.step(if step_up { -1 } else { 1 });
                self.activate_tab(next);
                let _ = self.render.render(&self.model, false);
            }
            return;
        }
        match self.model.active_tab {
            HubTab::Clipboard => {
                let max_scroll = self
                    .model
                    .clipboard_items
                    .len()
                    .saturating_sub(CLIPBOARD_VISIBLE_ROWS);
                if step_up {
                    self.model.clipboard_scroll = self.model.clipboard_scroll.saturating_sub(1);
                } else {
                    self.model.clipboard_scroll = (self.model.clipboard_scroll + 1).min(max_scroll);
                }
                let _ = self.render.render(&self.model, false);
            }
            HubTab::Shelf => {
                let max_scroll = self
                    .model
                    .shelf_items
                    .len()
                    .saturating_sub(SHELF_VISIBLE_TILES);
                if step_up {
                    self.model.shelf_scroll = self.model.shelf_scroll.saturating_sub(1);
                } else {
                    self.model.shelf_scroll = (self.model.shelf_scroll + 1).min(max_scroll);
                }
                let _ = self.render.render(&self.model, false);
            }
            HubTab::Home | HubTab::Weather => {}
        }
    }

    fn on_mouse_move(&mut self, px_phys: f32, py_phys: f32) {
        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_leave = true;
        }
        let px = px_phys / self.scale;
        let py = py_phys / self.scale;

        if let Some((abs_idx, sx, sy)) = self.drag_candidate {
            if (px - sx).abs() + (py - sy).abs() > 7.0 {
                self.drag_candidate = None;
                self.drag_started = true;
                if let Some(item) = self.model.shelf_items.get(abs_idx).cloned() {
                    self.cancel_hover_timers();
                    self.outgoing_drag.store(true, Ordering::Relaxed);
                    let snippet =
                        (item.kind == ShelfKind::Text).then_some(item.preview_text.as_str());
                    let _ = start_shelf_drag_out(Path::new(&item.path), snippet);
                    self.outgoing_drag.store(false, Ordering::Relaxed);
                    self.tracking_leave = false;
                }
                return;
            }
        }

        let pill = self.model.current_pill();
        let inside = rounded_rect_contains(pill.rect, pill.radius, px, py);

        if inside {
            let prev_hand = self.desired_cursor_is_hand();
            self.model.cursor_dip = Some((px, py));
            self.model.hovered_action = if self.model.state == IslandState::Expanded {
                self.hit_test_current_hub(px, py)
            } else {
                None
            };
            if self.leave_close_armed {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE);
                }
                self.leave_close_armed = false;
            }
            if !self.model.hovered {
                self.model.set_hovered(true);
                self.refresh_telemetry();
                if self.model.state == IslandState::Compact {
                    self.arm_hover_open();
                }
                self.sync_anim_timer();
            }
            if self.desired_cursor_is_hand() != prev_hand {
                self.apply_cursor();
            }
            let _ = self.render.render(&self.model, false);
        } else if self.model.hovered {
            self.on_cursor_exited_pill();
            self.apply_cursor();
        }
    }

    fn on_cursor_exited_pill(&mut self) {
        self.model.set_hovered(false);
        if self.hover_open_armed {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_HOVER_OPEN);
            }
            self.hover_open_armed = false;
        }
        if self.model.state == IslandState::Expanded {
            self.arm_leave_close();
        }
        self.sync_anim_timer();
        let _ = self.render.render(&self.model, false);
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        self.drag_candidate = None;
        if self.model.hovered {
            self.on_cursor_exited_pill();
        }
    }

    fn on_left_click(&mut self, px_phys: f32, py_phys: f32) {
        self.drag_candidate = None;
        if self.drag_started {
            self.drag_started = false;
            return;
        }
        let px = px_phys / self.scale;
        let py = py_phys / self.scale;
        let pill = self.model.current_pill();
        if !rounded_rect_contains(pill.rect, pill.radius, px, py) {
            return;
        }
        match self.model.state {
            IslandState::Compact | IslandState::Orb | IslandState::Toast => {
                self.transition_to(IslandState::Expanded);
            }
            IslandState::Expanded => {
                if let Some(action) = self.hit_test_current_hub(px, py) {
                    self.dispatch_expanded_action(action);
                    self.refresh_telemetry();
                    let _ = self.render.render(&self.model, true);
                    self.sync_anim_timer();
                } else {
                    self.transition_to(IslandState::Compact);
                }
            }
        }
    }

    fn send_clip_item_to_shelf(&mut self, item: &ClipboardItem) -> bool {
        let added = match item.kind {
            ClipboardItemKind::Image => {
                let p = Path::new(&item.image_path);
                if p.exists() {
                    self.shelf.add_files(&[p.to_path_buf()], true) > 0
                } else {
                    false
                }
            }
            ClipboardItemKind::Text => self.shelf.add_text_snippet(&item.content_text).is_some(),
        };
        if added {
            self.demo_mode = false;
            self.sync_shelf_items();
            self.model.active_tab = HubTab::Shelf;
            self.model.trigger_drop_burst(None);
        }
        added
    }

    fn dispatch_expanded_action(&mut self, action: ExpandedAction) {
        match action {
            ExpandedAction::SelectTab(tab) => self.activate_tab(tab),
            ExpandedAction::OpenGameBar => self.toggle_gamebar(GameBarTab::Utilities),
            ExpandedAction::OpenSettings => self.open_settings_window(),
            ExpandedAction::MediaPrev => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::PrevTrack);
                }
            }
            ExpandedAction::MediaPlayPause => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::TogglePlayPause);
                }
            }
            ExpandedAction::MediaNext => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::NextTrack);
                }
            }
            ExpandedAction::MediaFocusApp => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::FocusApp);
                }
            }
            ExpandedAction::MediaSeek(permille) => {
                if self.model.media.duration_ms > 0 {
                    let pos_ms = (permille as u64 * self.model.media.duration_ms) / 1000;
                    self.model.playback_anchor_ms = pos_ms;
                    self.model.playback_elapsed_sec = 0.0;
                    if let Some(svc) = &self.media_service {
                        svc.send_command(MediaCommand::Seek(pos_ms));
                    }
                    self.sync_compact_media_width();
                }
            }
            ExpandedAction::HomeWeatherClick => self.activate_tab(HubTab::Weather),
            ExpandedAction::HomeOpenShelf => self.activate_tab(HubTab::Shelf),
            ExpandedAction::HomeOpenClipboard => self.activate_tab(HubTab::Clipboard),
            ExpandedAction::HomeCopyRecentClip => {
                if let Some(item) = self.model.recent_clip.clone() {
                    if self.clipboard.copy_item_to_clipboard(self.hwnd, &item) {
                        self.trigger_toast("Portapapeles", "Copiado al sistema", 1.8);
                    }
                }
            }
            ExpandedAction::HomeRecentClipToShelf => {
                if let Some(item) = self.model.recent_clip.take() {
                    let _ = self.send_clip_item_to_shelf(&item);
                }
            }
            ExpandedAction::HomeDismissRecentClip => {
                self.model.recent_clip = None;
            }
            ExpandedAction::ClipSetFilter(filter) => {
                self.model.clipboard_filter = filter;
                self.model.clipboard_scroll = 0;
                self.reload_clipboard_list();
            }
            ExpandedAction::ClipToggleIncognito => {
                let incog = self.clipboard.toggle_incognito();
                self.model.clipboard_incognito = incog;
            }
            ExpandedAction::ClipClearUnpinned => {
                if self.demo_mode {
                    self.model.clipboard_items.retain(|i| i.pinned);
                } else if let Some(db) = self.ensure_storage() {
                    self.clipboard.clear_unpinned(&db);
                    self.reload_clipboard_list();
                }
            }
            ExpandedAction::ClipCopy(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get(abs_idx).cloned() {
                    if self.clipboard.copy_item_to_clipboard(self.hwnd, &item) {
                        self.trigger_toast("Portapapeles", "Copiado al sistema", 1.8);
                    }
                }
            }
            ExpandedAction::ClipTogglePin(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get_mut(abs_idx) {
                    let id = item.id;
                    if self.demo_mode {
                        item.pinned = !item.pinned;
                    } else if let Some(db) = self.ensure_storage() {
                        self.clipboard.toggle_pin(&db, id);
                        self.reload_clipboard_list();
                    }
                }
            }
            ExpandedAction::ClipSendToShelf(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get(abs_idx).cloned() {
                    let _ = self.send_clip_item_to_shelf(&item);
                }
            }
            ExpandedAction::ClipDelete(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if abs_idx < self.model.clipboard_items.len() {
                    let id = self.model.clipboard_items[abs_idx].id;
                    if self.demo_mode {
                        self.model.clipboard_items.remove(abs_idx);
                    } else if let Some(db) = self.ensure_storage() {
                        self.clipboard.delete_item(&db, id);
                        self.reload_clipboard_list();
                    }
                }
            }
            ExpandedAction::ShelfPaste => {
                if let Some(data) = ClipboardService::read_clipboard_for_shelf(self.hwnd) {
                    let added = match data {
                        ShelfPasteData::Files(paths) => self.shelf.add_files(&paths, false) > 0,
                        ShelfPasteData::ImagePng(png) => {
                            self.shelf.add_png_image(&png, "Pegado").is_some()
                        }
                        ShelfPasteData::Text(text) => {
                            self.shelf.add_text_snippet(&text).is_some()
                        }
                    };
                    if added {
                        self.demo_mode = false;
                        self.sync_shelf_items();
                        self.model.trigger_drop_burst(None);
                    }
                }
            }
            ExpandedAction::ShelfClearAll => {
                self.shelf.clear_all();
                self.model.shelf_items.clear();
                self.model.shelf_scroll = 0;
            }
            ExpandedAction::ShelfRemove(vis_idx) => {
                let abs_idx = self.model.shelf_scroll + vis_idx;
                if self.demo_mode {
                    if abs_idx < self.model.shelf_items.len() {
                        self.model.shelf_items.remove(abs_idx);
                    }
                } else {
                    self.shelf.remove_at(abs_idx);
                    self.sync_shelf_items();
                }
            }
            ExpandedAction::ShelfTile(_) => {}
            ExpandedAction::WeatherToggleUnit => {
                let next = self.model.weather_unit.toggle();
                self.model.weather_unit = next;
                if !self.demo_mode {
                    if let Some(db) = self.ensure_storage() {
                        self.weather.save_unit(&db, next);
                    }
                }
            }
            ExpandedAction::WeatherRefresh => {
                self.demo_mode = false;
                let db = self.ensure_storage();
                let (clock, _) = local_time_hhmm();
                if self.weather.refresh_if_needed(
                    db,
                    clock,
                    self.hwnd.0 as isize,
                    WM_APP_WEATHER,
                    true,
                ) {
                    self.model.weather_loading = true;
                }
            }
            other => {
                let prev_state = self.model.state;
                self.model.handle_expanded_action(other);
                if self.model.state != prev_state {
                    self.cancel_hover_timers();
                    self.ensure_stage_mode(StageMode::FullStage);
                }
            }
        }
    }

    fn on_command(&mut self, cmd: usize) {
        match cmd {
            CMD_TOGGLE_EXPAND => {
                if self.model.state == IslandState::Expanded {
                    self.transition_to(IslandState::Compact);
                } else {
                    self.transition_to(IslandState::Expanded);
                }
            }
            CMD_MODE_ORB => self.transition_to(IslandState::Orb),
            CMD_OPEN_GAMEBAR => self.toggle_gamebar(GameBarTab::Utilities),
            CMD_OPEN_SETTINGS => self.open_settings_window(),
            CMD_TOGGLE_HDR => self.spawn_hdr_toggle(),
            CMD_THEME_GLASS => {
                self.model.theme = ThemeId::LiquidGlass;
                self.model.settings.theme = ThemeId::LiquidGlass;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_AURA => {
                self.model.theme = ThemeId::AlbumAura;
                self.model.settings.theme = ThemeId::AlbumAura;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_OLED => {
                self.model.theme = ThemeId::OledPure;
                self.model.settings.theme = ThemeId::OledPure;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_QUIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }

    fn on_dpi_changed(&mut self, new_dpi: f32) {
        self.dpi = new_dpi.max(48.0);
        self.scale = (self.dpi / 96.0).max(0.5);
        self.screen = primary_monitor_metrics().screen;
        self.force_stage_geometry(self.stage_mode);
        let _ = self.render.render(&self.model, true);
    }
}

fn create_island_hwnd(x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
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
            WM_APP_MEDIA => {
                app.on_media_update();
                return LRESULT(0);
            }
            WM_APP_WEATHER => {
                app.on_weather_update();
                return LRESULT(0);
            }
            WM_APP_DND => {
                app.on_dnd_events();
                return LRESULT(0);
            }
            WM_APP_SETTINGS => {
                app.on_settings_events();
                return LRESULT(0);
            }
            WM_APP_GAMEBAR => {
                app.on_gamebar_events();
                return LRESULT(0);
            }
            WM_APP_GAME_STATE => {
                app.on_game_state_changed();
                return LRESULT(0);
            }
            WM_APP_ASYNC_TOAST => {
                app.on_async_toast();
                return LRESULT(0);
            }
            WM_DEVICECHANGE_MSG => {
                app.refresh_gamepad_presence();
                return LRESULT(0);
            }
            WM_HOTKEY_MSG => {
                match wparam.0 as i32 {
                    HK_GAMEBAR => app.toggle_gamebar(GameBarTab::Utilities),
                    HK_ORB => app.transition_to(IslandState::Orb),
                    HK_HDR => app.spawn_hdr_toggle(),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_CLIPBOARDUPDATE_MSG => {
                if !app.clipboard.is_incognito()
                    && app.model.settings.mod_clipboard
                    && !app.demo_mode
                    && !app.clip_debounce_armed
                {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_CLIP_DEBOUNCE, CLIP_DEBOUNCE_MS, None);
                    }
                    app.clip_debounce_armed = true;
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_ANIM => app.on_anim_tick(),
                    TIMER_MINUTE => app.on_minute_tick(),
                    TIMER_MEDIA_UI => app.on_media_ui_tick(),
                    TIMER_OLED_SHIFT => app.on_oled_shift_tick(),
                    TIMER_GP_COMBO => {
                        if app.gamebar_win.is_none() {
                            if let Some(ref mut gp) = app.gamepad {
                                if gp.poll_combo() {
                                    app.toggle_gamebar(GameBarTab::Utilities);
                                }
                            }
                        }
                    }
                    TIMER_CLIP_DEBOUNCE => {
                        app.clip_debounce_armed = false;
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_CLIP_DEBOUNCE) };
                        app.on_clipboard_captured();
                    }
                    TIMER_DRAG_OPEN => {
                        app.drag_open_armed = false;
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_DRAG_OPEN) };
                        if app.model.drag_active && app.model.state != IslandState::Expanded {
                            app.model.active_tab = HubTab::Shelf;
                            app.transition_to(IslandState::Expanded);
                        }
                    }
                    TIMER_HOVER_OPEN => {
                        app.hover_open_armed = false;
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_HOVER_OPEN) };
                        if app.model.hovered && app.model.state == IslandState::Compact {
                            app.transition_to(IslandState::Expanded);
                        }
                    }
                    TIMER_LEAVE_CLOSE => {
                        app.leave_close_armed = false;
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_LEAVE_CLOSE) };
                        if !app.model.hovered
                            && !app.model.drag_active
                            && !app.outgoing_drag.load(Ordering::Relaxed)
                            && app.model.state == IslandState::Expanded
                        {
                            app.transition_to(IslandState::Compact);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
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
            WM_MOUSELEAVE_MSG => {
                app.on_mouse_leave();
                return LRESULT(0);
            }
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
            WM_COMMAND => {
                let cmd = wparam.0 & 0xFFFF;
                app.on_command(cmd);
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f32;
                app.on_dpi_changed(new_dpi);
                return LRESULT(0);
            }
            WM_DESTROY => {
                for tid in [
                    TIMER_ANIM,
                    TIMER_MINUTE,
                    TIMER_HOVER_OPEN,
                    TIMER_LEAVE_CLOSE,
                    TIMER_MEDIA_UI,
                    TIMER_CLIP_DEBOUNCE,
                    TIMER_DRAG_OPEN,
                    TIMER_OLED_SHIFT,
                    TIMER_GP_COMBO,
                ] {
                    let _ = unsafe { KillTimer(Some(hwnd), tid) };
                }
                if let Some(sw) = app.settings_win.take() {
                    sw.close();
                }
                if let Some(gb) = app.gamebar_win.take() {
                    gb.close();
                }
                app.stop_gaming_monitors();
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

fn synthetic_media_snapshot() -> MediaSnapshot {
    let dim = 64u32;
    let mut pbgra = vec![0u8; (dim * dim * 4) as usize];
    for y in 0..dim {
        for x in 0..dim {
            let idx = ((y * dim + x) * 4) as usize;
            let r = 180 + (x * 75 / dim) as u8;
            let g = 40 + (y * 110 / dim) as u8;
            let b = 140 + ((dim - x) * 80 / dim) as u8;
            pbgra[idx] = b;
            pbgra[idx + 1] = g;
            pbgra[idx + 2] = r;
            pbgra[idx + 3] = 255;
        }
    }
    let aura = extract_dominant_color(&pbgra);
    let palette = extract_aura_palette(&pbgra);
    let wash = build_aura_wash(&pbgra, dim, dim, 999);
    MediaSnapshot {
        has_media: true,
        is_playing: true,
        title: "All I Need".into(),
        artist: "Radiohead".into(),
        album: "In Rainbows".into(),
        source_app_id: "Spotify.exe".into(),
        position_ms: 42_000,
        duration_ms: 229_000,
        aura_color: aura,
        aura_palette: palette,
        aura_wash: wash,
        artwork: Some(MediaArtwork {
            id: 999,
            width: dim,
            height: dim,
            pbgra,
        }),
        lyrics: parse_lrc(
            "[00:35.00]I only stick with you because there are no others\n[00:52.00]You are all I need",
        ),
        lyrics_track_key: "radiohead|all i need".into(),
        audio_bars: [0.68, 0.90, 0.72, 0.86, 0.58],
    }
}

fn populate_synthetic_productivity(model: &mut IslandModel) {
    let recent = ClipboardItem {
        id: 1,
        kind: ClipboardItemKind::Text,
        content_text: "https://github.com/ZermeAbraham/Ailand".into(),
        image_path: String::new(),
        content_hash: "demo1".into(),
        width: 0,
        height: 0,
        pinned: true,
        created_at: 1_700_000_400,
    };
    model.recent_clip = Some(recent.clone());
    model.clipboard_items = vec![
        recent,
        ClipboardItem {
            id: 2,
            kind: ClipboardItemKind::Image,
            content_text: "Imagen 1920×1080 px".into(),
            image_path: String::new(),
            content_hash: "demo2".into(),
            width: 1920,
            height: 1080,
            pinned: false,
            created_at: 1_700_000_300,
        },
        ClipboardItem {
            id: 3,
            kind: ClipboardItemKind::Text,
            content_text: "cargo clippy --workspace --all-targets -- -D warnings".into(),
            image_path: String::new(),
            content_hash: "demo3".into(),
            width: 0,
            height: 0,
            pinned: false,
            created_at: 1_700_000_200,
        },
        ClipboardItem {
            id: 4,
            kind: ClipboardItemKind::Text,
            content_text: "Reunión de arquitectura hoy a las 16:00 — revisar Hito 2".into(),
            image_path: String::new(),
            content_hash: "demo4".into(),
            width: 0,
            height: 0,
            pinned: false,
            created_at: 1_700_000_100,
        },
    ];

    model.shelf_items = vec![
        ShelfItem {
            id: "d1".into(),
            kind: ShelfKind::Folder,
            name: "Releases_v5".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 0,
            temporary: false,
        },
        ShelfItem {
            id: "d2".into(),
            kind: ShelfKind::Image,
            name: "mockup_glass.png".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 428_500,
            temporary: false,
        },
        ShelfItem {
            id: "d3".into(),
            kind: ShelfKind::File,
            name: "Especificacion.pdf".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 2_140_000,
            temporary: false,
        },
        ShelfItem {
            id: "d4".into(),
            kind: ShelfKind::Text,
            name: "Nota_rapida.txt".into(),
            path: String::new(),
            preview_text: "Idea: micro-blur nativo en DWM".into(),
            size_bytes: 128,
            temporary: true,
        },
        ShelfItem {
            id: "d5".into(),
            kind: ShelfKind::File,
            name: "ailand-rust.zip".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 342_000,
            temporary: false,
        },
    ];

    model.weather = Some(WeatherSnapshot {
        city: "Ciudad de México".into(),
        region: "CDMX, México".into(),
        latitude: 19.4326,
        longitude: -99.1332,
        temp_c: 23,
        feels_like_c: 22,
        humidity: 44,
        wind_kmh: 14,
        is_day: true,
        code: 2,
        condition: "Parcialmente nublado".into(),
        hourly: vec![
            WeatherHour { hour: "14:00".into(), temp_c: 23, code: 2, is_day: true },
            WeatherHour { hour: "15:00".into(), temp_c: 24, code: 1, is_day: true },
            WeatherHour { hour: "16:00".into(), temp_c: 23, code: 2, is_day: true },
            WeatherHour { hour: "17:00".into(), temp_c: 21, code: 3, is_day: true },
            WeatherHour { hour: "18:00".into(), temp_c: 19, code: 61, is_day: false },
            WeatherHour { hour: "19:00".into(), temp_c: 17, code: 0, is_day: false },
        ],
        daily: vec![
            WeatherDay { day: "Hoy".into(), date: "2026-12-26".into(), code: 2, max_c: 24, min_c: 11, rain_prob: 20 },
            WeatherDay { day: "Dom".into(), date: "2026-12-27".into(), code: 0, max_c: 25, min_c: 12, rain_prob: 5 },
            WeatherDay { day: "Lun".into(), date: "2026-12-28".into(), code: 61, max_c: 20, min_c: 10, rain_prob: 70 },
            WeatherDay { day: "Mar".into(), date: "2026-12-29".into(), code: 95, max_c: 19, min_c: 9, rain_prob: 85 },
            WeatherDay { day: "Mié".into(), date: "2026-12-30".into(), code: 1, max_c: 23, min_c: 11, rain_prob: 10 },
        ],
        updated_at: 1_700_000_000,
        updated_str: "14:25".into(),
        offline: false,
    });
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
        }
    }
}

/// Top-level native Ailand host runner.
pub struct IslandApp;

impl IslandApp {
    /// Starts the interactive island message loop with event-driven SMTC, Clipboard, DnD,
    /// lazy Weather, Settings window, lightweight 2-tab Game Bar, and Gaming monitors.
    pub fn run(opts: RunOptions) -> Result<()> {
        enable_per_monitor_dpi();
        let _ole = OleGuard::init()?;
        let metrics = primary_monitor_metrics();
        let mode = if opts.start_expanded {
            StageMode::FullStage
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
            populate_synthetic_productivity(&mut state.model);
        } else {
            state.load_persisted_state(opts.start_theme);
        }
        if opts.demo_media {
            let snap = synthetic_media_snapshot();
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
            state.start_gaming_monitors();
        }
        state.register_hotkeys();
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
        if opts.open_gamebar {
            state.toggle_gamebar(opts.gamebar_tab);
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

    /// Executes a deterministic GPU + DirectComposition + Media/Productivity/Hito2 smoke test.
    pub fn run_smoke_test(backend: RenderBackend) -> Result<String> {
        enable_per_monitor_dpi();
        let _ole = OleGuard::init()?;
        let metrics = primary_monitor_metrics();
        let (x, y, w, h) = compute_stage_bounds_for_mode(
            StageMode::TightCompact,
            metrics.screen,
            metrics.scale,
            0.0,
        );
        let hwnd = create_island_hwnd(x, y, w, h)?;

        let mut state = AppState::new(
            hwnd,
            metrics.screen,
            metrics.dpi,
            metrics.scale,
            backend,
            false,
            ThemeId::LiquidGlass,
            HubTab::Home,
        )?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        let backdrop = state.render.backdrop_mode();
        let backend_name = state.render.backend_name();
        let mut frames = 0u32;
        let mut render_ns: u128 = 0;

        let mut timed_render = |st: &mut AppState| -> Result<()> {
            let t0 = Instant::now();
            st.render.render(&st.model, false)?;
            render_ns += t0.elapsed().as_nanos();
            frames += 1;
            Ok(())
        };

        // Idle compact frame + hover pop bounce
        timed_render(&mut state)?;
        state.model.set_hovered(true);
        state.model.step(1.0 / 60.0);
        timed_render(&mut state)?;

        // Synthetic media + AlbumAura wash + single-line Nusa lyric + dynamic pill width
        state.ensure_stage_mode(StageMode::TightCompactMedia);
        state.model.theme = ThemeId::AlbumAura;
        state.model.apply_media_snapshot(synthetic_media_snapshot());
        populate_synthetic_productivity(&mut state.model);
        state.sync_compact_media_width();
        for _ in 0..45 {
            state.model.update_audio_aura(1.0 / 60.0);
            let active = state.model.step(1.0 / 60.0);
            timed_render(&mut state)?;
            if !active {
                break;
            }
        }

        // Morph cycle: Compact (media) -> Expanded -> Orb -> Toast -> Compact (idle)
        for target in [
            IslandState::Expanded,
            IslandState::Orb,
            IslandState::Toast,
            IslandState::Compact,
        ] {
            state.ensure_stage_mode(StageMode::FullStage);
            if target == IslandState::Compact {
                state.model.apply_media_snapshot(MediaSnapshot::default());
            }
            if target == IslandState::Toast {
                state.model.trigger_toast("Smoke", "Testing toast morph", 0.5);
            } else {
                state.model.transition_to(target);
            }
            for _ in 0..110 {
                let active = state.model.step(1.0 / 60.0);
                timed_render(&mut state)?;
                if !active {
                    break;
                }
            }
            if target == IslandState::Expanded {
                for tab in HubTab::ALL {
                    state.model.active_tab = tab;
                    timed_render(&mut state)?;
                }
                state.model.active_tab = HubTab::Shelf;
                state.model.drag_active = true;
                state.model.drag_pos_dip = Some((260.0, 140.0));
                timed_render(&mut state)?;
                state.model.trigger_drop_burst(Some((260.0, 140.0)));
                for _ in 0..10 {
                    state.model.step(0.05);
                    timed_render(&mut state)?;
                }
                state.model.drop_burst_progress = 0.0;
                state.model.active_tab = HubTab::Home;
            }
            if !state.model.wants_max_stage() {
                state.model.set_hovered(false);
                state.ensure_stage_mode(state.model.required_stage_mode());
            }
        }

        state.model.theme = ThemeId::AlbumAura;
        timed_render(&mut state)?;
        state.model.theme = ThemeId::OledPure;
        timed_render(&mut state)?;
        state.model.theme = ThemeId::LiquidGlass;
        timed_render(&mut state)?;

        state.trim_idle_resources();
        let mut final_rect = RECT::default();
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut final_rect)
        };
        let mem = sample_memory();
        let avg_frame_ms = if frames > 0 {
            (render_ns as f64 / frames as f64) / 1_000_000.0
        } else {
            0.0
        };

        let summary = format!(
            "SMOKE_OK | backend={backend_name} | backdrop={backdrop} | private_mb={:.2} | ws_mb={:.2} | avg_frame_ms={avg_frame_ms:.2} | frames={frames} | final_hwnd={}x{} | dpi={:.0}",
            mem.private_mb,
            mem.working_set_mb,
            final_rect.right - final_rect.left,
            final_rect.bottom - final_rect.top,
            metrics.dpi,
        );

        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        drop(state);
        Ok(summary)
    }
}
