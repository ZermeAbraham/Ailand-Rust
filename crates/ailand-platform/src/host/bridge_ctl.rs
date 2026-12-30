//! Smooth-Lite ("Camaleón") bridge controller & `ailand-guard` IPC event dispatcher.
//! Never mutates persisted `AppSettings`: masks only Clipboard, Weather, and general
//! Notifications at runtime while keeping Shelf (Estante), Gaming, Discord, OTP, Media,
//! Quick Ask, and Screenshot/Pin fully active.

use ailand_core::{GuardEventKind, HubTab};

use crate::services::{read_guard_state, SmoothBridgeService};

use super::{AppState, WM_APP_SMOOTH_BRIDGE};

impl AppState {
    pub(super) fn start_smooth_bridge(&mut self) {
        if self.demo_mode {
            return;
        }
        if self.smooth_bridge.is_none() {
            self.smooth_bridge =
                SmoothBridgeService::start(self.hwnd.0 as isize, WM_APP_SMOOTH_BRIDGE);
        }
        // Sync initial guard state if ailand-guard is already running.
        if let Some(payload) = read_guard_state() {
            self.smooth_closed_by_guard = payload.smooth_closed_by_guard;
            if payload.smooth_running {
                self.smooth_running_detected = true;
            }
            self.last_guard_seq = payload.seq;
            self.apply_smooth_lite_state();
        }
    }

    pub(super) fn stop_smooth_bridge(&mut self) {
        self.smooth_bridge = None;
    }

    pub(super) fn apply_smooth_lite_state(&mut self) {
        let want_lite = !self.demo_mode
            && self.model.settings.smooth_auto_lite
            && (self.smooth_running_detected || self.smooth_closed_by_guard);

        let accent_changed = if want_lite {
            self.model.smooth_accent_override != self.smooth_last_accent
        } else {
            self.model.smooth_accent_override.is_some()
        };
        if accent_changed {
            self.model.smooth_accent_override = if want_lite {
                self.smooth_last_accent
            } else {
                None
            };
        }

        let lite_changed = self.model.smooth_lite_active != want_lite;
        if lite_changed {
            self.model.smooth_lite_active = want_lite;
            if want_lite {
                self.model.clipboard_items.clear();
                self.model.clipboard_items.shrink_to_fit();
                self.model.recent_clip = None;
                self.model.weather = None;
                if matches!(self.model.active_tab, HubTab::Clipboard | HubTab::Weather) {
                    self.model.active_tab = HubTab::Home;
                }
            }
            self.sync_productivity_hooks();
            self.sync_notification_service();
            if self.settings_win.is_some() {
                let msg = if want_lite {
                    "Modo ligero Smooth activo (Estante y OTP preservados)".into()
                } else {
                    "Modo completo restaurado".into()
                };
                self.push_settings_update(msg);
            }
        }

        if (lite_changed || accent_changed) && !self.model.in_game_hidden {
            self.render_now(true);
        }
    }

    pub(super) fn on_smooth_bridge_events(&mut self) {
        let events = match self.smooth_bridge.as_ref() {
            Some(svc) => svc.drain(),
            None => return,
        };
        for ev in events {
            self.smooth_running_detected = ev.running;
            self.smooth_last_accent = ev.accent;
            if ev.running {
                // Smooth is back online, so any prior guard-closed flag is cleared.
                self.smooth_closed_by_guard = false;
            }
            self.apply_smooth_lite_state();
        }
    }

    pub(super) fn on_guard_ipc_event(&mut self) {
        let Some(payload) = read_guard_state() else {
            return;
        };
        if payload.seq != 0 && payload.seq == self.last_guard_seq {
            return;
        }
        self.last_guard_seq = payload.seq;
        self.smooth_running_detected = payload.smooth_running;
        self.smooth_closed_by_guard = payload.smooth_closed_by_guard;
        self.apply_smooth_lite_state();

        if let Some(ref svc) = self.smooth_bridge {
            svc.wake();
        }

        match payload.event {
            GuardEventKind::GameLaunch => {
                if !payload.exe.is_empty() {
                    self.guard_attached_game = Some(payload.exe.clone());
                    self.model.gamebar.game_name = payload.exe.clone();
                    self.check_prelaunch_battery_alerts();
                    let triggers = if self.model.settings.discord_trigger_games.trim().is_empty() {
                        ailand_gaming::DEFAULT_DISCORD_TRIGGER_GAMES
                    } else {
                        self.model.settings.discord_trigger_games.as_str()
                    };
                    if self.model.settings.mod_discord
                        && ailand_gaming::matches_discord_trigger_game(&payload.exe, triggers)
                        && self.active_discord_game.as_deref() != Some(payload.exe.as_str())
                    {
                        self.active_discord_game = Some(payload.exe.clone());
                        self.notify_discord_game_started(&payload.exe);
                    }
                }
            }
            GuardEventKind::GameExit => {
                let exe = if !payload.exe.is_empty() {
                    payload.exe
                } else {
                    self.guard_attached_game.clone().unwrap_or_default()
                };
                self.guard_attached_game = None;
                self.cancel_discord_exit_check();
                self.active_discord_game = None;
                self.model.gamebar.game_name.clear();
                if self.model.settings.mod_discord
                    && !exe.is_empty()
                    && (self.discord_joined_for_game
                        || self.model.discord.in_call
                        || self.discord_launched_by_ailand
                        || ailand_gaming::is_discord_ipc_available())
                {
                    self.discord_joined_for_game = false;
                    self.notify_discord_game_ended(&exe);
                }
            }
            GuardEventKind::SmoothState | GuardEventKind::GuardHeartbeat => {}
        }
    }
}
