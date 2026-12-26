//! Win32 island host window, dynamic stage sizing, zero-polling timers, and smoke test.

use std::time::Instant;

use ailand_core::{
    compute_stage_bounds, hit_test_expanded, rounded_rect_contains, stage_size_dip, IslandModel,
    IslandState, ScreenRect, ThemeId,
};
use ailand_render::{RenderBackend, RenderEngine};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PostQuitMessage, RegisterClassExW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HWND_TOPMOST, MSG, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW};

use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::telemetry::{local_time_hhmm, sample_memory};
use crate::tray::{
    show_context_menu, TrayIcon, CMD_DEMO_TOAST, CMD_MODE_ORB, CMD_QUIT, CMD_THEME_AURA,
    CMD_THEME_GLASS, CMD_THEME_OLED, CMD_TOGGLE_EXPAND, WM_APP_TRAY,
};

const TIMER_ANIM: usize = 1;
const TIMER_MINUTE: usize = 2;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const ANIM_INTERVAL_MS: u32 = 8; // ~120 Hz spring stepping while animating; killed immediately on settle.

struct AppState {
    hwnd: HWND,
    model: IslandModel,
    render: RenderEngine,
    screen: ScreenRect,
    dpi: f32,
    scale: f32,
    anim_timer_active: bool,
    tracking_leave: bool,
    last_tick: Instant,
    x_offset_dip: f32,
}

