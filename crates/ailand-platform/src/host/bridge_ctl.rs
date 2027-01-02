//! Smooth-Lite ("Camaleón") bridge controller & `ailand-guard` IPC event dispatcher.
//! Never mutates persisted `AppSettings`: masks only Clipboard, Weather, and general
//! Notifications at runtime while keeping Shelf (Estante), Gaming, Discord, OTP, Media,
//! Quick Ask, and Screenshot/Pin fully active.

use ailand_core::{normalize_game_key, GuardEventKind, HubTab};

use crate::services::{
    is_guard_payload_fresh, is_guard_pid_alive, read_guard_state, SmoothBridgeService,
};

use super::{AppState, WM_APP_SMOOTH_BRIDGE};

const MAX_INITIAL_GUARD_AGE_MS: u64 = 12 * 60 * 60 * 1000;

impl AppState {
    pub(super) fn reconcile_guard_liveness(&mut self) -> bool {
        if self.guard_pid.is_some_and(|p| !is_guard_pid_alive(p)) {
            self.guard_pid = None;
            self.guard_attached_game = None;
            self.sync_gp_combo_timer();
            self.smooth_closed_by_guard = false;
            self.apply_smooth_lite_state();
            return false;
        }
        true
    }

    pub(super) fn sync_smooth_bridge_service(&mut self) {
        if self.demo_mode || !self.model.settings.smooth_auto_lite {
            self.smooth_bridge = None;
            self.smooth_running_detected = false;
            self.smooth_last_accent = None;
            self.apply_smooth_lite_state();
            return;
        }
        if self.smooth_bridge.is_none() {
            self.smooth_bridge =
                SmoothBridgeService::start(self.hwnd.0 as isize, WM_APP_SMOOTH_BRIDGE);
        }
    }

    pub(super) fn start_smooth_bridge(&mut self) {
        if self.demo_mode || !self.model.settings.smooth_auto_lite {
            self.smooth_bridge = None;
            return;
        }
        self.sync_smooth_bridge_service();
        // Only adopt persisted state.json if it comes from a live, non-stale guard process.
        if let Some(payload) = read_guard_state() {
            if payload.pid != 0 && is_guard_payload_fresh(&payload, MAX_INITIAL_GUARD_AGE_MS) {
                self.guard_pid = Some(payload.pid);
                self.last_guard_boot_id = payload.boot_id;
                self.last_guard_seq = payload.seq;
                self.smooth_closed_by_guard = payload.smooth_closed_by_guard;
                if payload.smooth_running {
                    self.smooth_running_detected = true;
                }
                if payload.in_game && !payload.exe.is_empty() {
                    self.guard_attached_game = Some(normalize_game_key(&payload.exe));
                }
                self.sync_gp_combo_timer();
                self.apply_smooth_lite_state();
            }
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
        self.reconcile_guard_liveness();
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
        if payload.pid != 0 && !is_guard_pid_alive(payload.pid) {
            self.reconcile_guard_liveness();
            return;
        }
        if payload.boot_id != self.last_guard_boot_id {
            self.last_guard_boot_id = payload.boot_id;
            self.last_guard_seq = 0;
        }
        if payload.seq != 0 && payload.seq == self.last_guard_seq {
            return;
        }
        self.last_guard_seq = payload.seq;
        self.guard_pid = (payload.pid != 0).then_some(payload.pid);
        self.smooth_running_detected = payload.smooth_running;
        self.smooth_closed_by_guard = payload.smooth_closed_by_guard;
        self.apply_smooth_lite_state();

        if let Some(ref svc) = self.smooth_bridge {
            svc.wake();
        }

        match payload.event {
            GuardEventKind::GameLaunch => {
                if !payload.exe.is_empty() {
                    let norm = normalize_game_key(&payload.exe);
                    let display_exe = payload.exe.trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
                    self.guard_attached_game = Some(norm.clone());
                    self.sync_gp_combo_timer();
                    self.model.gamebar.game_name = display_exe.clone();
                    self.check_prelaunch_battery_alerts();
                    let triggers = if self.model.settings.discord_trigger_games.trim().is_empty() {
                        ailand_gaming::DEFAULT_DISCORD_TRIGGER_GAMES
                    } else {
                        self.model.settings.discord_trigger_games.as_str()
                    };
                    let hook_allowed = match payload.discord_hook {
                        Some(v) => v,
                        None => ailand_gaming::matches_discord_trigger_game(&norm, triggers),
                    };
                    if self.model.settings.mod_discord
                        && hook_allowed
                        && self.active_discord_game.as_deref() != Some(norm.as_str())
                    {
                        self.active_discord_game = Some(norm);
                        self.notify_discord_game_started(&display_exe);
                    }
                    let fg_is_game = self.game_tracker.as_ref().is_some_and(|gt| {
                        matches!(gt.recheck_foreground(), ailand_gaming::ForegroundKind::Game(_))
                    });
                    let showing_discord_toast = self.model.state == ailand_core::IslandState::Toast
                        && matches!(self.discord_toast_mode, 1 | 3);
                    if fg_is_game
                        && self.model.settings.game_mode_hide_island
                        && self.model.state != ailand_core::IslandState::GameBar
                        && !showing_discord_toast
                    {
                        self.hide_island_for_game();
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
                self.sync_gp_combo_timer();
                self.cancel_discord_exit_check();
                let was_active = self.active_discord_game.take().is_some();
                self.model.gamebar.game_name.clear();
                if self.model.settings.mod_discord
                    && payload.discord_hook != Some(false)
                    && !exe.is_empty()
                    && (was_active
                        || self.discord_joined_for_game
                        || self.discord_launched_by_ailand)
                    && (self.discord_joined_for_game
                        || self.model.discord.in_call
                        || self.discord_launched_by_ailand
                        || ailand_gaming::is_discord_ipc_available())
                {
                    self.discord_joined_for_game = false;
                    self.notify_discord_game_ended(&exe);
                }
            }
            GuardEventKind::RamAlert => {
                if !payload.suggest_exe.is_empty() && !self.model.in_game_hidden {
                    let pct = payload.ram_pct.unwrap_or(85);
                    let mb = payload.suggest_ram_mb;
                    self.pending_ram_suggest = Some((payload.suggest_exe.clone(), mb));
                    self.leave_active_modal_state(ailand_core::IslandState::Toast);
                    self.cancel_hover_timers();
                    self.ensure_stage_mode(ailand_core::StageMode::FullStage);
                    if !matches!(
                        self.model.state,
                        ailand_core::IslandState::Toast | ailand_core::IslandState::AppLaunch
                    ) {
                        self.model.return_state = self.model.state;
                    }
                    self.model.app_launch = None;
                    self.model.osd = None;
                    self.model.toast = Some(
                        ailand_core::ToastData::with_kind(
                            format!("RAM al {pct}% · Sugerencia"),
                            format!("{} usa {mb} MB · Clic para cerrar · Clic der. ignorar", payload.suggest_exe),
                            12.0,
                            ailand_core::ToastKind::Power,
                            Some(ailand_core::ColorRgba::from_hex(0xF59E0B, 1.0)),
                            None,
                        )
                        .with_action_label("Cerrar"),
                    );
                    self.model.transition_to(ailand_core::IslandState::Toast);
                    self.render_now(true);
                    self.sync_anim_timer();
                }
            }
            GuardEventKind::SmoothState | GuardEventKind::GuardHeartbeat => {}
        }
    }
}
