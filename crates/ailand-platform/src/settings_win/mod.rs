//! Independent lazy frameless Settings window (0 MB RAM when closed).
//! Supports scrollable Hotkeys & Integrations with inline keyboard-editable fields (DPAPI secrets).

mod wndproc;

use std::cell::RefCell;
use std::sync::mpsc::Sender;

use ailand_core::{
    validate_hotkey_binding, AppSettings, DisplayAudioProfile, DisplayMonitorInfo, HotkeyAction,
    HotkeyBinding, HotkeyValidation, OtpDiagnostic, ScreenRect, SettingsSection, HK_MOD_ALT,
    HK_MOD_CONTROL, HK_MOD_SHIFT, HK_MOD_WIN, SETTINGS_WIN_H, SETTINGS_WIN_W,
};
use ailand_gaming::{find_playnite_exe, is_discord_ipc_available, list_displays};
use ailand_render::{
    RenderEngine, SettingsAction, SettingsTextField, SettingsViewState, SharedGraphics,
    UpdateSettingsView, VaultSettingsView, INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};
use ailand_vault::wipe_string;
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, IsWindow, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, IDC_ARROW, SW_SHOW, WNDCLASSEXW, WS_EX_APPWINDOW,
    WS_EX_NOREDIRECTIONBITMAP, WS_MINIMIZEBOX, WS_POPUP,
};

use crate::telemetry::sample_memory;

pub enum SettingsEvent {
    Action(SettingsAction),
    CommitField(SettingsTextField, String),
    Closed,
}

/// Snapshot passed when opening or refreshing the Settings window.
pub struct SettingsInitData {
    pub settings: AppSettings,
    pub island_monitor_label: String,
    pub profiles: Vec<DisplayAudioProfile>,
    pub gemini_key_configured: bool,
    pub imap_pass_configured: bool,
    pub discord_secret_configured: bool,
    pub otp_diag: OtpDiagnostic,
    pub gamepad_summary: String,
    pub start_with_windows: bool,
    pub eco_mode_active: bool,
    pub system_battery_saver: bool,
    pub smooth_lite_active: bool,
    pub hotkey_statuses: Vec<(HotkeyAction, bool, String)>,
    pub initial_section: SettingsSection,
    pub initial_integrations_scroll: usize,
    pub vault: VaultSettingsView,
    pub update: UpdateSettingsView,
}

pub(super) struct SettingsWinState {
    pub(super) parent_hwnd: HWND,
    pub(super) notify_msg: u32,
    pub(super) tx: Sender<SettingsEvent>,
    pub(super) render: RenderEngine,
    pub(super) scale: f32,
    pub(super) section: SettingsSection,
    pub(super) settings: AppSettings,
    pub(super) island_monitor_label: String,
    pub(super) displays: Vec<DisplayMonitorInfo>,
    pub(super) profiles: Vec<DisplayAudioProfile>,
    pub(super) discord_online: bool,
    pub(super) playnite_found: bool,
    pub(super) gemini_key_configured: bool,
    pub(super) imap_pass_configured: bool,
    pub(super) discord_secret_configured: bool,
    pub(super) otp_diag: OtpDiagnostic,
    pub(super) gamepad_summary: String,
    pub(super) start_with_windows: bool,
    pub(super) eco_mode_active: bool,
    pub(super) system_battery_saver: bool,
    pub(super) smooth_lite_active: bool,
    pub(super) displays_scroll: usize,
    pub(super) hotkey_scroll: usize,
    pub(super) integrations_scroll: usize,
    pub(super) editing_field: Option<SettingsTextField>,
    pub(super) edit_buffer: String,
    pub(super) edit_replace_on_input: bool,
    pub(super) edit_dirty: bool,
    pub(super) capturing_hotkey: Option<HotkeyAction>,
    pub(super) hotkey_statuses: Vec<(HotkeyAction, bool, String)>,
    pub(super) status_message: String,
    pub(super) hover_id: Option<SettingsAction>,
    pub(super) tracking_leave: bool,
    pub(super) vault: VaultSettingsView,
    pub(super) update: UpdateSettingsView,
}

impl Drop for SettingsWinState {
    fn drop(&mut self) {
        wipe_string(&mut self.edit_buffer);
    }
}

