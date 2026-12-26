//! Independent lazy frameless Settings window (0 MB RAM when closed).

use std::sync::mpsc::Sender;

use ailand_core::{
    AppSettings, DisplayAudioProfile, DisplayMonitorInfo, ScreenRect, SettingsSection,
    SETTINGS_WIN_H, SETTINGS_WIN_W,
};
use ailand_gaming::{find_playnite_exe, is_discord_ipc_available, list_displays};
use ailand_render::{hit_test_settings, RenderBackend, RenderEngine, SettingsAction, SettingsViewState};
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCAPTION, IDC_ARROW, SW_MINIMIZE, SW_SHOW,
    WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCLBUTTONDOWN,
    WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::telemetry::sample_memory;

const VK_ESCAPE: usize = 0x1B;

pub enum SettingsEvent {
    Action(SettingsAction),
    Closed,
}

struct SettingsWinState {
    parent_hwnd: HWND,
    notify_msg: u32,
    tx: Sender<SettingsEvent>,
    render: RenderEngine,
    scale: f32,
    section: SettingsSection,
    settings: AppSettings,
    displays: Vec<DisplayMonitorInfo>,
    profiles: Vec<DisplayAudioProfile>,
    discord_online: bool,
    playnite_found: bool,
    status_message: String,
    hover_id: Option<SettingsAction>,
}

impl SettingsWinState {
    fn redraw(&mut self) {
        let mem = sample_memory();
        let st = SettingsViewState {
            section: self.section,
            settings: &self.settings,
            displays: &self.displays,
            profiles: &self.profiles,
            private_mb: mem.private_mb,
            ws_mb: mem.working_set_mb,
            discord_ipc_online: self.discord_online,
            playnite_found: self.playnite_found,
            status_message: &self.status_message,
            hover_id: self.hover_id,
        };
        let _ = self.render.render_settings(&st, false);
    }

    fn post_event(&self, ev: SettingsEvent) {
        let _ = self.tx.send(ev);
        unsafe {
            let _ = PostMessageW(Some(self.parent_hwnd), self.notify_msg, WPARAM(0), LPARAM(0));
        }
    }
}

pub struct SettingsWindow {
    hwnd: HWND,
}

impl SettingsWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        parent_hwnd: HWND,
        notify_msg: u32,
        tx: Sender<SettingsEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        settings: AppSettings,
        profiles: Vec<DisplayAudioProfile>,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativeSettingsWin");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        let pw = (SETTINGS_WIN_W * scale).round() as i32;
        let ph = (SETTINGS_WIN_H * scale).round() as i32;
        let x = screen.left + (screen.width - pw) / 2;
        let y = screen.top + (screen.height - ph) / 2;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand — Configuración"),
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

        let render = match RenderEngine::new(hwnd, pw as u32, ph as u32, dpi, settings.theme, backend) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let playnite_found = find_playnite_exe(&settings.playnite_path).is_some();
        let mut st = Box::new(SettingsWinState {
            parent_hwnd,
            notify_msg,
            tx,
            render,
            scale: scale.max(0.5),
            section: SettingsSection::General,
            settings,
            displays: list_displays(),
            profiles,
            discord_online: is_discord_ipc_available(),
            playnite_found,
            status_message: String::new(),
            hover_id: None,
        });
        st.redraw();
        let raw: *mut SettingsWinState = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn update_state(
        &self,
        settings: AppSettings,
        profiles: Vec<DisplayAudioProfile>,
        status_message: String,
    ) {
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *mut SettingsWinState;
        if !ptr.is_null() {
            let st = unsafe { &mut *ptr };
            st.settings = settings;
            st.profiles = profiles;
            st.displays = list_displays();
            st.status_message = status_message;
            st.redraw();
        }
    }

    pub fn focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SettingsWinState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let hit = hit_test_settings(st.section, st.profiles.len(), x, y);
                if hit != st.hover_id {
                    st.hover_id = hit;
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if y < 52.0 && hit_test_settings(st.section, st.profiles.len(), x, y).is_none() {
                    unsafe {
                        let _ = ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                    }
                    return LRESULT(0);
                }
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if let Some(act) = hit_test_settings(st.section, st.profiles.len(), x, y) {
                    match act {
                        SettingsAction::Close => {
                            let _ = unsafe { DestroyWindow(hwnd) };
                        }
                        SettingsAction::Minimize => {
                            let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
                        }
                        SettingsAction::SelectSection(sec) => {
                            st.section = sec;
                            if sec == SettingsSection::Displays {
                                st.displays = list_displays();
                            } else if sec == SettingsSection::Integrations {
                                st.discord_online = is_discord_ipc_available();
                                st.playnite_found = find_playnite_exe(&st.settings.playnite_path).is_some();
                            }
                            st.redraw();
                        }
                        other => {
                            st.post_event(SettingsEvent::Action(other));
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                let boxed = unsafe { Box::from_raw(ptr) };
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                boxed.post_event(SettingsEvent::Closed);
                drop(boxed);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
