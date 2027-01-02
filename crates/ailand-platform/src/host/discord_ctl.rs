//! Lazy Discord Local RPC host controller (`0 threads / 0 MB` when tab closed & not in call).
//! Action handlers, game toasts, and bounded exit checks live in `discord_actions.rs`.

use ailand_core::{DiscordStatus, HubTab, IslandState};
use ailand_gaming::{
    find_discord_pids, is_discord_invite_url, is_discord_ipc_available, launch_discord_minimized,
    parse_discord_channel_target, DiscordCmd, DiscordConfig, DiscordEvent, DiscordService,
};

use super::{AppState, WM_APP_DISCORD};

pub(super) const SECRET_DISCORD_SECRET: &str = "discord_client_secret";
const SECRET_DISCORD_ACCESS: &str = "discord_access_token";
const SECRET_DISCORD_REFRESH: &str = "discord_refresh_token";

impl AppState {
    pub(super) fn ensure_discord_service(&mut self) {
        self.ensure_discord_service_inner(false);
    }

    /// Starts the Discord worker skipping startup connect so urgent commands execute immediately.
    pub(super) fn ensure_discord_service_fast(&mut self) {
        self.ensure_discord_service_inner(true);
    }

    fn ensure_discord_service_inner(&mut self, skip_startup_connect: bool) {
        if !self.model.settings.mod_discord || self.demo_mode {
            return;
        }
        if let Some(ref svc) = self.discord_service {
            if !svc.is_finished() {
                return;
            }
            self.discord_service = None;
        }
        let client_id = self.model.settings.discord_client_id.trim().to_string();
        let (client_secret, access_token, refresh_token) = match self.ensure_storage() {
            Some(db) => (
                db.get_secret(SECRET_DISCORD_SECRET).unwrap_or_default(),
                db.get_secret(SECRET_DISCORD_ACCESS).unwrap_or_default(),
                db.get_secret(SECRET_DISCORD_REFRESH).unwrap_or_default(),
            ),
            None => (String::new(), String::new(), String::new()),
        };
        let cfg = DiscordConfig {
            client_id,
            client_secret,
            access_token,
            refresh_token,
        };
        if let Some(svc) =
            DiscordService::start_with_mode(cfg, skip_startup_connect, self.hwnd.0 as isize, WM_APP_DISCORD)
        {
            self.discord_service = Some(svc);
        }
    }

    pub(super) fn stop_discord_service(&mut self) {
        self.cancel_discord_exit_check();
        self.stop_discord_topmost();
        self.discord_service = None;
        self.discord_toast_mode = 0;
        self.discord_launched_by_ailand = false;
        self.discord_joined_for_game = false;
        self.active_discord_game = None;
        self.model.release_discord_view_cache();
        self.model.discord.status = DiscordStatus::Disconnected;
        self.model.discord.in_call = false;
        self.model.discord.discord_running = is_discord_ipc_available();
    }

    pub(super) fn sync_discord_tab_visibility(&mut self) {
        let in_hub = self.model.state == IslandState::Expanded
            && self.model.active_tab == HubTab::Discord;
        let in_gamebar = self.model.state == IslandState::GameBar
            && self.model.gamebar.active_tab == ailand_core::GameBarTab::Discord;
        let visible = in_hub || in_gamebar;
        if visible && self.model.settings.mod_discord && !self.demo_mode {
            self.ensure_discord_service();
        }
        if let Some(ref svc) = self.discord_service {
            svc.send(DiscordCmd::SetTabVisible(visible));
            if visible && self.model.discord.channels.is_empty() {
                svc.send(DiscordCmd::LoadChannels);
            }
        }
    }