fn is_secret_field(f: SettingsTextField) -> bool {
    matches!(
        f,
        SettingsTextField::ImapPassword
            | SettingsTextField::DiscordSecret
            | SettingsTextField::GeminiApiKey
            | SettingsTextField::VaultMasterPassword
            | SettingsTextField::VaultApiClientSecret
    )
}

impl SettingsWinState {
    pub(super) fn redraw(&mut self) {
        let mem = sample_memory();
        let backend_name = self.render.backend_name();
        let st = SettingsViewState {
            section: self.section,
            settings: &self.settings,
            displays: &self.displays,
            island_monitor_label: &self.island_monitor_label,
            profiles: &self.profiles,
            private_mb: mem.private_mb,
            ws_mb: mem.working_set_mb,
            backend_name,
            discord_ipc_online: self.discord_online,
            playnite_found: self.playnite_found,
            gemini_key_configured: self.gemini_key_configured,
            imap_pass_configured: self.imap_pass_configured,
            discord_secret_configured: self.discord_secret_configured,
            otp_diag: &self.otp_diag,
            gamepad_summary: &self.gamepad_summary,
            start_with_windows: self.start_with_windows,
            eco_mode_active: self.eco_mode_active,
            system_battery_saver: self.system_battery_saver,
            smooth_lite_active: self.smooth_lite_active,
            displays_scroll: self.displays_scroll,
            hotkey_scroll: self.hotkey_scroll,
            integrations_scroll: self.integrations_scroll,
            editing_field: self.editing_field,
            edit_buffer: &self.edit_buffer,
            capturing_hotkey: self.capturing_hotkey,
            hotkey_statuses: &self.hotkey_statuses,
            status_message: &self.status_message,
            hover_id: self.hover_id,
            vault: &self.vault,
            update: &self.update,
        };
        let _ = self.render.render_settings(&st, false);
    }

    pub(super) fn post_event(&self, ev: SettingsEvent) {
        let _ = self.tx.send(ev);
        unsafe {
            let _ = PostMessageW(Some(self.parent_hwnd), self.notify_msg, WPARAM(0), LPARAM(0));
        }
    }

    pub(super) fn seed_field_buffer(&mut self, field: SettingsTextField) {
        wipe_string(&mut self.edit_buffer);
        self.editing_field = Some(field);
        self.capturing_hotkey = None;
        self.edit_buffer = match field {
            SettingsTextField::ImapHost => self.settings.imap_host.clone(),
            SettingsTextField::ImapPort => self.settings.imap_port.to_string(),
            SettingsTextField::ImapEmail => self.settings.imap_email.clone(),
            SettingsTextField::ImapPassword => String::new(),
            SettingsTextField::DiscordClientId => self.settings.discord_client_id.clone(),
            SettingsTextField::DiscordSecret => String::new(),
            SettingsTextField::DiscordChannelUrl => self.settings.discord_channel_url.clone(),
            SettingsTextField::DiscordTriggerGames => self.settings.discord_trigger_games.clone(),
            SettingsTextField::GeminiApiKey => String::new(),
            SettingsTextField::WeatherCity => String::new(),
            SettingsTextField::VaultServerUrl => self.vault.server_url.clone(),
            SettingsTextField::VaultEmail => self.vault.email.clone(),
            SettingsTextField::VaultMasterPassword => String::new(),
            SettingsTextField::VaultTwoFactorCode => self.vault.two_factor_code.clone(),
            SettingsTextField::VaultApiClientId => self.vault.api_client_id.clone(),
            SettingsTextField::VaultApiClientSecret => String::new(),
        };
        self.edit_replace_on_input = !self.edit_buffer.is_empty();
        self.edit_dirty = false;
        self.status_message = if is_secret_field(field) {
            String::from("Campo sensible (solo RAM) · Ctrl+V pega · Enter guarda · Esc cancela")
        } else {
            String::from("Escribe o Ctrl+V (reemplaza) · Enter o clic fuera guarda · Esc cancela")
        };
        self.redraw();
    }

    pub(super) fn commit_editing_field(&mut self) {
        let Some(field) = self.editing_field.take() else {
            return;
        };
        self.edit_replace_on_input = false;
        let dirty = std::mem::take(&mut self.edit_dirty);
        let mut val = std::mem::take(&mut self.edit_buffer);
        wipe_string(&mut self.edit_buffer);
        if dirty {
            self.post_event(SettingsEvent::CommitField(field, val));
        } else {
            wipe_string(&mut val);
        }
    }

