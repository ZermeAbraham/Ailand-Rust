//! Lazy Settings window lifecycle (0 MB when closed), Integrations (OTP/WinRT/IMAP/DPAPI),
//! and live customizable hotkeys management.

use std::sync::mpsc;

use ailand_core::{imap_preset_next, is_imap_provider_available, SettingsSection};
use ailand_gaming::{capture_current_profile, launch_or_focus_playnite, save_profiles};
use ailand_productivity::{test_imap_connection, ClipboardService, ImapConfig, ShelfPasteData};
use ailand_render::{SettingsAction, SettingsTextField};
use ailand_storage::unix_now_sec;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::settings_win::{SettingsEvent, SettingsInitData, SettingsWindow};

use super::services_ctl::SECRET_IMAP_PASS;
use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_SETTINGS};

const SECRET_GEMINI_KEY: &str = "gemini_api_key";
const SECRET_DISCORD_SECRET: &str = "discord_client_secret";

impl AppState {
    fn build_settings_init(&mut self, initial_section: SettingsSection) -> SettingsInitData {
        let (gemini_ok, imap_ok, discord_ok) = if let Some(db) = self.ensure_storage() {
            (
                db.has_secret(SECRET_GEMINI_KEY),
                db.has_secret(SECRET_IMAP_PASS),
                db.has_secret(SECRET_DISCORD_SECRET),
            )
        } else {
            (false, false, false)
        };
        SettingsInitData {
            settings: self.model.settings.clone(),
            profiles: self.profiles.clone(),
            gemini_key_configured: gemini_ok,
            imap_pass_configured: imap_ok,
            discord_secret_configured: discord_ok,
            otp_diag: self.otp_diag.clone(),
            gamepad_summary: self.gamepad_summary(),
            start_with_windows: crate::services::is_startup_enabled(),
            hotkey_statuses: self.hotkey_statuses.clone(),
            initial_section,
        }
    }

    pub(super) fn push_settings_update(&mut self, status: String) {
        if self.settings_win.is_none() {
            return;
        }
        let data = self.build_settings_init(SettingsSection::General);
        if let Some(ref sw) = self.settings_win {
            sw.update_state(data, status);
        }
    }

    pub(super) fn open_settings_window(&mut self) {
        self.open_settings_section(SettingsSection::General);
    }

    pub(super) fn open_settings_section(&mut self, section: SettingsSection) {
        if let Some(ref sw) = self.settings_win {
            sw.focus();
            return;
        }
        let data = self.build_settings_init(section);
        let (tx, rx) = mpsc::channel();
        if let Ok(sw) = SettingsWindow::open(
            self.hwnd,
            WM_APP_SETTINGS,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
            data,
        ) {
            self.settings_win = Some(sw);
            self.settings_rx = Some(rx);
        }
    }

