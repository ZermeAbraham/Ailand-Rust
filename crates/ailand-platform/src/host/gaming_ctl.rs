//! Gaming monitors (`GameTracker`, XInput + Sony HID hotplug), foreground state classification,
//! calibrated monotonic haptics, and background Display/HDR workers.

use std::time::{Duration, Instant};

use ailand_core::{normalize_game_key, DisplayAudioProfile, GameBarTab, IslandState, ToastKind};
use ailand_gaming::{
    apply_profile, toggle_monitor_hdr, ControllerEvent, ForegroundKind, GameTracker, GamepadInput,
    HapticPattern,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE,
};

use crate::services::{
    raw_input_is_consumer_home, register_gamepad_raw_input, unregister_gamepad_raw_input,
};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_GAME_STATE};

impl AppState {
    /// Keeps `GameTracker` alive whenever gaming, smart browser peek, or IMAP OTP needs foreground tracking.
    pub(super) fn sync_foreground_tracker(&mut self) {
        let want = self.model.settings.mod_gaming
            || self.model.settings.smart_browser_peek
            || (self.model.settings.mod_otp && self.model.settings.imap_enabled);
        if want && self.game_tracker.is_none() {
            self.game_tracker = GameTracker::start(self.hwnd.0 as isize, WM_APP_GAME_STATE);
        } else if !want && self.game_tracker.is_some() {
            self.game_tracker = None;
            self.cancel_fg_debounce();
            self.pending_fg_kind = None;
            self.model.smart_peek_active = false;
            if self.model.in_game_hidden {
                self.restore_island_from_game();
            }
        }
    }

    pub(super) fn start_gaming_monitors(&mut self) {
        self.sync_foreground_tracker();
        if self.model.settings.mod_gaming && !self.raw_input_registered {
            register_gamepad_raw_input(self.hwnd);
            self.raw_input_registered = true;
        }
        self.refresh_gamepad_presence();
        self.gamepad_initialized = true;
        self.on_game_state_changed();
    }

    pub(super) fn stop_gaming_monitors(&mut self) {
        self.sync_foreground_tracker();
        if self.raw_input_registered {
            unregister_gamepad_raw_input();
            self.raw_input_registered = false;
        }
        self.set_gp_combo_timer(false);
        self.set_gamebar_input_timer(false);
        if let Some(ref gp) = self.gamepad {
            gp.stop_rumble();
        }
        self.gamepad = None;
        self.gamepad_initialized = false;
    }

    /// Unconditional teardown used during `WM_DESTROY` / `WM_ENDSESSION` so `GameTracker`
    /// WinEvent hooks are always unhooked even when `mod_gaming` is enabled.
    pub(super) fn shutdown_gaming_monitors(&mut self) {
        self.game_tracker = None;
        self.cancel_fg_debounce();
        self.pending_fg_kind = None;
        if self.raw_input_registered {
            unregister_gamepad_raw_input();
            self.raw_input_registered = false;
        }
        self.set_gp_combo_timer(false);
        self.set_gamebar_input_timer(false);
        if let Some(ref gp) = self.gamepad {
            gp.stop_rumble();
        }
        self.gamepad = None;
        self.gamepad_initialized = false;
    }

