//! Win32 island host window, explicit StageMode management, SMTC media,
//! clipboard monitor (`WM_CLIPBOARDUPDATE`), OLE Drag & Drop, and lazy Weather.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use ailand_core::{
    build_aura_wash, compute_compact_media_width, compute_stage_bounds_for_mode,
    extract_aura_palette, extract_dominant_color, hit_test_expanded_hub, parse_lrc,
    rounded_rect_contains, stage_size_for_mode, ClipboardItem, ClipboardItemKind,
    ExpandedAction, HubTab, IslandModel, IslandState, MediaArtwork, MediaCommand, MediaSnapshot,
    ScreenRect, ShelfItem, ShelfKind, ShelfLayout, StageMode, ThemeId, WeatherDay, WeatherHour,
    WeatherSnapshot, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
use ailand_media::MediaService;
use ailand_productivity::{ClipboardService, ShelfPasteData, ShelfService, WeatherService};
use ailand_render::{RenderBackend, RenderEngine};
use ailand_storage::Storage;
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_DPICHANGED, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dnd::{register_drop_target, revoke_drop_target, start_shelf_drag_out, DropEvent, OleGuard};
use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::telemetry::{local_time_hhmm, sample_memory};
use crate::tray::{
    show_context_menu, TrayIcon, CMD_DEMO_TOAST, CMD_MODE_ORB, CMD_QUIT, CMD_THEME_AURA,
    CMD_THEME_GLASS, CMD_THEME_OLED, CMD_TOGGLE_EXPAND, WM_APP_TRAY,
};

const WM_APP_MEDIA: u32 = WM_APP + 2;
const WM_APP_WEATHER: u32 = WM_APP + 3;
const WM_APP_DND: u32 = WM_APP + 4;
const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const TIMER_ANIM: usize = 1;
const TIMER_MINUTE: usize = 2;
const TIMER_HOVER_OPEN: usize = 3;
const TIMER_LEAVE_CLOSE: usize = 4;
const TIMER_MEDIA_UI: usize = 5;
const TIMER_CLIP_DEBOUNCE: usize = 6;
const TIMER_DRAG_OPEN: usize = 7;

const ANIM_INTERVAL_MS: u32 = 8;
const HOVER_OPEN_DELAY_MS: u32 = 260;
const LEAVE_CLOSE_DELAY_MS: u32 = 220;
const MEDIA_UI_INTERVAL_MS: u32 = 33; // ~30 Hz only while audio is actively playing.
const CLIP_DEBOUNCE_MS: u32 = 65;
const DRAG_OPEN_DELAY_MS: u32 = 120;

struct AppState {
    hwnd: HWND,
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
    tracking_leave: bool,
    last_tick: Instant,
    last_media_tick: Instant,
    x_offset_dip: f32,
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

