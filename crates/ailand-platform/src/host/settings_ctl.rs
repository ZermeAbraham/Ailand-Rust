//! Lazy Settings window lifecycle (0 MB when closed), Integrations (OTP/Playnite/DPAPI),
//! and live customizable hotkeys management.

use std::sync::mpsc;

use ailand_gaming::{capture_current_profile, copy_otp_excluded, launch_or_focus_playnite, save_profiles};
use ailand_productivity::{ClipboardService, ShelfPasteData};
use ailand_render::SettingsAction;
use ailand_storage::unix_now_sec;

use crate::settings_win::{SettingsEvent, SettingsWindow};

use super::{AppState, WM_APP_SETTINGS};

const SECRET_GEMINI_KEY: &str = "gemini_api_key";

impl AppState {
    pub(super) fn gemini_key_configured(&mut self) -> bool {
        self.ensure_storage()
            .is_some_and(|db| db.has_secret(SECRET_GEMINI_KEY))
    }

    pub(super) fn push_settings_update(&mut self, status: String) {
        let gemini_ok = self.gemini_key_configured();
        let gp_summary = self.gamepad_summary();
        if let Some(ref sw) = self.settings_win {
            sw.update_state(
                self.model.settings.clone(),
                self.profiles.clone(),
                gemini_ok,
                gp_summary,
                self.hotkey_statuses.clone(),
                status,
            );
        }
    }

    pub(super) fn open_settings_window(&mut self) {
        if let Some(ref sw) = self.settings_win {
            sw.focus();
            return;
        }
        let gemini_ok = self.gemini_key_configured();
        let gp_summary = self.gamepad_summary();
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
            gemini_ok,
            gp_summary,
            self.hotkey_statuses.clone(),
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
            }
            SettingsAction::ToggleModShelf => {
                self.model.settings.mod_shelf = !self.model.settings.mod_shelf;
                if !self.model.settings.mod_shelf
                    && self.model.active_tab == ailand_core::HubTab::Shelf
                {
                    self.model.active_tab = ailand_core::HubTab::Home;
                }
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
            }
            SettingsAction::ToggleModDiscord => {
                self.model.settings.mod_discord = !self.model.settings.mod_discord;
            }
            SettingsAction::ToggleModNotifications => {
                self.model.settings.mod_notifications = !self.model.settings.mod_notifications;
                self.sync_notification_service();
                status = if self.model.settings.mod_notifications {
                    if self.notif_status.is_empty() {
                        "Iniciando escucha WinRT de notificaciones...".into()
                    } else {
                        self.notif_status.clone()
                    }
                } else {
                    "Notificaciones WinRT desactivadas (0 MB)".into()
                };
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
                    status = format!("Aplicando «{}»...", p.name);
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
                let ok = copy_otp_excluded(self.hwnd, "482910");
                status = if ok {
                    "OTP 482910 copiado con exclusión Win+V y nube".into()
                } else {
                    "No se pudo escribir en el portapapeles".into()
                };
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
            SettingsAction::CheckUpdates => {
                persist = false;
                self.spawn_check_updates();
                status = "Buscando actualizaciones en GitHub Releases…".into();
            }
            SettingsAction::Close
            | SettingsAction::Minimize
            | SettingsAction::SelectSection(_)
            | SettingsAction::StartCaptureHotkey(_) => {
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