    pub(super) fn on_raw_input(&mut self, lparam: LPARAM) {
        if !self.model.settings.mod_gaming || !raw_input_is_consumer_home(lparam) {
            return;
        }
        let now = Instant::now();
        let cooled = self
            .last_raw_home
            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(350));
        if cooled {
            self.last_raw_home = Some(now);
            self.toggle_gamebar(GameBarTab::Utilities);
        }
    }

    pub(super) fn sync_gp_combo_timer(&mut self) {
        let connected = self
            .gamepad
            .as_ref()
            .is_some_and(GamepadInput::has_any_connected);
        // Active both on desktop and inside games when >=1 controller is connected;
        // 0 timers / 0% CPU when 0 controllers are connected.
        let want = self.model.settings.mod_gaming
            && connected
            && self.model.state != IslandState::GameBar;
        self.set_gp_combo_timer(want);
    }

    pub(super) fn refresh_gamepad_presence(&mut self) {
        if !self.model.settings.mod_gaming {
            self.set_gp_combo_timer(false);
            self.gamepad = None;
            return;
        }
        let events = if let Some(ref mut gp) = self.gamepad {
            gp.rescan_and_diff()
        } else {
            self.gamepad = GamepadInput::try_load();
            Vec::new()
        };
        self.sync_gp_combo_timer();
        self.check_gamepad_battery_readings();

        if self.gamepad_initialized
            && !self.model.in_game_hidden
            && !matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk)
        {
            for ev in events {
                match ev {
                    ControllerEvent::Connected(snap) => {
                        let sub = match snap.battery_percent {
                            Some(p) if snap.battery_charging => format!("{} · Cargando {p}%", snap.transport),
                            Some(p) => format!("{} · Batería {p}%", snap.transport),
                            None => snap.transport.to_string(),
                        };
                        self.trigger_toast_kind(
                            &format!("{} conectado", snap.name), &sub, 3.0, ToastKind::Gamepad, None, None,
                        );
                    }
                    ControllerEvent::Disconnected(name) => {
                        self.trigger_toast_kind(
                            &format!("{name} desconectado"), "Mando desconectado", 2.4, ToastKind::Gamepad, None, None,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn gamepad_summary(&self) -> String {
        self.gamepad
            .as_ref()
            .map(GamepadInput::connected_summary)
            .unwrap_or_else(|| String::from("Módulo desactivado"))
    }

    pub(super) fn haptic(&mut self, pattern: HapticPattern) {
        if self.model.settings.gamepad_haptics {
            if let Some(ref mut gp) = self.gamepad {
                gp.trigger_haptic(pattern);
            }
        }
    }

    pub(super) fn on_game_state_changed(&mut self) {
        if let Some(ref im) = self.imap_watcher {
            if im.is_connected() {
                im.notify_foreground_changed();
            }
        }
        let kind = self
            .game_tracker
            .as_ref()
            .map(GameTracker::current_state)
            .unwrap_or(ForegroundKind::Normal);

        if let ForegroundKind::Game(name) = kind {
            self.cancel_fg_debounce();
            self.reconcile_guard_liveness();
            let norm = normalize_game_key(&name);
            if self.active_discord_game.as_deref() == Some(norm.as_str()) {
                self.cancel_discord_exit_check();
            }
            let triggers = if self.model.settings.discord_trigger_games.trim().is_empty() {
                ailand_gaming::DEFAULT_DISCORD_TRIGGER_GAMES
            } else {
                self.model.settings.discord_trigger_games.as_str()
            };
            let discord_hit = self.model.settings.mod_discord
                && ailand_gaming::matches_discord_trigger_game(&norm, triggers)
                && self.active_discord_game.as_deref() != Some(norm.as_str());
            self.model.gamebar.game_name = name.clone();
            self.model.smart_peek_active = false;
            if self.guard_attached_game.is_none() {
                self.check_prelaunch_battery_alerts();
            }
            if discord_hit && self.guard_attached_game.is_none() {
                self.active_discord_game = Some(norm);
                self.notify_discord_game_started(&name);
            }
            let showing_discord_toast = self.model.state == IslandState::Toast
                && (self.discord_toast_mode == 1 || self.discord_toast_mode == 3);
            if self.model.settings.game_mode_hide_island
                && self.model.state != IslandState::GameBar
                && !showing_discord_toast
            {
                self.hide_island_for_game();
            } else if self.model.in_game_hidden && !self.model.settings.game_mode_hide_island {
                self.restore_island_from_game();
            }
            self.sync_gp_combo_timer();
            return;
        }

        // Debounce TopEdgePeek <-> Normal transitions to prevent Chrome tooltip/popup jitter.
        self.pending_fg_kind = Some(kind);
        self.arm_fg_debounce();
    }

    pub(super) fn hide_island_for_game(&mut self) {
        if !self.model.in_game_hidden {
            self.model.in_game_hidden = true;
            self.cancel_hover_timers();
            self.sync_anim_timer();
            self.sync_media_visualizer_state();
            self.sync_media_timer();
            self.sync_oled_timer();
            self.suspend_otp_services(true);
            unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
            self.trim_idle_resources();
        }
    }

    pub(super) fn apply_pending_foreground_kind(&mut self) {
        let Some(kind) = self.pending_fg_kind.take() else {
            return;
        };
        if matches!(self.model.state, IslandState::Expanded | IslandState::QuickAsk | IslandState::GameBar)
            || (self.model.state == IslandState::Toast && (self.discord_toast_mode == 1 || self.discord_toast_mode == 3))
        {
            return;
        }
        match kind {
            ForegroundKind::Game(_) => {}
            ForegroundKind::TopEdgePeek => {
                self.model.gamebar.game_name.clear();
                if self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
                if self.maybe_prompt_discord_exit() {
                    return;
                }
                let want_peek = self.model.settings.smart_browser_peek;
                if self.model.smart_peek_active != want_peek {
                    self.model.smart_peek_active = want_peek;
                    let has_live =
                        self.model.live_activity.is_some() || self.model.express_timer.is_some();
                    if want_peek
                        && !has_live
                        && self.model.state == IslandState::Compact
                        && !self.model.hovered
                    {
                        self.transition_to(IslandState::Peek);
                    }
                }
            }
            ForegroundKind::Normal => {
                self.model.gamebar.game_name.clear();
                if self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
                if self.maybe_prompt_discord_exit() {
                    self.sync_gp_combo_timer();
                    return;
                }
                if self.model.smart_peek_active {
                    self.model.smart_peek_active = false;
                    if !self.model.manual_peek && self.model.state == IslandState::Peek && !self.model.hovered {
                        self.transition_to(IslandState::Compact);
                    }
                }
            }
        }
        self.sync_gp_combo_timer();
    }

    fn maybe_prompt_discord_exit(&mut self) -> bool {
        self.reconcile_guard_liveness();
        if self.guard_attached_game.is_some() {
            return false;
        }
        let Some(game) = self.active_discord_game.clone() else {
            return false;
        };
        if ailand_gaming::is_process_name_running(&game) {
            // Heavy engines (e.g. Source 2 / cs2.exe) take 1-5 s to exit after losing focus.
            self.arm_discord_exit_check();
            return false;
        }
        self.cancel_discord_exit_check();
        self.active_discord_game = None;
        if self.model.settings.mod_discord
            && (self.discord_joined_for_game
                || self.model.discord.in_call
                || self.discord_launched_by_ailand
                || ailand_gaming::is_discord_ipc_available())
        {
            self.discord_joined_for_game = false;
            self.notify_discord_game_ended(&game);
            return true;
        }
        false
    }

    pub(super) fn restore_island_from_game(&mut self) {
        self.model.app_launch = None;
        if self.discord_toast_mode == 3
            || (self.discord_toast_mode == 0
                && matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch))
        {
            self.discord_toast_mode = 0;
            let back = self.idle_return_state();
            self.model.snap_to_state(back);
        }
        self.ensure_stage_mode(self.model.required_stage_mode());
        self.model.in_game_hidden = false;
        self.sync_oled_timer();
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        self.sync_anim_timer();
        self.suspend_otp_services(false);
        self.render_now(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn on_gamepad_combo_tick(&mut self) {
        if self.model.state == IslandState::GameBar {
            return;
        }
        let Some(ref mut gp) = self.gamepad else {
            self.set_gp_combo_timer(false);
            return;
        };
        let triggered = gp.poll_combo();
        let still_connected = gp.has_any_connected();
        if !still_connected {
            self.sync_gp_combo_timer();
        }
        if triggered {
            let now = Instant::now();
            let cooled = self
                .last_raw_home
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(350));
            if cooled {
                self.last_raw_home = Some(now);
                self.open_gamebar(GameBarTab::Utilities);
            }
        }
    }

    pub(super) fn spawn_apply_profile(&self, profile: DisplayAudioProfile, next_tv: Option<bool>) {
        if self
            .display_switching
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let guard = std::sync::Arc::clone(&self.display_switching);
        let guard_err = std::sync::Arc::clone(&self.display_switching);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-display".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (ok, msg) = apply_profile(&profile);
                guard.store(false, std::sync::atomic::Ordering::Release);
                let _ = tx.send(AsyncToast::Show {
                    title: if ok { "Pantalla".into() } else { "Error pantalla".into() },
                    body: msg,
                    tv_state: ok.then_some(next_tv).flatten(),
                });
                unsafe { let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0)); }
            });
        if spawned.is_err() {
            guard_err.store(false, std::sync::atomic::Ordering::Release);
        }
    }

    pub(super) fn spawn_hdr_toggle(&self) {
        if self
            .display_switching
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let guard = std::sync::Arc::clone(&self.display_switching);
        let guard_err = std::sync::Arc::clone(&self.display_switching);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-hdr".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (ok, msg) = toggle_monitor_hdr(None);
                guard.store(false, std::sync::atomic::Ordering::Release);
                let _ = tx.send(AsyncToast::Show {
                    title: if ok { "HDR".into() } else { "HDR no disponible".into() },
                    body: msg,
                    tv_state: None,
                });
                unsafe { let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0)); }
            });
        if spawned.is_err() {
            guard_err.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}