    pub(super) fn on_settings_events(&mut self) {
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
                SettingsEvent::CommitField(field, val) => self.handle_settings_field(field, val),
            }
        }
    }

    fn handle_settings_field(&mut self, field: SettingsTextField, raw: String) {
        let val = raw.trim();
        let mut status = String::new();
        let mut persist = false;
        let mut sync_imap = false;
        match field {
            SettingsTextField::ImapHost => {
                if let Err(e) = is_imap_provider_available("custom", val) {
                    status = e.into();
                } else {
                    self.model.settings.imap_host = val.to_string();
                    persist = true;
                    sync_imap = true;
                    status = "Servidor IMAP guardado".into();
                }
            }
            SettingsTextField::ImapPort => {
                if let Ok(p) = val.parse::<u16>() {
                    if p > 0 {
                        self.model.settings.imap_port = p;
                        persist = true;
                        sync_imap = true;
                        status = format!("Puerto IMAP guardado ({p})");
                    } else {
                        status = "Puerto inválido".into();
                    }
                } else {
                    status = "Escribe un puerto numérico válido (ej. 993)".into();
                }
            }
            SettingsTextField::ImapEmail => {
                self.model.settings.imap_email = val.to_string();
                persist = true;
                sync_imap = true;
                status = "Correo IMAP guardado".into();
            }
            SettingsTextField::ImapPassword => {
                if val.is_empty() {
                    status = "Contraseña vacía (sin cambios)".into();
                } else if let Some(db) = self.ensure_storage() {
                    if db.set_secret(SECRET_IMAP_PASS, val) {
                        sync_imap = true;
                        status = "Contraseña de app IMAP cifrada con DPAPI".into();
                    } else {
                        status = "Error DPAPI al cifrar la contraseña".into();
                    }
                }
            }
            SettingsTextField::DiscordClientId => {
                self.model.settings.discord_client_id = val.to_string();
                persist = true;
                status = "Discord Client ID guardado".into();
            }
            SettingsTextField::DiscordSecret => {
                if val.is_empty() {
                    status = "Secret vacío (sin cambios)".into();
                } else if let Some(db) = self.ensure_storage() {
                    if db.set_secret(SECRET_DISCORD_SECRET, val) {
                        status = "Discord Client Secret cifrado con DPAPI".into();
                    } else {
                        status = "Error DPAPI al cifrar secret".into();
                    }
                }
            }
        }
        if persist {
            self.persist_settings();
        }
        if sync_imap {
            self.sync_imap_watcher();
        }
        self.push_settings_update(status);
    }

    fn spawn_imap_test(&mut self) {
        let s = &self.model.settings;
        let provider = s.imap_provider.clone();
        let host = s.imap_host.clone();
        let port = s.imap_port;
        let email = s.imap_email.clone();
        let password = self
            .ensure_storage()
            .and_then(|db| db.get_secret(SECRET_IMAP_PASS))
            .unwrap_or_default();
        let cfg = ImapConfig {
            provider,
            host,
            port,
            email,
            password,
        };
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("ailand-imap-test".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (title, body) = match test_imap_connection(&cfg) {
                    Ok(ok_msg) => ("IMAP OK".into(), ok_msg),
                    Err(err) => ("Error IMAP".into(), err),
                };
                let _ = tx.send(AsyncToast::Show {
                    title,
                    body,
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
                self.model.settings.audio_reactive_waves =
                    !self.model.settings.audio_reactive_waves;
                self.sync_media_visualizer_state();
                self.sync_media_timer();
            }
            SettingsAction::CycleAuraIntensity => self.model.settings.cycle_aura_intensity(),
            SettingsAction::ToggleHoverOpen => {
                self.model.settings.hover_to_open = !self.model.settings.hover_to_open;
            }
            SettingsAction::ToggleAutoClose => {
                self.model.settings.auto_close_on_leave = !self.model.settings.auto_close_on_leave;
            }
            SettingsAction::ToggleSmartBrowserPeek => {
                self.model.settings.smart_browser_peek = !self.model.settings.smart_browser_peek;
                if self.model.settings.smart_browser_peek {
                    self.start_gaming_monitors();
                } else {
                    self.model.smart_peek_active = false;
                    self.on_game_state_changed();
                }
            }
            SettingsAction::ToggleOledCare => {
                self.model.settings.oled_care = !self.model.settings.oled_care;
                self.sync_oled_timer();
            }
            SettingsAction::ToggleGameHide => {
                self.model.settings.game_mode_hide_island =
                    !self.model.settings.game_mode_hide_island;
                if !self.model.settings.game_mode_hide_island && self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
            }
            SettingsAction::ToggleHaptics => {
                self.model.settings.gamepad_haptics = !self.model.settings.gamepad_haptics;
            }
            SettingsAction::CycleClipTexts => {
                self.model.settings.clipboard_max_texts =
                    match self.model.settings.clipboard_max_texts {
                        0..=19 => 30,
                        20..=44 => 60,
                        45..=89 => 120,
                        _ => 15,
                    };
            }
            SettingsAction::CycleClipImages => {
                self.model.settings.clipboard_max_images =
                    match self.model.settings.clipboard_max_images {
                        0..=7 => 10,
                        8..=14 => 20,
                        15..=29 => 40,
                        _ => 5,
                    };
            }
            SettingsAction::ToggleModClipboard => {
                self.model.settings.mod_clipboard = !self.model.settings.mod_clipboard;
                if !self.model.settings.mod_clipboard
                    && self.model.active_tab == ailand_core::HubTab::Clipboard
                {
                    self.model.active_tab = ailand_core::HubTab::Home;
                }
                self.sync_productivity_hooks();
            }
            SettingsAction::ToggleModShelf => {
                self.model.settings.mod_shelf = !self.model.settings.mod_shelf;
                if !self.model.settings.mod_shelf
                    && self.model.active_tab == ailand_core::HubTab::Shelf
                {
                    self.model.active_tab = ailand_core::HubTab::Home;
                }
                self.sync_productivity_hooks();
                self.sync_download_monitor();
            }
            SettingsAction::ToggleModWeather => {
                self.model.settings.mod_weather = !self.model.settings.mod_weather;
                if !self.model.settings.mod_weather
                    && self.model.active_tab == ailand_core::HubTab::Weather
                {
                    self.model.active_tab = ailand_core::HubTab::Home;
                }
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
                self.sync_imap_watcher();
            }
            SettingsAction::ToggleOtpAllowAnyApp => {
                self.model.settings.otp_allow_any_app = !self.model.settings.otp_allow_any_app;
                status = if self.model.settings.otp_allow_any_app {
                    "OTP acepta notificaciones de cualquier app".into()
                } else {
                    "OTP restringido a lista permitida".into()
                };
            }
            SettingsAction::RecheckNotifPermission => {
                persist = false;
                self.model.settings.mod_notifications = true;
                self.notif_service = None;
                self.sync_notification_service();
                status = "Reverificando permiso WinRT de notificaciones…".into();
            }
            SettingsAction::ToggleImapEnabled => {
                self.model.settings.imap_enabled = !self.model.settings.imap_enabled;
                self.sync_imap_watcher();
                status = self.otp_diag.imap_status.clone();
            }
            SettingsAction::CycleImapProvider => {
                let (pid, lbl, def_host, def_port) =
                    imap_preset_next(&self.model.settings.imap_provider);
                self.model.settings.imap_provider = pid.into();
                if !def_host.is_empty() {
                    self.model.settings.imap_host = def_host.into();
                }
                self.model.settings.imap_port = def_port;
                self.sync_imap_watcher();
                status = format!("Proveedor IMAP: {lbl}");
            }
            SettingsAction::TestImapConnection => {
                persist = false;
                self.spawn_imap_test();
                status = "Probando conexión IMAP TLS…".into();
            }
            SettingsAction::ClearImapPassword => {
                persist = false;
                if let Some(db) = self.ensure_storage() {
                    db.delete_secret(SECRET_IMAP_PASS);
                }
                self.sync_imap_watcher();
                status = "Contraseña IMAP eliminada".into();
            }
            SettingsAction::ToggleModDiscord => {
                self.model.settings.mod_discord = !self.model.settings.mod_discord;
            }
            SettingsAction::ToggleModNotifications => {
                self.model.settings.mod_notifications = !self.model.settings.mod_notifications;
                self.sync_notification_service();
                status = if self.model.settings.mod_notifications {
                    "Iniciando escucha WinRT de notificaciones…".into()
                } else {
                    "Notificaciones WinRT desactivadas (0 MB)".into()
                };
            }
            SettingsAction::ToggleHdrAll => {
                persist = false;
                self.spawn_hdr_toggle();
                status = "Alternando HDR…".into();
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
                    status = format!("Aplicando «{}»…", p.name);
                    self.spawn_apply_profile(p, Some(is_tv));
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
            SettingsAction::LaunchOrDetectPlaynite => {
                persist = false;
                let (_, msg) = launch_or_focus_playnite(&self.model.settings.playnite_path);
                status = msg;
            }
            SettingsAction::TestOtpCopy => {
                persist = false;
                self.trigger_demo_otp_banner();
                status = "Banner OTP demo mostrado (pulsa [Pegar] en la isla)".into();
            }
            SettingsAction::PasteGeminiKey => {
                persist = false;
                match ClipboardService::read_clipboard_for_shelf(self.hwnd) {
                    Some(ShelfPasteData::Text(raw)) => {
                        let key = raw.trim();
                        if key.len() < 12 {
                            status = "El texto copiado no parece una Gemini API Key".into();
                        } else if let Some(db) = self.ensure_storage() {
                            if db.set_secret(SECRET_GEMINI_KEY, key) {
                                status = "Gemini API Key cifrada con DPAPI y guardada".into();
                            } else {
                                status = "Error DPAPI al cifrar la clave".into();
                            }
                        }
                    }
                    _ => {
                        status = "Copia primero tu Gemini API Key al portapapeles".into();
                    }
                }
            }
            SettingsAction::ClearGeminiKey => {
                persist = false;
                if let Some(db) = self.ensure_storage() {
                    db.delete_secret(SECRET_GEMINI_KEY);
                }
                status = "Gemini API Key eliminada".into();
            }
            SettingsAction::SetHotkey(hk_act, binding) => {
                let res = self.model.settings.hotkeys.set(hk_act, binding);
                if let Some(err) = res.error_message() {
                    persist = false;
                    status = err;
                } else {
                    self.register_hotkeys();
                    status = self
                        .hotkey_statuses
                        .iter()
                        .find(|(a, _, _)| *a == hk_act)
                        .map(|(_, ok, msg)| {
                            if *ok {
                                format!("Atajo «{}» guardado", hk_act.label())
                            } else {
                                msg.clone()
                            }
                        })
                        .unwrap_or_else(|| "Atajo actualizado".into());
                }
            }
            SettingsAction::ClearHotkey(hk_act) => {
                self.model
                    .settings
                    .hotkeys
                    .set(hk_act, ailand_core::HotkeyBinding::empty());
                self.register_hotkeys();
                status = format!("Atajo «{}» desactivado", hk_act.label());
            }
            SettingsAction::ResetHotkeys => {
                self.model.settings.hotkeys.reset_defaults();
                self.register_hotkeys();
                status = "Atajos restaurados a valores predeterminados".into();
            }
            SettingsAction::ToggleStartWithWindows => {
                persist = false;
                let next = !crate::services::is_startup_enabled();
                status = match crate::services::set_startup_enabled(next) {
                    Ok(()) if next => "Inicio con Windows activado".into(),
                    Ok(()) => "Inicio con Windows desactivado".into(),
                    Err(e) => e,
                };
            }
            SettingsAction::CheckUpdates => {
                persist = false;
                self.spawn_check_updates();
                status = "Buscando actualizaciones en GitHub Releases…".into();
            }
            SettingsAction::Close
            | SettingsAction::Minimize
            | SettingsAction::SelectSection(_)
            | SettingsAction::StartCaptureHotkey(_)
            | SettingsAction::FocusTextField(_) => {
                persist = false;
            }
        }
        if persist {
            self.persist_settings();
        }
        self.push_settings_update(status);
        if !self.model.in_game_hidden {
            self.refresh_telemetry();
            let _ = self.render.render(&self.model, true);
        }
    }
}
