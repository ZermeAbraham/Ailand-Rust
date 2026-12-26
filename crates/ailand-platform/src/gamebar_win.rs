//! Lightweight 2-Tab Game Bar overlay (`Utilidades`: Modo TV + Playnite | `Juegos`: Animated Carousel).
//! Supports Joystick (D-Pad/Stick/RS/LB/RB/A/B), mouse wheel, keyboard, and 0 MB RAM when closed.

use std::sync::mpsc::Sender;
use std::time::Instant;

use ailand_core::{
    ColorRgba, GameBarModel, GameBarTab, GameEntry, MediaArtwork, ScreenRect, ThemeId, GAMEBAR_H,
    GAMEBAR_W,
};
use ailand_gaming::{
    decode_game_cover_wic, find_playnite_exe, launch_game, launch_or_focus_playnite,
    scan_installed_games, GamepadAction, GamepadInput,
};
use ailand_render::{gamebar_tab_rect, hit_test_gamebar, GameBarHit, RenderBackend, RenderEngine};
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, KillTimer, LoadCursorW,
    PostMessageW, RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, IDC_ARROW, SW_SHOW, WM_CLOSE, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::telemetry::local_time_hhmm;

const TIMER_GB_TICK: usize = 1;
const GB_TICK_MS: u32 = 16; // 60 Hz ONLY while Game Bar is open

const VK_ESCAPE: usize = 0x1B;
const VK_RETURN: usize = 0x0D;
const VK_SPACE: usize = 0x20;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_TAB: usize = 0x09;
const VK_Q: usize = 0x51;
const VK_E: usize = 0x45;

pub enum GameBarEvent {
    ToggleTvMode,
    StatusToast(String, String),
    Closed,
}

struct GameBarState {
    hwnd: HWND,
    parent_hwnd: HWND,
    notify_msg: u32,
    tx: Sender<GameBarEvent>,
    render: RenderEngine,
    scale: f32,
    theme: ThemeId,
    model: GameBarModel,
    gamepad: Option<GamepadInput>,
    haptics: bool,
    playnite_path: String,
    last_tick: Instant,
    timer_active: bool,
    last_wheel: Instant,
}

impl GameBarState {
    fn redraw(&mut self) {
        let _ = self.render.render_gamebar(&self.model, self.theme, false);
    }

    fn post_event(&self, ev: GameBarEvent) {
        let _ = self.tx.send(ev);
        unsafe {
            let _ = PostMessageW(Some(self.parent_hwnd), self.notify_msg, WPARAM(0), LPARAM(0));
        }
    }

    fn haptic(&self, left: f32, right: f32, ms: u64) {
        if self.haptics {
            if let Some(ref gp) = self.gamepad {
                gp.pulse_haptic(left, right, ms);
            }
        }
    }

    fn trigger_confirm(&mut self) {
        match self.model.active_tab {
            GameBarTab::Utilities => {
                if self.model.utility_focus == 0 {
                    self.haptic(0.28, 0.45, 45);
                    self.post_event(GameBarEvent::ToggleTvMode);
                } else {
                    self.haptic(0.24, 0.38, 40);
                    let (ok, msg) = launch_or_focus_playnite(&self.playnite_path);
                    self.model.status_text = msg.clone();
                    self.post_event(GameBarEvent::StatusToast("Playnite".into(), msg));
                    if ok {
                        let _ = unsafe { DestroyWindow(self.hwnd) };
                        return;
                    }
                    self.redraw();
                }
            }
            GameBarTab::Games => {
                if let Some(g) = self.model.games.get(self.model.selected_game).cloned() {
                    self.haptic(0.35, 0.55, 55);
                    if launch_game(&g) {
                        self.post_event(GameBarEvent::StatusToast("Iniciando".into(), g.title));
                        let _ = unsafe { DestroyWindow(self.hwnd) };
                    }
                }
            }
        }
    }

    fn on_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let mut dirty = self.model.step(dt);

