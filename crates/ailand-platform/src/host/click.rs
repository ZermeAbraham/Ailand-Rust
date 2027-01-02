//! Left-click routing and expanded hub action dispatch.

use ailand_core::{rounded_rect_contains, ExpandedAction, GameBarTab, HubTab, IslandState, RectF, StageMode};
use ailand_productivity::ShelfService;
use ailand_render::{
    hit_test_gamebar_in_pill, hit_test_onboarding_in_pill, hit_test_quick_ask_in_pill,
    OnboardingHit,
};

use super::AppState;

impl AppState {
    pub(super) fn on_left_click(&mut self, px_phys: f32, py_phys: f32) {
        self.release_shelf_capture();
        self.drag_candidate = None;
        self.drag_all_candidate = None;
        if self.drag_started {
            self.drag_started = false;
            return;
        }
        let px = px_phys / self.scale;
        let py = py_phys / self.scale;
        let pill = self.model.current_pill();
        if self.model.state == IslandState::QuickAsk {
            if !rounded_rect_contains(pill.rect, pill.radius, px, py) {
                self.close_quick_ask();
                return;
            }
            if let Some(hit) = hit_test_quick_ask_in_pill(pill.rect, &self.model.quick_ask, px, py) {
                self.handle_quick_ask_hit(hit);
            }
            return;
        }
        if self.model.state == IslandState::GameBar {
            if !rounded_rect_contains(pill.rect, pill.radius, px, py) {
                self.close_gamebar();
                return;
            }
            if let Some(hit) = hit_test_gamebar_in_pill(pill.rect, &self.model.gamebar, px, py) {
                self.handle_gamebar_hit(hit);
            }
            return;
        }
        if self.model.state == IslandState::Peek {
            if self.peek_hitbox_rect().contains(px, py) {
                self.transition_to(IslandState::Expanded);
            }
            return;
        }
        if !rounded_rect_contains(pill.rect, pill.radius, px, py) {
            return;
        }
        match self.model.state {
            IslandState::Toast => {
                let kind = self.model.toast.as_ref().map(|t| t.kind);
                if kind == Some(ailand_core::ToastKind::Otp) {
                    self.paste_active_otp_now();
                } else if kind == Some(ailand_core::ToastKind::VaultFill) {
                    if ailand_render::toast_secondary_action_btn_rect(pill.rect).contains(px, py) {
                        self.open_vault_expanded_from_quick_fill();
                    } else {
                        self.paste_active_vault_quick_fill_now();
                    }
                } else if kind == Some(ailand_core::ToastKind::MagicLink) {
                    if ailand_render::toast_action_btn_rect(pill.rect).contains(px, py) {
                        self.open_active_magic_link_now();
                    } else if ailand_render::toast_secondary_action_btn_rect(pill.rect).contains(px, py) {
                        self.copy_active_magic_link_now();
                    }
                } else if kind == Some(ailand_core::ToastKind::Osd) {
                    self.handle_osd_click();
                } else if kind == Some(ailand_core::ToastKind::SmartClip) {
                    self.execute_active_smart_clip();
                } else if let Some((exe, _mb)) = self.pending_ram_suggest.take() {
                    let closed = super::quick_ask_v2::close_app_gracefully_by_exe(&exe);
                    let msg = if closed > 0 {
                        format!("Solicitud de cierre enviada a {exe}")
                    } else {
                        format!("{exe} ya no tenía ventanas activas")
                    };
                    self.trigger_toast("Asistente RAM", &msg, 2.4);
                } else if self.discord_toast_mode == 1 {
                    self.stop_discord_topmost();
                    self.discord_toast_mode = 0;
                    let in_game = self.game_tracker.as_ref()
                        .is_some_and(|gt| matches!(gt.current_state(), ailand_gaming::ForegroundKind::Game(_)));
                    let has_target = self.discord_selected_channel_id().is_some()
                        || ailand_gaming::is_discord_invite_url(&self.model.settings.discord_channel_url);
                    if !has_target {
                        if !ailand_gaming::is_discord_ipc_available() {
                            self.discord_launched_by_ailand = true;
                            self.ensure_discord_service_fast();
                            if let Some(ref svc) = self.discord_service {
                                svc.send(ailand_gaming::DiscordCmd::LaunchAndConnect);
                            }
                        }
                        if in_game {
                            self.open_gamebar(GameBarTab::Discord);
                        } else {
                            self.model.active_tab = HubTab::Discord;
                            self.transition_to(IslandState::Expanded);
                            self.sync_discord_tab_visibility();
                        }
                        self.model.discord.status_hint = "Configura o elige un canal de voz primero".into();
                        if self.model.state == IslandState::GameBar {
                            self.model.gamebar.status_text = "Configura o elige un canal de voz primero".into();
                        }
                    } else {
                        self.discord_joined_for_game = true;
                        let target = self.discord_target_display_name();
                        self.discord_join_or_leave();
                        self.discord_toast_mode = 3;
                        self.model.toast = Some(ailand_core::ToastData::with_kind(
                            format!("Conectando a {target}…"),
                            "Discord se iniciará minimizado sin tapar el juego",
                            12.0,
                            ailand_core::ToastKind::Info,
                            Some(ailand_core::ColorRgba::from_hex(0x5865F2, 1.0)),
                            None,
                        ));
                        self.render_now(true);
                        self.sync_anim_timer();
                    }
                } else if self.discord_toast_mode == 2 {
                    self.stop_discord_topmost();
                    self.discord_toast_mode = 0;
                    self.discord_leave_and_close();
                    self.transition_to(IslandState::Compact);
                } else if self.discord_toast_mode == 3 {
                    self.discord_toast_mode = 0;
                    let in_game = self.game_tracker.as_ref()
                        .is_some_and(|gt| matches!(gt.current_state(), ailand_gaming::ForegroundKind::Game(_)));
                    if in_game && self.model.settings.game_mode_hide_island {
                        self.hide_island_for_game();
                    } else {
                        self.transition_to(IslandState::Compact);
                    }
                } else if let Some(path) = self.model.toast.as_ref().and_then(|t| t.action_path.clone()) {
                    ShelfService::open_item(&path);
                    let back = self.idle_return_state();
                    self.transition_to(back);
                } else {
                    self.transition_to(IslandState::Expanded);
                }
            }
            IslandState::Compact => {
                let has_live = self.model.express_timer.is_some() || self.model.live_activity.is_some();
                let has_media_layout = !has_live && self.model.media.has_media && pill.rect.w >= 180.0;
                if let Some(pr) = ailand_core::compact_privacy_hit_rect(
                    pill.rect,
                    has_media_layout || has_live,
                    &self.model.privacy,
                ) {
                    if rounded_rect_contains(pr, 11.0, px, py)
                        && self.model.privacy.can_toggle_mute_from_compact()
                    {
                        self.toggle_mic_mute_now();
                        return;
                    }
                }
                if self.model.express_timer.is_some() {
                    self.model.active_tab = HubTab::Timer;
                    self.transition_to(IslandState::Expanded);
                    return;
                }
                if has_media_layout {
                    let art_rect = RectF::new(pill.rect.x + 8.0, pill.rect.center_y() - 13.0, 26.0, 26.0);
                    if rounded_rect_contains(art_rect, 13.0, px, py) {
                        self.handle_media_action(ExpandedAction::MediaFocusApp);
                        return;
                    }
                }
                self.transition_to(IslandState::Expanded);
            }
            IslandState::Peek | IslandState::AppLaunch => {
                self.transition_to(IslandState::Expanded);
            }
            IslandState::Expanded => {
                if let Some(action) = self.hit_test_current_hub(px, py) {
                    self.dispatch_expanded_action(action);
                    self.refresh_telemetry();
                    self.render_now(true);
                    self.sync_anim_timer();
                } else if self.model.active_tab == HubTab::Vault {
                } else {
                    let back = self.idle_return_state();
                    self.transition_to(back);
                }
            }
            IslandState::Onboarding => {
                if let Some(hit) = hit_test_onboarding_in_pill(pill.rect, self.model.onboarding_step, px, py) {
                    match hit {
                        OnboardingHit::Theme(t) => {
                            self.model.settings.theme = t;
                            self.model.theme = t;
                            self.sync_oled_timer();
                        }
                        OnboardingHit::ToggleNotif => {
                            self.model.settings.mod_notifications = !self.model.settings.mod_notifications;
                            self.sync_notification_service();
                        }
                        OnboardingHit::ToggleOtp => {
                            self.model.settings.mod_otp = !self.model.settings.mod_otp;
                        }
                        OnboardingHit::ToggleSmartPeek => {
                            self.model.settings.smart_browser_peek = !self.model.settings.smart_browser_peek;
                            self.sync_foreground_tracker();
                        }
                        OnboardingHit::Skip => {
                            self.model.settings.onboarding_completed = true;
                            self.persist_settings();
                            self.transition_to(IslandState::Compact);
                            return;
                        }
                        OnboardingHit::NextOrFinish => {
                            if self.model.onboarding_step >= 2 {
                                self.model.settings.onboarding_completed = true;
                                self.persist_settings();
                                self.transition_to(IslandState::Compact);
                                return;
                            } else {
                                self.model.onboarding_step += 1;
                            }
                        }
                    }
                    self.render_now(false);
                }
            }
            IslandState::QuickAsk | IslandState::GameBar => {}
        }
    }

