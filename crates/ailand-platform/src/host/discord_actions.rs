//! Discord Hub/GameBar action handlers, game start/exit toasts, and bounded exit checks.

use std::time::{Duration, Instant};

use ailand_core::{normalize_game_key, ColorRgba, ExpandedAction, GameBarTab, HubTab, IslandState, StageMode, ToastData, ToastKind};
use ailand_gaming::{
    focus_discord_window, is_discord_ipc_available, is_process_name_running,
    launch_discord_minimized, DiscordCmd, ForegroundKind,
};
use ailand_render::GameBarHit;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_SHOWNOACTIVATE,
};

use super::timers::{TIMER_DISCORD_EXIT_CHECK, TIMER_DISCORD_TOPMOST};
use super::AppState;

/// Bounded one-shot re-check schedule after a trigger game loses focus (t=0.5s, 2.0s, 4.5s).
/// Stops completely after step 2 (confirmed Alt+Tab → ZERO polling at idle).
pub(super) const DISCORD_EXIT_CHECK_DELAYS_MS: [u32; 3] = [500, 1500, 2500];

pub(super) fn next_exit_check_delay(step: u8) -> Option<u32> {
    DISCORD_EXIT_CHECK_DELAYS_MS.get(step as usize).copied()
}

impl AppState {
    pub(super) fn arm_discord_exit_check(&mut self) {
        self.discord_exit_check_step = 0;
        if let Some(ms) = next_exit_check_delay(0) {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_DISCORD_EXIT_CHECK, ms, None);
            }
        }
    }

    pub(super) fn cancel_discord_exit_check(&mut self) {
        self.discord_exit_check_step = 0;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_DISCORD_EXIT_CHECK);
        }
    }

    pub(super) fn arm_discord_topmost(&self) {
        unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_DISCORD_TOPMOST, 350, None); }
    }

    pub(super) fn stop_discord_topmost(&self) {
        unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_DISCORD_TOPMOST); }
    }

    pub(super) fn on_discord_topmost_tick(&self) {
        if self.discord_toast_mode != 1 || self.model.state != IslandState::Toast {
            self.stop_discord_topmost();
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn on_discord_exit_check_tick(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_DISCORD_EXIT_CHECK);
        }
        self.reconcile_guard_liveness();
        if self.guard_attached_game.is_some() {
            self.discord_exit_check_step = 0;
            return;
        }
        let Some(game) = self.active_discord_game.clone() else {
            self.discord_exit_check_step = 0;
            return;
        };
        let is_fg = self
            .game_tracker
            .as_ref()
            .is_some_and(|gt| matches!(gt.current_state(), ForegroundKind::Game(ref n) if normalize_game_key(n) == game));
        if is_fg {
            self.discord_exit_check_step = 0;
            return;
        }
        if !is_process_name_running(&game) {
            self.active_discord_game = None;
            self.discord_exit_check_step = 0;
            if self.model.settings.mod_discord
                && (self.discord_joined_for_game
                    || self.model.discord.in_call
                    || self.discord_launched_by_ailand
                    || is_discord_ipc_available())
            {
                self.discord_joined_for_game = false;
                self.notify_discord_game_ended(&game);
            }
            return;
        }
        let next_step = self.discord_exit_check_step.saturating_add(1);
        if let Some(ms) = next_exit_check_delay(next_step) {
            self.discord_exit_check_step = next_step;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_DISCORD_EXIT_CHECK, ms, None);
            }
        } else {
            // Game is still running after 4.5 s: confirmed Alt+Tab, stop checking completely.
            self.discord_exit_check_step = 0;
        }
    }

    pub(super) fn handle_discord_hub_action(&mut self, act: ExpandedAction) {
        match act {
            ExpandedAction::DiscordRefresh => {
                self.ensure_discord_service();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::ConnectAndRefresh);
                }
            }
            ExpandedAction::DiscordAuthorize => {
                if !is_discord_ipc_available() {
                    self.discord_launched_by_ailand = true;
                    self.model.discord.status_hint = "Abriendo Discord…".into();
                    self.ensure_discord_service_fast();
                    if let Some(ref svc) = self.discord_service {
                        svc.send(DiscordCmd::LaunchAndConnect);
                    }
                    self.render_now(false);
                    return;
                }
                self.ensure_discord_service();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::Authorize);
                }
            }
            ExpandedAction::DiscordLaunchOrFocus => {
                if !focus_discord_window() {
                    let _ = launch_discord_minimized();
                }
            }
            ExpandedAction::DiscordCloseApp => self.discord_leave_and_close(),
            ExpandedAction::DiscordJoinOrLeave => self.discord_join_or_leave(),
            ExpandedAction::DiscordToggleMute => {
                self.ensure_discord_service_fast();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::ToggleMute);
                }
            }
            ExpandedAction::DiscordToggleDeaf => {
                self.ensure_discord_service_fast();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::ToggleDeaf);
                }
            }
            ExpandedAction::DiscordPrevChannel => {
                let len = self.model.discord.channels.len();
                if len > 1 {
                    let cur = self.model.discord.selected_channel_idx % len;
                    self.model.discord.selected_channel_idx = (cur + len - 1) % len;
                }
            }
            ExpandedAction::DiscordNextChannel => {
                let len = self.model.discord.channels.len();
                if len > 1 {
                    self.model.discord.selected_channel_idx =
                        (self.model.discord.selected_channel_idx + 1) % len;
                }
            }
            ExpandedAction::DiscordJoinChannel(idx) => {
                let target_idx = self
                    .model
                    .discord
                    .selected_channel_idx
                    .min(self.model.discord.channels.len().saturating_sub(1));
                let pick = self
                    .model
                    .discord
                    .channels
                    .get(target_idx)
                    .or_else(|| self.model.discord.channels.get(idx))
                    .cloned();
                if let Some(ch) = pick {
                    self.persist_discord_target_channel(&ch.guild_name, &ch.channel_id, &ch.channel_name);
                    self.ensure_discord_service_fast();
                    if let Some(ref svc) = self.discord_service {
                        svc.send(DiscordCmd::JoinChannel(ch.channel_id));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn handle_discord_gamebar_action(&mut self, hit: GameBarHit) {
        // Prevent transient focus steal (e.g. launching/joining Discord) from closing Game Bar.
        self.modal_focus
            .set_ignore_deactivate_until(Instant::now() + Duration::from_secs(6));
        match hit {
            GameBarHit::DiscordJoinLeave => self.discord_join_or_leave(),
            GameBarHit::DiscordMute => {
                self.model.discord.muted = !self.model.discord.muted;
                self.ensure_discord_service_fast();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::ToggleMute);
                }
            }
            GameBarHit::DiscordDeaf => {
                self.model.discord.deaf = !self.model.discord.deaf;
                self.ensure_discord_service_fast();
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::ToggleDeaf);
                }
            }
            GameBarHit::DiscordCloseApp => self.discord_leave_and_close(),
            _ => {}
        }
        self.render_now(false);
    }

    /// `Ctrl+Alt+D` opens/toggles the Discord voice panel (1:1 parity with Python — never silent mute).
    pub(super) fn trigger_discord_voice_action(&mut self) {
        if !self.model.settings.mod_discord {
            self.trigger_toast(
                "Discord",
                "Activa Discord Local RPC en Configuración → Integraciones",
                2.8,
            );
            return;
        }
        if self.model.state == IslandState::GameBar
            && self.model.gamebar.active_tab == GameBarTab::Discord
        {
            self.close_gamebar();
            return;
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Discord {
            let back = self.idle_return_state();
            self.transition_to(back);
            return;
        }
        let in_game = self.model.in_game_hidden
            || self
                .game_tracker
                .as_ref()
                .is_some_and(|gt| matches!(gt.current_state(), ForegroundKind::Game(_)));
        if in_game {
            self.open_gamebar(GameBarTab::Discord);
            return;
        }
        self.model.active_tab = HubTab::Discord;
        self.transition_to(IslandState::Expanded);
        self.sync_discord_tab_visibility();
        if let Some(ref svc) = self.discord_service {
            svc.send(DiscordCmd::ConnectAndRefresh);
        }
        self.render_now(true);
    }

    fn ensure_island_visible_for_discord_toast(&mut self) {
        if self.model.in_game_hidden {
            self.model.in_game_hidden = false;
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
    }

    pub(super) fn notify_discord_game_started(&mut self, game_name: &str) {
        let target = self.discord_target_display_name();
        let discord_open = is_discord_ipc_available();
        let title = if discord_open {
            format!("¿Unirte a {target}?")
        } else {
            format!("¿Abrir Discord · {target}?")
        };
        let action_lbl = if discord_open { "Unirme" } else { "Abrir y unir" };
        self.discord_toast_mode = 1;
        self.leave_active_modal_state(IslandState::Toast);
        self.cancel_hover_timers();
        let was_hidden = self.model.in_game_hidden;
        if was_hidden {
            let back = self.idle_return_state();
            self.model.snap_to_state(back);
        }
        self.ensure_stage_mode(StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.toast = Some(
            ToastData::with_kind(
                title,
                format!("{game_name} · Clic Unirme · Clic der. cerrar · Ctrl+Alt+D"),
                10.0,
                ToastKind::Info,
                Some(ColorRgba::from_hex(0x5865F2, 1.0)),
                None,
            )
            .with_action_label(action_lbl),
        );
        self.model.transition_to(IslandState::Toast);
        if was_hidden {
            self.model.pill_spring.snap(ailand_core::compute_target_pill_with_compact_w(
                IslandState::Toast,
                self.model.media.has_media,
                self.model.compact_media_w_dip,
                self.model.stage_w_dip,
                ailand_core::TOP_PAD_NORMAL,
                0.0,
            ));
        }
        self.arm_discord_topmost();
        self.render_now(true);
        self.ensure_island_visible_for_discord_toast();
        self.sync_anim_timer();
    }

    pub(super) fn notify_discord_game_ended(&mut self, game_name: &str) {
        self.stop_discord_topmost();
        self.discord_toast_mode = 2;
        self.leave_active_modal_state(IslandState::Toast);
        self.cancel_hover_timers();
        let was_hidden = self.model.in_game_hidden;
        if was_hidden {
            let back = self.idle_return_state();
            self.model.snap_to_state(back);
        }
        self.ensure_stage_mode(StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.toast = Some(
            ToastData::with_kind(
                format!("Fin de {game_name}"),
                "Pulsa para salir de llamada y cerrar Discord",
                10.0,
                ToastKind::Info,
                Some(ColorRgba::from_hex(0xEF4444, 1.0)),
                None,
            )
            .with_action_label("Salir y cerrar"),
        );
        self.model.transition_to(IslandState::Toast);
        if was_hidden {
            self.model.pill_spring.snap(ailand_core::compute_target_pill_with_compact_w(
                IslandState::Toast,
                self.model.media.has_media,
                self.model.compact_media_w_dip,
                self.model.stage_w_dip,
                ailand_core::TOP_PAD_NORMAL,
                0.0,
            ));
        }
        self.render_now(true);
        self.ensure_island_visible_for_discord_toast();
        self.sync_anim_timer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_discord_exit_check_stops_after_three_probes() {
        assert_eq!(next_exit_check_delay(0), Some(500));
        assert_eq!(next_exit_check_delay(1), Some(1500));
        assert_eq!(next_exit_check_delay(2), Some(2500));
        assert_eq!(next_exit_check_delay(3), None);
    }
}