        if let Some(mut gp) = self.gamepad.take() {
            let actions = gp.poll_navigation();
            self.gamepad = Some(gp);
            for act in actions {
                match act {
                    GamepadAction::TabPrev => {
                        self.model.step_tab(-1);
                        self.haptic(0.12, 0.28, 28);
                        dirty = true;
                    }
                    GamepadAction::TabNext => {
                        self.model.step_tab(1);
                        self.haptic(0.12, 0.28, 28);
                        dirty = true;
                    }
                    GamepadAction::NavLeft | GamepadAction::NavUp => {
                        self.model.move_focus(-1);
                        self.haptic(0.0, 0.20, 20);
                        dirty = true;
                    }
                    GamepadAction::NavRight | GamepadAction::NavDown => {
                        self.model.move_focus(1);
                        self.haptic(0.0, 0.20, 20);
                        dirty = true;
                    }
                    GamepadAction::Scrub(dx) => {
                        self.model.scrub_carousel(dx);
                        dirty = true;
                    }
                    GamepadAction::Confirm => {
                        self.trigger_confirm();
                        return;
                    }
                    GamepadAction::Back => {
                        let _ = unsafe { DestroyWindow(self.hwnd) };
                        return;
                    }
                }
            }
        }

        if dirty {
            self.redraw();
        }
    }
}