    fn dispatch_expanded_action(&mut self, action: ExpandedAction) {
        if self.handle_media_action(action) || self.handle_productivity_action(action) {
            return;
        }
        match action {
            ExpandedAction::DiscordToggleMute
            | ExpandedAction::DiscordToggleDeaf
            | ExpandedAction::DiscordJoinOrLeave
            | ExpandedAction::DiscordPrevChannel
            | ExpandedAction::DiscordNextChannel
            | ExpandedAction::DiscordJoinChannel(_)
            | ExpandedAction::DiscordAuthorize
            | ExpandedAction::DiscordLaunchOrFocus
            | ExpandedAction::DiscordCloseApp
            | ExpandedAction::DiscordRefresh => {
                self.handle_discord_hub_action(action);
            }
            ExpandedAction::SelectTab(tab) => {
                self.activate_tab(tab);
                self.sync_discord_tab_visibility();
            }
            ExpandedAction::OpenGameBar => self.toggle_gamebar(GameBarTab::Utilities),
            ExpandedAction::OpenSettings => self.open_settings_window(),
            ExpandedAction::ToggleMicMute => self.toggle_mic_mute_now(),
            ExpandedAction::HomeToggleVolMute => self.toggle_render_mute_from_home(),
            ExpandedAction::HomeCycleAudioOut => self.cycle_audio_output_from_home(false),
            ExpandedAction::TimerTogglePause => self.toggle_express_timer_pause(),
            ExpandedAction::TimerAddMinute => self.add_express_timer_minute(),
            ExpandedAction::TimerStop => self.cancel_express_timer(),
            ExpandedAction::VaultOpenSettings
            | ExpandedAction::VaultFocusField(_)
            | ExpandedAction::VaultSubmit
            | ExpandedAction::VaultHelloUnlock
            | ExpandedAction::VaultToggleSearch
            | ExpandedAction::VaultSync
            | ExpandedAction::VaultLock
            | ExpandedAction::VaultSignOut
            | ExpandedAction::VaultNewItem
            | ExpandedAction::VaultEditItem(_)
            | ExpandedAction::VaultCopyUser(_)
            | ExpandedAction::VaultCopyPass(_)
            | ExpandedAction::VaultCopyTotp(_)
            | ExpandedAction::VaultAutoType(_)
            | ExpandedAction::VaultGenPassword
            | ExpandedAction::VaultCancelEdit
            | ExpandedAction::VaultSaveEdit => self.handle_vault_action(action),
            other => {
                let prev_state = self.model.state;
                self.model.handle_expanded_action(other);
                if self.model.state != prev_state {
                    self.cancel_hover_timers();
                    self.ensure_stage_mode(StageMode::FullStage);
                }
            }
        }
    }
}