        let mut app = Self {
            hwnd,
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
            tracking_leave: false,
            last_tick: Instant::now(),
            last_media_tick: Instant::now(),
            x_offset_dip: 0.0,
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
        if !self.hover_open_armed {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_HOVER_OPEN, HOVER_OPEN_DELAY_MS, None);
            }
            self.hover_open_armed = true;
        }
    }

    fn arm_leave_close(&mut self) {
        if !self.leave_close_armed && !self.outgoing_drag.load(Ordering::Relaxed) && !self.model.drag_active {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE, LEAVE_CLOSE_DELAY_MS, None);
            }
            self.leave_close_armed = true;
        }
    }

    fn sync_anim_timer(&mut self) {
        let want = self.model.needs_animation_timer();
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
        let want = self.model.media.has_media && self.model.media.is_playing;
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
        let Some((top, sub)) = self.model.active_compact_display_lines() else {
            return;
        };
        let cache_key = format!("{top}\n{sub}");
        if cache_key == self.model.last_compact_text {
            return;
        }
        let measured = self.render.measure_compact_text_width(top, sub);
        let target_w = compute_compact_media_width(measured);
        self.model.last_compact_text = cache_key;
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
        self.render.trim_idle();
        self.refresh_telemetry();
        let _ = self.render.render(&self.model, false);
    }

    fn on_media_ui_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_media_tick).as_secs_f32();
        self.last_media_tick = now;
        if !self.model.media.is_playing {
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
        if self.demo_mode || self.clipboard.is_incognito() {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            if self.clipboard.capture_from_os_clipboard(self.hwnd, &db).is_some()
                && self.model.state == IslandState::Expanded
                && self.model.active_tab == HubTab::Clipboard
            {
                self.reload_clipboard_list();
                let _ = self.render.render(&self.model, false);
            }
        }
    }

    fn on_weather_update(&mut self) {
        let (snap, loading, err) = self.weather.state();
        self.model.weather = snap;
        self.model.weather_loading = loading;
        self.model.weather_error = err;
        if self.model.state == IslandState::Expanded {
            let _ = self.render.render(&self.model, false);
        }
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
                    if self.drag_open_armed {
                        unsafe {
                            let _ = KillTimer(Some(self.hwnd), TIMER_DRAG_OPEN);
                        }
                        self.drag_open_armed = false;
                    }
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
            self.render.trim_idle();
            if let Some(ref db) = self.storage {
                db.shrink_memory();
            }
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
        self.refresh_telemetry();
        let _ = self.render.render(&self.model, false);
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None);
        }
    }

    fn hit_test_current_hub(&self, px: f32, py: f32) -> Option<ExpandedAction> {
        let pill = self.model.current_pill();
        hit_test_expanded_hub(
            pill.rect,
            self.model.active_tab,
            self.model.media.has_media,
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
                    self.model.shelf_scroll = self.model.shelf_scroll.saturating_sub(4);
                } else {
                    self.model.shelf_scroll = (self.model.shelf_scroll + 4).min(max_scroll);
                }
                let _ = self.render.render(&self.model, false);
            }
            _ => {}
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

        // Check OLE drag-out threshold from a Shelf tile.
        if let Some((abs_idx, sx, sy)) = self.drag_candidate {
            if (px - sx).abs() + (py - sy).abs() > 7.0 {
                self.drag_candidate = None;
                self.drag_started = true;
                if let Some(item) = self.model.shelf_items.get(abs_idx).cloned() {
                    self.cancel_hover_timers();
                    self.outgoing_drag.store(true, Ordering::Relaxed);
                    let snippet = (item.kind == ShelfKind::Text).then_some(item.preview_text.as_str());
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

    fn dispatch_expanded_action(&mut self, action: ExpandedAction) {
        match action {
            ExpandedAction::SelectTab(tab) => self.activate_tab(tab),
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
                        self.trigger_toast(
                            "Portapapeles",
                            "Copiado al sistema",
                            1.8,
                        );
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
                    let added = match item.kind {
                        ClipboardItemKind::Image => {
                            let p = Path::new(&item.image_path);
                            if p.exists() {
                                self.shelf.add_files(&[p.to_path_buf()], true) > 0
                            } else {
                                false
                            }
                        }
                        ClipboardItemKind::Text => {
                            self.shelf.add_text_snippet(&item.content_text).is_some()
                        }
                    };
                    if added {
                        self.demo_mode = false;
                        self.sync_shelf_items();
                        self.model.active_tab = HubTab::Shelf;
                        self.model.trigger_drop_burst(None);
                    }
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
            CMD_DEMO_TOAST => self.trigger_toast(
                "Ailand Native • Rust",
                "Live Glass + SMTC + Hito 1C",
                3.0,
            ),
            CMD_THEME_GLASS => {
                self.model.theme = ThemeId::LiquidGlass;
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_AURA => {
                self.model.theme = ThemeId::AlbumAura;
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_OLED => {
                self.model.theme = ThemeId::OledPure;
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
    // Required on Windows 11 so `CreateHostBackdropBrush()` samples the live desktop behind us.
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
            WM_CLIPBOARDUPDATE_MSG => {
                if !app.clipboard.is_incognito() && !app.demo_mode && !app.clip_debounce_armed {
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
                ] {
                    let _ = unsafe { KillTimer(Some(hwnd), tid) };
                }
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
    model.clipboard_items = vec![
        ClipboardItem {
            id: 1,
            kind: ClipboardItemKind::Text,
            content_text: "https://github.com/ZermeAbraham/Ailand".into(),
            image_path: String::new(),
            content_hash: "demo1".into(),
            width: 0,
            height: 0,
            pinned: true,
            created_at: 1_700_000_400,
        },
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
    pub start_theme: ThemeId,
    pub start_tab: HubTab,
    pub demo_media: bool,
    pub demo_productivity: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            backend: RenderBackend::Warp,
            start_expanded: false,
            start_theme: ThemeId::LiquidGlass,
            start_tab: HubTab::Home,
            demo_media: false,
            demo_productivity: false,
        }
    }
}

/// Top-level native Ailand host runner.
pub struct IslandApp;

impl IslandApp {
    /// Starts the interactive island message loop with event-driven SMTC, Clipboard, DnD, and lazy Weather.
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
            opts.start_theme,
            opts.start_tab,
        )?);
        let state_ptr: *mut AppState = &mut *state;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

        let _tray = TrayIcon::add(hwnd);
        if opts.demo_productivity {
            state.demo_mode = true;
            populate_synthetic_productivity(&mut state.model);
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
        }
        state.render.trim_idle();
        state.refresh_telemetry();
        let _ = state.render.render(&state.model, true);
        state.render.trim_idle();
        state.schedule_minute_timer();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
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

    /// Executes a deterministic GPU + DirectComposition + Media/Productivity smoke test.
    pub fn run_smoke_test(backend: RenderBackend) -> Result<String> {
        enable_per_monitor_dpi();
        let _ole = OleGuard::init()?;
        let metrics = primary_monitor_metrics();
        let (x, y, w, h) =
            compute_stage_bounds_for_mode(StageMode::TightCompact, metrics.screen, metrics.scale, 0.0);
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

        // Synthetic media + AlbumAura wash + lyrics + dynamic pill width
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
            // Exercise all 4 productivity tabs + drag overlay + drop burst while Expanded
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

        state.render.trim_idle();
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