    pub(super) fn handle_capture_key(&mut self, act: HotkeyAction, vk: u32) {
        if vk == 0x1B {
            self.capturing_hotkey = None;
            self.status_message = String::from("Captura cancelada");
            self.redraw();
            return;
        }
        if vk == 0x08 || vk == 0x2E {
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
        shared_gpu: &SharedGraphics,
        init: SettingsInitData,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativeSettingsWin");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc::settings_wnd_proc),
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
                WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand — Configuración"),
                WS_POPUP | WS_MINIMIZEBOX,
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
        if ailand_render::is_windows_11_or_later() {
            let use_hb = BOOL::from(true);
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_HOSTBACKDROPBRUSH,
                    (&use_hb as *const BOOL).cast(),
                    std::mem::size_of::<BOOL>() as u32,
                );
            }
        }

        let render = match RenderEngine::new_shared(
            shared_gpu, hwnd, pw as u32, ph as u32, dpi, init.settings.theme, true,
        ) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let playnite_found = find_playnite_exe(&init.settings.playnite_path).is_some();
        let mut st = SettingsWinState {
            parent_hwnd,
            notify_msg,
            tx,
            render,
            scale: scale.max(0.5),
            section: init.initial_section,
            settings: init.settings,
            island_monitor_label: init.island_monitor_label,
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
            eco_mode_active: init.eco_mode_active,
            system_battery_saver: init.system_battery_saver,
            smooth_lite_active: init.smooth_lite_active,
            displays_scroll: 0,
            hotkey_scroll: 0,
            integrations_scroll: init
                .initial_integrations_scroll
                .min(INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS)),
            editing_field: None,
            edit_buffer: String::new(),
            edit_replace_on_input: false,
            edit_dirty: false,
            capturing_hotkey: None,
            hotkey_statuses: init.hotkey_statuses,
            status_message: String::new(),
            hover_id: None,
            tracking_leave: false,
            vault: init.vault,
            update: init.update,
        };
        st.redraw();
        let raw: *mut RefCell<SettingsWinState> = Box::into_raw(Box::new(RefCell::new(st)));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn update_state(&self, data: SettingsInitData, status_message: String) {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *const RefCell<SettingsWinState>;
        if !ptr.is_null() {
            if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                st.settings = data.settings;
                st.island_monitor_label = data.island_monitor_label;
                st.profiles = data.profiles;
                let max_disp = st.profiles.len().saturating_sub(ailand_render::DISPLAYS_VISIBLE_PROFILES);
                st.displays_scroll = st.displays_scroll.min(max_disp);
                st.displays = list_displays();
                st.playnite_found = find_playnite_exe(&st.settings.playnite_path).is_some();
                st.discord_online = is_discord_ipc_available();
                st.gemini_key_configured = data.gemini_key_configured;
                st.imap_pass_configured = data.imap_pass_configured;
                st.discord_secret_configured = data.discord_secret_configured;
                st.otp_diag = data.otp_diag;
                st.gamepad_summary = data.gamepad_summary;
                st.start_with_windows = data.start_with_windows;
                st.eco_mode_active = data.eco_mode_active;
                st.system_battery_saver = data.system_battery_saver;
                st.smooth_lite_active = data.smooth_lite_active;
                st.hotkey_statuses = data.hotkey_statuses;
                st.vault = data.vault;
                st.update = data.update;
                st.status_message = status_message;
                st.redraw();
            }
        }
    }

    pub fn focus_section(&self, section: SettingsSection, integrations_scroll: usize) {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *const RefCell<SettingsWinState>;
        if !ptr.is_null() {
            if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                st.commit_editing_field();
                st.section = section;
                if section == SettingsSection::Integrations {
                    st.integrations_scroll = integrations_scroll
                        .min(INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS));
                }
                st.redraw();
            }
        }
        self.focus();
    }

    pub fn recreate_graphics(&self, shared: &SharedGraphics, theme: ailand_core::ThemeId) {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *const RefCell<SettingsWinState>;
        if !ptr.is_null() {
            if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                if st.render.recreate_shared(shared, theme).is_ok() {
                    st.redraw();
                }
            }
        }
    }

    pub fn focus(&self) {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn close(self) {
        // `Drop` handles DestroyWindow if still valid.
        drop(self);
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
