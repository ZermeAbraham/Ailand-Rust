//! Independent lazy frameless Settings window (0 MB RAM when closed).
//! Supports scrollable Hotkeys & Integrations with inline keyboard-editable fields (DPAPI secrets).

use std::sync::mpsc::Sender;

use ailand_core::{
    validate_hotkey_binding, AppSettings, DisplayAudioProfile, DisplayMonitorInfo, HotkeyAction,
    HotkeyBinding, HotkeyValidation, OtpDiagnostic, ScreenRect, SettingsSection, HK_MOD_ALT,
    HK_MOD_CONTROL, HK_MOD_SHIFT, HK_MOD_WIN, SETTINGS_WIN_H, SETTINGS_WIN_W,
};
use ailand_gaming::{
    find_playnite_exe, is_discord_ipc_available, list_displays, read_clipboard_text_win32,
};
use ailand_render::{
    hit_test_settings, RenderBackend, RenderEngine, SettingsAction, SettingsTextField,
    SettingsViewState, HOTKEY_VISIBLE_ROWS, INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCAPTION, IDC_ARROW, SW_MINIMIZE, SW_SHOW,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_SYSKEYDOWN, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::telemetry::sample_memory;

const VK_ESCAPE: usize = 0x1B;
const VK_BACK: usize = 0x08;
const VK_DELETE: usize = 0x2E;
const VK_RETURN: usize = 0x0D;
const VK_V: usize = 0x56;

pub enum SettingsEvent {
    Action(SettingsAction),
    CommitField(SettingsTextField, String),
    Closed,
}

/// Snapshot passed when opening or refreshing the Settings window.
pub struct SettingsInitData {
    pub settings: AppSettings,
    pub profiles: Vec<DisplayAudioProfile>,
    pub gemini_key_configured: bool,
    pub imap_pass_configured: bool,
    pub discord_secret_configured: bool,
    pub otp_diag: OtpDiagnostic,
    pub gamepad_summary: String,
    pub start_with_windows: bool,
    pub hotkey_statuses: Vec<(HotkeyAction, bool, String)>,
    pub initial_section: SettingsSection,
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
    gemini_key_configured: bool,
    imap_pass_configured: bool,
    discord_secret_configured: bool,
    otp_diag: OtpDiagnostic,
    gamepad_summary: String,
    start_with_windows: bool,
    hotkey_scroll: usize,
    integrations_scroll: usize,
    editing_field: Option<SettingsTextField>,
    edit_buffer: String,
    capturing_hotkey: Option<HotkeyAction>,
    hotkey_statuses: Vec<(HotkeyAction, bool, String)>,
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
            gemini_key_configured: self.gemini_key_configured,
            imap_pass_configured: self.imap_pass_configured,
            discord_secret_configured: self.discord_secret_configured,
            otp_diag: &self.otp_diag,
            gamepad_summary: &self.gamepad_summary,
            start_with_windows: self.start_with_windows,
            hotkey_scroll: self.hotkey_scroll,
            integrations_scroll: self.integrations_scroll,
            editing_field: self.editing_field,
            edit_buffer: &self.edit_buffer,
            capturing_hotkey: self.capturing_hotkey,
            hotkey_statuses: &self.hotkey_statuses,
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

    fn seed_field_buffer(&mut self, field: SettingsTextField) {
        self.editing_field = Some(field);
        self.capturing_hotkey = None;
        self.edit_buffer = match field {
            SettingsTextField::ImapHost => self.settings.imap_host.clone(),
            SettingsTextField::ImapPort => self.settings.imap_port.to_string(),
            SettingsTextField::ImapEmail => self.settings.imap_email.clone(),
            SettingsTextField::ImapPassword => String::new(),
            SettingsTextField::DiscordClientId => self.settings.discord_client_id.clone(),
            SettingsTextField::DiscordSecret => String::new(),
        };
        self.status_message = String::from("Escribe o Ctrl+V · Enter guarda · Esc cancela");
        self.redraw();
    }

    fn handle_capture_key(&mut self, act: HotkeyAction, vk: u32) {
        if vk as usize == VK_ESCAPE {
            self.capturing_hotkey = None;
            self.status_message = String::from("Captura cancelada");
            self.redraw();
            return;
        }
        if vk as usize == VK_BACK || vk as usize == VK_DELETE {
            self.capturing_hotkey = None;
            self.post_event(SettingsEvent::Action(SettingsAction::ClearHotkey(act)));
            self.redraw();
            return;
        }
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
            return;
        }
        let mut mods = 0u32;
        unsafe {
            if (GetKeyState(0x11) as u16 & 0x8000) != 0 { mods |= HK_MOD_CONTROL; }
            if (GetKeyState(0x12) as u16 & 0x8000) != 0 { mods |= HK_MOD_ALT; }
            if (GetKeyState(0x10) as u16 & 0x8000) != 0 { mods |= HK_MOD_SHIFT; }
            if (GetKeyState(0x5B) as u16 & 0x8000) != 0 || (GetKeyState(0x5C) as u16 & 0x8000) != 0 {
                mods |= HK_MOD_WIN;
            }
        }
        let binding = HotkeyBinding::new(mods, vk);
        match validate_hotkey_binding(binding) {
            HotkeyValidation::Valid => {
                self.capturing_hotkey = None;
                self.post_event(SettingsEvent::Action(SettingsAction::SetHotkey(act, binding)));
            }
            err => {
                self.status_message = err.error_message().unwrap_or_else(|| "Atajo no válido".into());
                self.redraw();
            }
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
        init: SettingsInitData,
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

        let render = match RenderEngine::new(hwnd, pw as u32, ph as u32, dpi, init.settings.theme, backend) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let playnite_found = find_playnite_exe(&init.settings.playnite_path).is_some();
        let mut st = Box::new(SettingsWinState {
            parent_hwnd,
            notify_msg,
            tx,
            render,
            scale: scale.max(0.5),
            section: init.initial_section,
            settings: init.settings,
            displays: list_displays(),
            profiles: init.profiles,
            discord_online: is_discord_ipc_available(),
            playnite_found,
            gemini_key_configured: init.gemini_key_configured,
            imap_pass_configured: init.imap_pass_configured,
            discord_secret_configured: init.discord_secret_configured,
            otp_diag: init.otp_diag,
            gamepad_summary: init.gamepad_summary,
            start_with_windows: init.start_with_windows,
            hotkey_scroll: 0,
            integrations_scroll: 0,
            editing_field: None,
            edit_buffer: String::new(),
            capturing_hotkey: None,
            hotkey_statuses: init.hotkey_statuses,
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

    pub fn update_state(&self, data: SettingsInitData, status_message: String) {
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *mut SettingsWinState;
        if !ptr.is_null() {
            let st = unsafe { &mut *ptr };
            st.settings = data.settings;
            st.profiles = data.profiles;
            st.displays = list_displays();
            st.playnite_found = find_playnite_exe(&st.settings.playnite_path).is_some();
            st.discord_online = is_discord_ipc_available();
            st.gemini_key_configured = data.gemini_key_configured;
            st.imap_pass_configured = data.imap_pass_configured;
            st.discord_secret_configured = data.discord_secret_configured;
            st.otp_diag = data.otp_diag;
            st.gamepad_summary = data.gamepad_summary;
            st.start_with_windows = data.start_with_windows;
            st.hotkey_statuses = data.hotkey_statuses;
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
                let hit = hit_test_settings(
                    st.section,
                    st.profiles.len(),
                    st.hotkey_scroll,
                    st.integrations_scroll,
                    x,
                    y,
                );
                if hit != st.hover_id {
                    st.hover_id = hit;
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                if st.section == SettingsSection::Hotkeys {
                    let max_scroll = HotkeyAction::ALL.len().saturating_sub(HOTKEY_VISIBLE_ROWS);
                    st.hotkey_scroll = if delta > 0 {
                        st.hotkey_scroll.saturating_sub(1)
                    } else {
                        (st.hotkey_scroll + 1).min(max_scroll)
                    };
                    st.redraw();
                } else if st.section == SettingsSection::Integrations {
                    let max_scroll = INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS);
                    st.integrations_scroll = if delta > 0 {
                        st.integrations_scroll.saturating_sub(1)
                    } else {
                        (st.integrations_scroll + 1).min(max_scroll)
                    };
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if y < 52.0
                    && hit_test_settings(
                        st.section,
                        st.profiles.len(),
                        st.hotkey_scroll,
                        st.integrations_scroll,
                        x,
                        y,
                    )
                    .is_none()
                {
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
                if let Some(act) = hit_test_settings(
                    st.section,
                    st.profiles.len(),
                    st.hotkey_scroll,
                    st.integrations_scroll,
                    x,
                    y,
                ) {
                    match act {
                        SettingsAction::Close => {
                            let _ = unsafe { DestroyWindow(hwnd) };
                        }
                        SettingsAction::Minimize => {
                            let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
                        }
                        SettingsAction::SelectSection(sec) => {
                            st.section = sec;
                            st.capturing_hotkey = None;
                            st.editing_field = None;
                            st.edit_buffer.clear();
                            if sec == SettingsSection::Displays {
                                st.displays = list_displays();
                            } else if sec == SettingsSection::Integrations {
                                st.discord_online = is_discord_ipc_available();
                                st.playnite_found = find_playnite_exe(&st.settings.playnite_path).is_some();
                            }
                            st.redraw();
                        }
                        SettingsAction::StartCaptureHotkey(hk_act) => {
                            st.editing_field = None;
                            st.capturing_hotkey = Some(hk_act);
                            st.status_message = format!("Pulsa una combinación para «{}»...", hk_act.label());
                            st.redraw();
                        }
                        SettingsAction::FocusTextField(field) => {
                            st.seed_field_buffer(field);
                        }
                        other => {
                            st.capturing_hotkey = None;
                            st.editing_field = None;
                            st.edit_buffer.clear();
                            st.post_event(SettingsEvent::Action(other));
                        }
                    }
                } else if st.editing_field.is_some() {
                    st.editing_field = None;
                    st.edit_buffer.clear();
                    st.redraw();
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                if st.editing_field.is_some() {
                    if let Some(c) = char::from_u32(wparam.0 as u32) {
                        if !c.is_control() && st.edit_buffer.chars().count() < 128 {
                            st.edit_buffer.push(c);
                            st.redraw();
                        }
                    }
                    return LRESULT(0);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if let Some(field) = st.editing_field {
                    let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
                    match wparam.0 {
                        VK_ESCAPE => {
                            st.editing_field = None;
                            st.edit_buffer.clear();
                            st.status_message = String::from("Edición cancelada");
                            st.redraw();
                        }
                        VK_BACK => {
                            st.edit_buffer.pop();
                            st.redraw();
                        }
                        VK_V if ctrl => {
                            if let Some(txt) = read_clipboard_text_win32(hwnd) {
                                let clean: String = txt.chars().filter(|c| !c.is_control()).take(128).collect();
                                st.edit_buffer.push_str(&clean);
                                st.redraw();
                            }
                        }
                        VK_RETURN => {
                            let val = std::mem::take(&mut st.edit_buffer);
                            st.editing_field = None;
                            st.post_event(SettingsEvent::CommitField(field, val));
                        }
                        _ => {}
                    }
                    return LRESULT(0);
                }
                if let Some(hk_act) = st.capturing_hotkey {
                    st.handle_capture_key(hk_act, wparam.0 as u32);
                    return LRESULT(0);
                }
                if msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    return LRESULT(0);
                }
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