fn synthetic_demo_games() -> Vec<GameEntry> {
    let palettes: &[(&str, u32, ColorRgba, ColorRgba)] = &[
        ("Elden Ring", 14200, ColorRgba::from_hex(0xD9A441, 1.0), ColorRgba::from_hex(0x1E1912, 1.0)),
        ("Cyberpunk 2077", 8640, ColorRgba::from_hex(0xF5D033, 1.0), ColorRgba::from_hex(0x182531, 1.0)),
        ("Hades II", 4120, ColorRgba::from_hex(0x34D399, 1.0), ColorRgba::from_hex(0x0E1F1D, 1.0)),
        ("Baldur's Gate 3", 11850, ColorRgba::from_hex(0xDC2626, 1.0), ColorRgba::from_hex(0x1B1218, 1.0)),
        ("Silksong", 2400, ColorRgba::from_hex(0xEC4899, 1.0), ColorRgba::from_hex(0x1D1119, 1.0)),
    ];
    palettes
        .iter()
        .enumerate()
        .map(|(i, (title, pt, acc, bg))| {
            let (w, h) = (124u32, 172u32);
            let mut pbgra = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                let t = y as f32 / h as f32;
                for x in 0..w {
                    let s = x as f32 / w as f32;
                    let r = ((bg.r * (1.0 - t) + acc.r * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let g = ((bg.g * (1.0 - t) + acc.g * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let b = ((bg.b * (1.0 - t) + acc.b * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let idx = ((y * w + x) * 4) as usize;
                    pbgra[idx] = b;
                    pbgra[idx + 1] = g;
                    pbgra[idx + 2] = r;
                    pbgra[idx + 3] = 255;
                }
            }
            GameEntry {
                appid: format!("demo_{i}"),
                title: (*title).to_string(),
                playtime_minutes: *pt,
                last_played: 1_700_000_000 - i as i64 * 1000,
                cover_path: String::new(),
                launch_uri: String::new(),
                store: if i % 2 == 0 { "steam" } else { "epic" }.into(),
                cover: Some(MediaArtwork {
                    id: 50_000 + i as u64,
                    width: w,
                    height: h,
                    pbgra,
                }),
                accent: Some(*acc),
            }
        })
        .collect()
}

pub struct GameBarWindow {
    hwnd: HWND,
}

impl GameBarWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        parent_hwnd: HWND,
        notify_msg: u32,
        tx: Sender<GameBarEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        theme: ThemeId,
        start_tab: GameBarTab,
        tv_mode_active: bool,
        tv_profile_label: String,
        game_name: String,
        playnite_path: String,
        haptics: bool,
        demo_games: bool,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativeGameBar");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(gamebar_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        let pw = (GAMEBAR_W * scale).round() as i32;
        let ph = (GAMEBAR_H * scale).round() as i32;
        let x = screen.left + (screen.width - pw) / 2;
        let y = screen.top + ((screen.height - ph) / 3).max(28);

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand Game Bar"),
                WS_POPUP,
                x,
                y,
                pw,
                ph,
                None,
                Some(HMENU::default()),
                Some(hinstance.into()),
                None,
            )?
        };
        let use_hb = BOOL::from(true);
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&use_hb as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
        }

        let render = match RenderEngine::new(hwnd, pw as u32, ph as u32, dpi, theme, backend) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let mut model = GameBarModel::new();
        model.active_tab = start_tab;
        model.tv_mode_active = tv_mode_active;
        model.tv_profile_label = tv_profile_label;
        model.playnite_available = find_playnite_exe(&playnite_path).is_some() || demo_games;
        model.game_name = game_name;
        model.clock_text = local_time_hhmm().0;

        let mut games = if demo_games {
            synthetic_demo_games()
        } else {
            scan_installed_games(12)
        };
        if !demo_games {
            for (i, g) in games.iter_mut().enumerate() {
                if let Some((art, acc)) = decode_game_cover_wic(&g.cover_path, 60_000 + i as u64) {
                    g.cover = Some(art);
                    g.accent = acc;
                }
            }
        }
        let mid = if demo_games && games.len() >= 3 { 2 } else { 0 };
        model.set_games(games);
        if mid > 0 {
            model.selected_game = mid;
            model.carousel_spring.snap(mid as f32);
        }

        let mut st = Box::new(GameBarState {
            hwnd,
            parent_hwnd,
            notify_msg,
            tx,
            render,
            scale: scale.max(0.5),
            theme,
            model,
            gamepad: GamepadInput::try_load(),
            haptics,
            playnite_path,
            last_tick: Instant::now(),
            timer_active: true,
            last_wheel: Instant::now(),
        });
        st.redraw();
        let raw: *mut GameBarState = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = SetTimer(Some(hwnd), TIMER_GB_TICK, GB_TICK_MS, None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn set_tv_mode(&self, active: bool, status: String) {
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *mut GameBarState;
        if !ptr.is_null() {
            let st = unsafe { &mut *ptr };
            st.model.tv_mode_active = active;
            st.model.status_text = status;
            st.redraw();
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn gamebar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut GameBarState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_TIMER if wparam.0 == TIMER_GB_TICK => {
                st.on_tick();
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let hit = hit_test_gamebar(&st.model, x, y);
                let new_close = hit == Some(GameBarHit::Close);
                let new_tab = match hit {
                    Some(GameBarHit::Tab(t)) => Some(t),
                    _ => None,
                };
                if new_close != st.model.hover_close || new_tab != st.model.hover_tab {
                    st.model.hover_close = new_close;
                    st.model.hover_tab = new_tab;
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if let Some(hit) = hit_test_gamebar(&st.model, x, y) {
                    match hit {
                        GameBarHit::Close => {
                            let _ = unsafe { DestroyWindow(hwnd) };
                        }
                        GameBarHit::Tab(t) => {
                            if st.model.active_tab != t {
                                st.model.active_tab = t;
                                st.model.pulse_focus();
                                st.redraw();
                            }
                        }
                        GameBarHit::ToggleTvMode => {
                            st.model.utility_focus = 0;
                            st.trigger_confirm();
                        }
                        GameBarHit::LaunchPlaynite => {
                            st.model.utility_focus = 1;
                            st.trigger_confirm();
                        }
                        GameBarHit::GameCard(idx) => {
                            if idx == st.model.selected_game {
                                st.trigger_confirm();
                            } else {
                                st.model.select_game(idx);
                                st.redraw();
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                let up = delta > 0;
                if st.last_wheel.elapsed().as_millis() >= 65 {
                    st.last_wheel = Instant::now();
                    if st.model.active_tab == GameBarTab::Games {
                        st.model.move_focus(if up { -1 } else { 1 });
                    } else {
                        st.model.step_tab(if up { -1 } else { 1 });
                    }
                    let _ = gamebar_tab_rect(GameBarTab::Utilities);
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                match wparam.0 {
                    VK_ESCAPE => {
                        let _ = unsafe { DestroyWindow(hwnd) };
                    }
                    VK_TAB | VK_E => {
                        st.model.step_tab(1);
                        st.redraw();
                    }
                    VK_Q => {
                        st.model.step_tab(-1);
                        st.redraw();
                    }
                    VK_LEFT | VK_UP => {
                        st.model.move_focus(-1);
                        st.redraw();
                    }
                    VK_RIGHT | VK_DOWN => {
                        st.model.move_focus(1);
                        st.redraw();
                    }
                    VK_RETURN | VK_SPACE => {
                        st.trigger_confirm();
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                if st.timer_active {
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER_GB_TICK) };
                    st.timer_active = false;
                }
                let boxed = unsafe { Box::from_raw(ptr) };
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                boxed.post_event(GameBarEvent::Closed);
                drop(boxed);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
