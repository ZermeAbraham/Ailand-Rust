//! Lazy Settings window lifecycle (0 MB when closed), inline text field commits
//! (IMAP, Discord, DPAPI secrets, Weather city geocoding), and IMAP TLS test.

use std::sync::mpsc;

use ailand_core::{is_imap_provider_available, SettingsSection};
use ailand_productivity::{search_city_geocoding, test_imap_connection, ImapConfig};
use ailand_render::SettingsTextField;
use ailand_vault::{wipe_string, SecretString};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::settings_win::{SettingsEvent, SettingsInitData, SettingsWindow};

use super::quick_ask_ctl::SECRET_GEMINI_KEY;
use super::services_ctl::SECRET_IMAP_PASS;
use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_SETTINGS};

pub(super) const SECRET_DISCORD_SECRET: &str = "discord_client_secret";

impl AppState {
    fn build_settings_init(
        &mut self,
        initial_section: SettingsSection,
        initial_integrations_scroll: usize,
    ) -> SettingsInitData {
        self.refresh_vault_meta();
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
            island_monitor_label: self.island_monitor_label(),
            profiles: self.profiles.clone(),
            gemini_key_configured: gemini_ok,
            imap_pass_configured: imap_ok,
            discord_secret_configured: discord_ok,
            otp_diag: self.otp_diag.clone(),
            gamepad_summary: self.gamepad_summary(),
            start_with_windows: crate::services::is_startup_enabled(),
            eco_mode_active: self.model.is_eco_mode(),
            system_battery_saver: self.model.system_battery_saver,
            smooth_lite_active: self.model.smooth_lite_active,
            hotkey_statuses: self.hotkey_statuses.clone(),
            initial_section,
            initial_integrations_scroll,
            vault: self.build_vault_settings_view(),
            update: self.updater_state.to_settings_view(),
        }
    }

    pub(super) fn push_settings_update(&mut self, status: String) {
        if self.settings_win.is_none() {
            return;
        }
        let data = self.build_settings_init(SettingsSection::General, 0);
        if let Some(ref sw) = self.settings_win {
            sw.update_state(data, status);
        }
    }

    pub(super) fn open_settings_window(&mut self) {
        self.open_settings_section(SettingsSection::General);
    }

    pub(super) fn open_settings_vault(&mut self) {
        self.open_settings_section_scrolled(SettingsSection::Integrations, 16);
    }

    pub(super) fn open_settings_section(&mut self, section: SettingsSection) {
        self.open_settings_section_scrolled(section, 0);
    }

    fn open_settings_section_scrolled(&mut self, section: SettingsSection, integrations_scroll: usize) {
        if let Some(ref sw) = self.settings_win {
            sw.focus_section(section, integrations_scroll);
            return;
        }
        let data = self.build_settings_init(section, integrations_scroll);
        let (tx, rx) = mpsc::channel();
        let shared_gpu = self.render.shared_graphics();
        if let Ok(sw) = SettingsWindow::open(
            self.hwnd, WM_APP_SETTINGS, tx, self.screen, self.dpi, self.scale, &shared_gpu, data,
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
                    self.vault_state.clear_settings_setup_secrets();
                    if self.vault_state.session.is_none() {
                        self.vault_state.meta = None;
                        self.vault_state.last_context = None;
                    }
                    if !self.anim_timer_active {
                        let empty_ws = !(self.model.media.has_media && self.model.media.is_playing);
                        self.trim_idle_resources_with_ws(empty_ws);
                    } else {
                        crate::memory::compact_heaps();
                        self.pending_post_lazy_trim = true;
                    }
                }
                SettingsEvent::Action(act) => self.handle_settings_action(act),
                SettingsEvent::CommitField(field, val) => self.handle_settings_field(field, val),
            }
        }
    }

    fn handle_settings_field(&mut self, field: SettingsTextField, mut raw: String) {
        let mut status = String::new();
        let mut persist = false;
        let mut sync_imap = false;
        match field {
            SettingsTextField::VaultMasterPassword => {
                self.vault_state.master_pass_input = SecretString::from_str_copy(&raw);
                wipe_string(&mut raw);
                let len = self.vault_state.master_pass_input.char_count();
                status = if len > 0 {
                    format!("Clave maestra lista en RAM ({len} caracteres · no se guarda en disco)")
                } else {
                    "Clave maestra vaciada".into()
                };
                self.push_settings_update(status);
                return;
            }
            SettingsTextField::VaultApiClientSecret => {
                let trimmed = raw.trim();
                self.vault_state.api_client_secret_input = SecretString::from_str_copy(trimmed);
                wipe_string(&mut raw);
                status = if !self.vault_state.api_client_secret_input.is_empty() {
                    "client_secret listo en RAM (se cifrará con DPAPI al conectar)".into()
                } else {
                    "client_secret vaciado".into()
                };
                self.push_settings_update(status);
                return;
            }
            _ => {}
        }
        let val = raw.trim();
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
            SettingsTextField::DiscordChannelUrl => {
                self.model.settings.discord_channel_url = val.to_string();
                persist = true;
                status = "Canal de voz Discord guardado".into();
            }
            SettingsTextField::DiscordTriggerGames => {
                self.model.settings.discord_trigger_games = val.to_string();
                persist = true;
                status = "Juegos disparadores Discord guardados".into();
            }
            SettingsTextField::GeminiApiKey => {
                if val.len() < 12 {
                    status = "Clave Gemini demasiado corta".into();
                } else if let Some(db) = self.ensure_storage() {
                    if db.set_secret(SECRET_GEMINI_KEY, val) {
                        status = "Gemini API Key cifrada con DPAPI y guardada".into();
                    } else {
                        status = "Error DPAPI al cifrar la clave".into();
                    }
                }
            }
            SettingsTextField::WeatherCity => {
                if val.len() < 2 {
                    status = "Escribe al menos 2 letras para buscar ciudad".into();
                } else {
                    self.spawn_weather_city_lookup(val.to_string());
                    status = format!("Buscando «{val}» en Open-Meteo…");
                }
            }
            SettingsTextField::VaultServerUrl => {
                self.vault_state.server_input = if val.is_empty() {
                    String::from("https://vault.bitwarden.com")
                } else {
                    val.to_string()
                };
                status = format!("Servidor Bitwarden: {}", self.vault_state.server_input);
            }
            SettingsTextField::VaultEmail => {
                self.vault_state.email_input = val.to_string();
                status = "Correo Bitwarden actualizado".into();
            }
            SettingsTextField::VaultTwoFactorCode => {
                self.vault_state.two_factor_input =
                    val.chars().filter(|c| !c.is_whitespace()).collect();
                status = if self.vault_state.two_factor_input.is_empty() {
                    "Código 2FA vaciado".into()
                } else {
                    "Código 2FA listo · pulsa Conectar o Enter".into()
                };
            }
            SettingsTextField::VaultApiClientId => {
                self.vault_state.api_client_id_input = val.to_string();
                status = "API client_id actualizado".into();
            }
            SettingsTextField::VaultMasterPassword | SettingsTextField::VaultApiClientSecret => {}
        }
        if persist {
            self.persist_settings();
        }
        if sync_imap {
            self.sync_imap_watcher();
        }
        self.push_settings_update(status);
    }

    pub(super) fn spawn_imap_test(&mut self) {
        if self
            .imap_test_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            self.push_settings_update("Ya hay una prueba IMAP en curso…".into());
            return;
        }
        let s = &self.model.settings;
        let cfg = ImapConfig {
            provider: s.imap_provider.clone(),
            host: s.imap_host.clone(),
            port: s.imap_port,
            email: s.imap_email.clone(),
            password: self
                .ensure_storage()
                .and_then(|db| db.get_secret(SECRET_IMAP_PASS))
                .unwrap_or_default(),
            initial_uidvalidity: None,
            initial_last_uid: None,
        };
        let busy = std::sync::Arc::clone(&self.imap_test_in_flight);
        let busy_err = std::sync::Arc::clone(&self.imap_test_in_flight);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-imap-test".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (title, body) = match test_imap_connection(&cfg) {
                    Ok(ok_msg) => ("IMAP OK".into(), ok_msg),
                    Err(err) => ("Error IMAP".into(), err),
                };
                busy.store(false, std::sync::atomic::Ordering::Release);
                let _ = tx.send(AsyncToast::Show { title, body, tv_state: None });
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                    );
                }
            });
        if spawned.is_err() {
            busy_err.store(false, std::sync::atomic::Ordering::Release);
        }
    }

    fn spawn_weather_city_lookup(&self, query: String) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("ailand-geocode".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let res = search_city_geocoding(&query);
                let _ = tx.send(AsyncToast::WeatherCityResolved(res));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                    );
                }
            });
    }
}
