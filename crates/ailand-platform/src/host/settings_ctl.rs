//! Lazy Settings window lifecycle (0 MB when closed) and SettingsAction handler.

use std::sync::mpsc;

use ailand_core::GameBarTab;
use ailand_gaming::{capture_current_profile, save_profiles};
use ailand_render::SettingsAction;
use ailand_storage::unix_now_sec;

use crate::settings_win::{SettingsEvent, SettingsWindow};

use super::{AppState, WM_APP_SETTINGS};

impl AppState {
    pub(super) fn open_settings_window(&mut self) {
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
}