    pub(super) fn on_discord_events(&mut self) {
        let events: Vec<DiscordEvent> = match self.discord_service.as_ref() {
            Some(svc) => svc.drain(),
            None => return,
        };
        let mut dirty = false;
        for ev in events {
            match ev {
                DiscordEvent::StatusChanged {
                    status,
                    discord_running,
                    hint,
                } => {
                    let is_err_or_auth = matches!(
                        status,
                        DiscordStatus::NeedsAuth | DiscordStatus::Error(_) | DiscordStatus::DiscordClosed
                    );
                    let failed_join = self.discord_toast_mode == 3
                        && !self.model.discord.in_call
                        && (is_err_or_auth
                            || (status == DiscordStatus::Connected
                                && (hint.contains("No se ")
                                    || hint.contains("no respondió")
                                    || hint.contains("iniciando"))));
                    self.model.discord.status = status;
                    self.model.discord.discord_running = discord_running;
                    self.model.discord.status_hint = hint.clone();
                    if self.model.state == IslandState::GameBar {
                        self.model.gamebar.status_text = hint.clone();
                    }
                    if failed_join {
                        self.stop_discord_topmost();
                        self.discord_toast_mode = 0;
                        if self.model.in_game_hidden {
                            self.model.in_game_hidden = false;
                            unsafe {
                                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                                    self.hwnd,
                                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
                                );
                            }
                        }
                        self.trigger_toast_kind(
                            "Discord no se unió",
                            &hint,
                            5.0,
                            ailand_core::ToastKind::Info,
                            Some(ailand_core::ColorRgba::from_hex(0xEF4444, 1.0)),
                            None,
                        );
                    }
                    dirty = true;
                }
                DiscordEvent::TokensUpdated(toks) => {
                    if let Some(db) = self.ensure_storage() {
                        db.set_secret(SECRET_DISCORD_ACCESS, &toks.access_token);
                        if !toks.refresh_token.is_empty() {
                            db.set_secret(SECRET_DISCORD_REFRESH, &toks.refresh_token);
                        }
                    }
                }
                DiscordEvent::VoiceState {
                    in_call,
                    channel_id,
                    channel_name,
                    muted,
                    deaf,
                    participants,
                } => {
                    let d = &mut self.model.discord;
                    d.in_call = in_call;
                    d.channel_id = channel_id;
                    d.channel_name = channel_name;
                    d.muted = muted;
                    d.deaf = deaf;
                    d.participants = participants;
                    if in_call && self.discord_toast_mode == 3 {
                        self.discord_toast_mode = 0;
                        if self.model.settings.game_mode_hide_island {
                            let in_game = self.game_tracker.as_ref().is_some_and(|gt| {
                                matches!(gt.recheck_foreground(), ailand_gaming::ForegroundKind::Game(_))
                            });
                            if in_game {
                                self.hide_island_for_game();
                                return;
                            }
                        }
                    }
                    dirty = true;
                }
                DiscordEvent::ChannelsLoaded(mut chans) => {
                    if let Some(cfg_id) = self.discord_configured_channel_id() {
                        if let Some(pos) = chans.iter().position(|c| c.channel_id == cfg_id) {
                            let preferred = chans.remove(pos);
                            chans.insert(0, preferred);
                        }
                    } else if is_discord_invite_url(&self.model.settings.discord_channel_url) {
                        self.model.discord.status_hint =
                            "Enlace discord.gg es invitación · Elige tu canal aquí".into();
                    }
                    self.model.discord.selected_channel_idx = 0;
                    self.model.discord.channels = chans;
                    dirty = true;
                }
                DiscordEvent::AutoSelectedTarget {
                    guild_name,
                    channel_id,
                    channel_name,
                } => {
                    self.persist_discord_target_channel(&guild_name, &channel_id, &channel_name);
                    dirty = true;
                }
                DiscordEvent::WorkerExited => {
                    self.discord_service = None;
                    dirty = true;
                }
            }
        }
        if dirty
            && ((self.model.state == IslandState::Expanded
                && self.model.active_tab == HubTab::Discord)
                || (self.model.state == IslandState::GameBar
                    && self.model.gamebar.active_tab == ailand_core::GameBarTab::Discord))
        {
            self.render_now(false);
        }
    }

    pub(super) fn discord_configured_channel_id(&self) -> Option<String> {
        if let Some(cid) = parse_discord_channel_target(&self.model.settings.discord_channel_url) {
            return Some(cid);
        }
        let saved = self.model.settings.discord_target_channel_id.trim();
        if !saved.is_empty() && saved.bytes().all(|b| b.is_ascii_digit()) {
            Some(saved.to_string())
        } else {
            None
        }
    }

    pub(super) fn discord_target_display_name(&self) -> String {
        let g = self.model.settings.discord_target_guild_name.trim();
        let c = self.model.settings.discord_target_channel_name.trim();
        if !g.is_empty() && !c.is_empty() {
            return format!("{g} · {c}");
        }
        if !c.is_empty() {
            return c.to_string();
        }
        if let Some(ch) = self
            .model
            .discord
            .channels
            .get(self.model.discord.selected_channel_idx.min(self.model.discord.channels.len().saturating_sub(1)))
        {
            return format!("{} · {}", ch.guild_name, ch.channel_name);
        }
        String::from("Discord")
    }

    pub(super) fn persist_discord_target_channel(&mut self, guild_name: &str, channel_id: &str, channel_name: &str) {
        self.model.settings.discord_target_guild_name = guild_name.trim().to_string();
        self.model.settings.discord_target_channel_id = channel_id.trim().to_string();
        self.model.settings.discord_target_channel_name = channel_name.trim().to_string();
        self.persist_settings();
    }

    pub(super) fn discord_selected_channel_id(&self) -> Option<String> {
        if let Some(cid) = self.discord_configured_channel_id() {
            return Some(cid);
        }
        let d = &self.model.discord;
        if d.channels.is_empty() {
            return None;
        }
        let idx = d.selected_channel_idx.min(d.channels.len() - 1);
        Some(d.channels[idx].channel_id.clone())
    }

    pub(super) fn discord_join_or_leave(&mut self) {
        if !self.model.settings.mod_discord {
            return;
        }
        self.ensure_discord_service_fast();
        if self.model.discord.in_call {
            self.model.discord.status_hint = "Saliendo de llamada…".into();
            if self.model.state == IslandState::GameBar {
                self.model.gamebar.status_text = "Saliendo de llamada…".into();
            }
            if let Some(ref svc) = self.discord_service {
                svc.send(DiscordCmd::LeaveChannel);
            }
            return;
        }
        let Some(target_cid) = self.discord_selected_channel_id() else {
            if is_discord_invite_url(&self.model.settings.discord_channel_url) {
                if !is_discord_ipc_available() && find_discord_pids().is_empty() {
                    self.discord_launched_by_ailand = true;
                }
                let msg = "Resolviendo servidor y conectando…";
                self.model.discord.status_hint = msg.into();
                if self.model.state == IslandState::GameBar {
                    self.model.gamebar.status_text = msg.into();
                }
                if let Some(ref svc) = self.discord_service {
                    svc.send(DiscordCmd::LaunchAndJoinInvite(
                        self.model.settings.discord_channel_url.clone(),
                    ));
                }
                return;
            }
            let msg = "Elige un canal de voz en la pestaña Discord";
            self.model.discord.status_hint = msg.into();
            if self.model.state == IslandState::GameBar {
                self.model.gamebar.status_text = msg.into();
            }
            return;
        };
        if !is_discord_ipc_available() {
            self.discord_launched_by_ailand = true;
        }
        let label = format!("Conectando a {}…", self.discord_target_display_name());
        self.model.discord.status_hint = label.clone();
        if self.model.state == IslandState::GameBar {
            self.model.gamebar.status_text = label;
        }
        if let Some(ref svc) = self.discord_service {
            svc.send(DiscordCmd::LaunchAndJoin(Some(target_cid)));
        }
    }

    pub(super) fn discord_leave_and_close(&mut self) {
        self.discord_launched_by_ailand = false;
        self.discord_toast_mode = 0;
        let has_pids = !find_discord_pids().is_empty();
        let is_up = self.model.discord.discord_running
            || self.model.discord.in_call
            || is_discord_ipc_available()
            || has_pids;
        if !is_up {
            let _ = launch_discord_minimized();
            self.model.discord.status_hint = "Abriendo Discord…".into();
            if self.model.state == IslandState::GameBar {
                self.model.gamebar.status_text = "Abriendo Discord…".into();
            }
            self.ensure_discord_service();
            return;
        }
        self.model.discord.status_hint = "Cerrando Discord…".into();
        if self.model.state == IslandState::GameBar {
            self.model.gamebar.status_text = "Cerrando Discord…".into();
        }
        // Always route through the worker so SELECT_VOICE_CHANNEL(null) runs before closing.
        self.ensure_discord_service_fast();
        if let Some(ref svc) = self.discord_service {
            svc.send(DiscordCmd::LeaveAndClose);
        }
    }
}