impl AppState {
    fn new(
        hwnd: HWND,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
    ) -> Result<Self> {
        let mut model = IslandModel::new();
        let (clock, _ms) = local_time_hhmm();
        model.clock_text = clock;
        let mem = sample_memory();
        model.private_mb = mem.private_mb;
        model.ws_mb = mem.working_set_mb;

        let (_x, _y, phys_w, phys_h) =
            compute_stage_bounds(model.state, true, screen, scale, 0.0);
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
            screen,
            dpi,
            scale,
            anim_timer_active: false,
            tracking_leave: false,
            last_tick: Instant::now(),
            x_offset_dip: 0.0,
        };
        app.apply_stage_geometry(true);
        app.refresh_telemetry();
        let _ = app.render.render(&app.model, true);
        Ok(app)
    }

    fn refresh_telemetry(&mut self) {
        let mem = sample_memory();
        self.model.private_mb = mem.private_mb;
        self.model.ws_mb = mem.working_set_mb;
    }

    fn schedule_minute_timer(&self) {
        let (_text, ms) = local_time_hhmm();
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None);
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

    fn apply_stage_geometry(&mut self, settled: bool) {
        let (x, y, phys_w, phys_h) = compute_stage_bounds(
            self.model.state,
            settled,
            self.screen,
            self.scale,
            self.x_offset_dip,
        );
        let (dip_w, dip_h) = stage_size_dip(self.model.state, settled);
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

    fn transition_to(&mut self, next: IslandState) {
        let was_max = !self.model.is_settled()
            || matches!(self.model.state, IslandState::Expanded | IslandState::Toast);
        self.model.transition_to(next);
        if self.model.wants_max_stage() && !was_max {
            self.apply_stage_geometry(false);
        }
        self.refresh_telemetry();
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    fn trigger_toast(&mut self, title: &str, subtitle: &str, dur_sec: f32) {
        let was_max = !self.model.is_settled()
            || matches!(self.model.state, IslandState::Expanded | IslandState::Toast);
        self.model.trigger_toast(title, subtitle, dur_sec);
        if !was_max {
            self.apply_stage_geometry(false);
        }
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    fn on_anim_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let still_animating = self.model.step(dt);
        let settled_compact = !still_animating && !self.model.wants_max_stage();
        if settled_compact {
            self.apply_stage_geometry(true);
            self.render.trim_idle();
            self.refresh_telemetry();
        }
        let _ = self.render.render(&self.model, true);
        if settled_compact {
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
        let pill = self.model.current_pill();
        let inside = rounded_rect_contains(pill.rect, pill.radius, px, py);
        if inside != self.model.hovered {
            self.model.set_hovered(inside);
            if inside {
                self.refresh_telemetry();
            }
            self.sync_anim_timer();
            let _ = self.render.render(&self.model, false);
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        if self.model.hovered {
            self.model.set_hovered(false);
            self.sync_anim_timer();
            let _ = self.render.render(&self.model, false);
        }
    }

    fn on_left_click(&mut self, px_phys: f32, py_phys: f32) {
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
                if let Some(action) = hit_test_expanded(pill.rect, px, py) {
                    let prev_state = self.model.state;
                    self.model.handle_expanded_action(action);
                    if self.model.state != prev_state && self.model.wants_max_stage() {
                        self.apply_stage_geometry(false);
                    }
                    self.refresh_telemetry();
                    let _ = self.render.render(&self.model, true);
                    self.sync_anim_timer();
                } else {
                    self.transition_to(IslandState::Compact);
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
                "HostBackdropBlur + DirectComposition activo",
                3.0,
            ),
            CMD_THEME_GLASS => {
                self.model.theme = ThemeId::LiquidGlass;
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_AURA => {
                self.model.theme = ThemeId::AlbumAura;
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_OLED => {
                self.model.theme = ThemeId::OledPure;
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
        let settled = !self.model.wants_max_stage();
        self.apply_stage_geometry(settled);
        let _ = self.render.render(&self.model, true);
    }
}

struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn create_island_hwnd(x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("AilandNativeWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
    let ex_style =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    unsafe {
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
        )
    }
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
            WM_TIMER => {
                match wparam.0 {
                    TIMER_ANIM => app.on_anim_tick(),
                    TIMER_MINUTE => app.on_minute_tick(),
                    _ => {}
                }
                return LRESULT(0);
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
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_left_click(x, y);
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
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_ANIM) };
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_MINUTE) };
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

/// Top-level native Ailand host runner.
pub struct IslandApp;

impl IslandApp {
    /// Starts the interactive island message loop (0% CPU when springs settle).
    pub fn run(backend: RenderBackend) -> Result<()> {
        enable_per_monitor_dpi();
        let _com = ComGuard::init()?;
        let metrics = primary_monitor_metrics();
        let (x, y, w, h) =
            compute_stage_bounds(IslandState::Compact, true, metrics.screen, metrics.scale, 0.0);
        let hwnd = create_island_hwnd(x, y, w, h)?;

        let mut state = Box::new(AppState::new(
            hwnd,
            metrics.screen,
            metrics.dpi,
            metrics.scale,
            backend,
        )?);
        let state_ptr: *mut AppState = &mut *state;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

        let _tray = TrayIcon::add(hwnd);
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

    /// Executes a full GPU + DirectComposition + morph cycle smoke test and returns a summary line.
    pub fn run_smoke_test(backend: RenderBackend) -> Result<String> {
        enable_per_monitor_dpi();
        let _com = ComGuard::init()?;
        let metrics = primary_monitor_metrics();
        let (x, y, w, h) =
            compute_stage_bounds(IslandState::Compact, true, metrics.screen, metrics.scale, 0.0);
        let hwnd = create_island_hwnd(x, y, w, h)?;

        let mut state = AppState::new(hwnd, metrics.screen, metrics.dpi, metrics.scale, backend)?;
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

        // Initial compact frame
        timed_render(&mut state)?;

        // Morph cycle: Compact -> Expanded -> Orb -> Toast -> Compact
        for target in [
            IslandState::Expanded,
            IslandState::Orb,
            IslandState::Toast,
            IslandState::Compact,
        ] {
            if target == IslandState::Toast {
                state.model.trigger_toast("Smoke", "Testing toast morph", 0.5);
            } else {
                state.model.transition_to(target);
            }
            if state.model.wants_max_stage() {
                state.apply_stage_geometry(false);
            }
            for _ in 0..90 {
                let active = state.model.step(1.0 / 60.0);
                timed_render(&mut state)?;
                if !active {
                    break;
                }
            }
            if !state.model.wants_max_stage() {
                state.apply_stage_geometry(true);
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
