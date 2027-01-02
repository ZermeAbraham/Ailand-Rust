//! Stage sizing, state transitions, toast notifications, async result dispatch, and DPI changes.

use ailand_core::{
    compute_stage_bounds_for_mode, stage_size_for_mode, ColorRgba, HubTab, IslandState, StageMode,
    ToastKind,
};
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, SystemParametersInfoW, HWND_TOPMOST, SPI_GETCLIENTAREAANIMATION,
    SWP_NOACTIVATE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::{AppState, AsyncToast};

fn query_system_reduced_motion() -> bool {
    let mut enabled = BOOL::from(true);
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !enabled.as_bool()
}

impl AppState {
    pub(super) fn refresh_system_reduced_motion(&mut self) {
        self.model.system_reduced_motion = query_system_reduced_motion();
    }

    pub(super) fn force_stage_geometry(&mut self, mode: StageMode) {
        self.refresh_system_reduced_motion();
        self.stage_mode = mode;
        let (x, y, phys_w, phys_h) =
            compute_stage_bounds_for_mode(mode, self.screen, self.scale, self.x_offset_dip);
        self.stage_origin_phys = (x, y);
        let (dip_w, dip_h) = stage_size_for_mode(mode);
        self.model.sync_stage_size(dip_w, dip_h);
        let flags = if matches!(
            mode,
            StageMode::TightPeek | StageMode::QuickAskStage | StageMode::GameBarStage
        ) {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_NOZORDER
        };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, phys_w, phys_h, flags);
        }
        let _ = self.render.resize(phys_w as u32, phys_h as u32, self.dpi);
    }

    pub(super) fn ensure_stage_mode(&mut self, target: StageMode) {
        if self.stage_mode == target {
            return;
        }
        self.force_stage_geometry(target);
    }

    pub(super) fn idle_return_state(&self) -> IslandState {
        if !self.model.manual_peek
            && (self.model.live_activity.is_some() || self.model.express_timer.is_some())
        {
            IslandState::Compact
        } else if self.model.manual_peek || self.model.smart_peek_active {
            IslandState::Peek
        } else {
            IslandState::Compact
        }
    }

    /// Dismisses any active ephemeral toast (OTP, notification, download, OSD, Smart Pill, Discord)
    /// immediately on right-click — matching classic Ailand OG behavior.
    pub(super) fn dismiss_active_toast(&mut self) {
        if self.model.state != IslandState::Toast {
            return;
        }
        let was_discord = self.discord_toast_mode != 0;
        let was_otp = self
            .model
            .toast
            .as_ref()
            .is_some_and(|t| t.kind == ToastKind::Otp);
        if was_discord {
            self.stop_discord_topmost();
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
        if was_otp {
            self.active_otp = None;
        }
        self.pending_ram_suggest = None;
        self.active_smart_clip = None;
        self.model.osd = None;
        self.model.toast = None;
        let back = self.idle_return_state();
        self.transition_to(back);
    }

    /// Releases modal hotkeys/styles (`HOTKEY_QUICK_ASK_ESC`, `WS_EX_NOACTIVATE`), timers, and
    /// tab caches whenever leaving `GameBar`, `QuickAsk`, or `Expanded` (even via toast/drop paths).
    pub(super) fn leave_active_modal_state(&mut self, next: IslandState) {
        if self.model.state == IslandState::GameBar && next != IslandState::GameBar {
            self.on_exiting_gamebar();
        }
        if self.model.state == IslandState::QuickAsk && next != IslandState::QuickAsk {
            self.on_exiting_quick_ask();
        }
        if self.model.state == IslandState::Expanded && next != IslandState::Expanded {
            self.render.clear_clip_thumbs();
            if matches!(next, IslandState::Compact | IslandState::Peek) {
                self.pending_post_lazy_trim = true;
            }
            if self.model.active_tab == HubTab::Discord {
                if let Some(ref svc) = self.discord_service {
                    svc.send(ailand_gaming::DiscordCmd::SetTabVisible(false));
                }
            }
            if self.model.clipboard_search_active {
                self.set_clipboard_search_focus(false);
            }
            if self.model.active_tab == HubTab::Vault {
                self.on_leave_vault_tab();
                self.model.active_tab = HubTab::Home;
            }
        }
    }

    pub(super) fn transition_to(&mut self, next: IslandState) {
        if self.model.in_game_hidden && !matches!(next, IslandState::GameBar | IslandState::QuickAsk) {
            return;
        }
        self.flush_anim_to_now();
        self.refresh_system_reduced_motion();
        self.cancel_idle_trim();
        self.leave_active_modal_state(next);
        self.cancel_hover_timers();
        match next {
            IslandState::GameBar => self.ensure_stage_mode(StageMode::GameBarStage),
            IslandState::QuickAsk => self.ensure_stage_mode(StageMode::QuickAskStage),
            IslandState::Expanded
            | IslandState::Onboarding
            | IslandState::Toast
            | IslandState::AppLaunch => {
                self.ensure_stage_mode(StageMode::FullStage);
            }
            IslandState::Compact => {
                if self.stage_mode == StageMode::TightPeek {
                    let target = if self.model.media.has_media {
                        StageMode::TightCompactMedia
                    } else {
                        StageMode::TightCompact
                    };
                    self.ensure_stage_mode(target);
                }
            }
            IslandState::Peek => {}
        }
        self.model.transition_to(next);
        if next == IslandState::Compact && self.model.media.has_media {
            self.sync_compact_media_width();
        }
        if self.model.state == IslandState::Expanded {
            self.model.peek_hover_wake = false;
            self.activate_tab(self.model.active_tab);
        }
        if next == IslandState::Peek {
            self.model.peek_hover_wake = false;
            self.peek_rearm_needed = true;
        } else {
            self.peek_in_hitbox = false;
            self.peek_prox_active = false;
            self.peek_rearm_needed = false;
            self.cancel_peek_dwell();
        }
        self.refresh_telemetry();
        self.render_now(true);
        self.sync_anim_timer();
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        self.sync_gp_combo_timer();
        self.refresh_click_through_at_cursor();
    }

    pub(super) fn sync_clipboard_thumbs(&mut self) {
        if self.model.state != IslandState::Expanded
            || self.model.active_tab != HubTab::Clipboard
            || self.demo_mode
        {
            self.clip_thumb_gen = self.clip_thumb_gen.wrapping_add(1);
            self.render.clear_clip_thumbs();
            return;
        }
        self.clip_thumb_gen = self.clip_thumb_gen.wrapping_add(1);
        let gen = self.clip_thumb_gen;
        let start = self.model.clipboard_scroll;
        let jobs: Vec<(i64, String)> = self
            .model
            .clipboard_items
            .iter()
            .skip(start)
            .take(ailand_core::CLIPBOARD_VISIBLE_ROWS)
            .filter(|it| it.kind == ailand_core::ClipboardItemKind::Image && !it.image_path.is_empty())
            .map(|it| (it.id, it.image_path.clone()))
            .collect();
        if jobs.is_empty() {
            self.render.clear_clip_thumbs();
            return;
        }
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("ailand-clip-thumbs".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut thumbs = Vec::with_capacity(jobs.len());
                for (id, path) in jobs {
                    if let Some((art, _)) = ailand_gaming::decode_game_cover_wic(&path, id as u64) {
                        thumbs.push((id, art));
                    }
                }
                let _ = tx.send(AsyncToast::ClipThumbsReady { gen, thumbs });
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(windows::Win32::Foundation::HWND(hwnd_raw as *mut _)),
                        super::WM_APP_ASYNC_TOAST,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            });
    }

    pub(super) fn trigger_toast(&mut self, title: &str, subtitle: &str, dur_sec: f32) {
        self.trigger_toast_kind(title, subtitle, dur_sec, ToastKind::Info, None, None);
    }

    pub(super) fn trigger_toast_kind(
        &mut self,
        title: &str,
        subtitle: &str,
        dur_sec: f32,
        kind: ToastKind,
        accent: Option<ColorRgba>,
        action_path: Option<String>,
    ) {
        if self.model.in_game_hidden {
            return;
        }
        self.flush_anim_to_now();
        self.refresh_system_reduced_motion();
        self.cancel_hover_timers();
        self.ensure_stage_mode(StageMode::FullStage);
        self.model
            .trigger_toast_kind(title, subtitle, dur_sec, kind, accent, action_path);
        self.render_now(true);
        self.sync_anim_timer();
    }

    pub(super) fn on_async_toast(&mut self) {
        let items: Vec<AsyncToast> = self.async_rx.try_iter().collect();
        for item in items {
            match item {
                AsyncToast::Show { title, body, tv_state } => {
                    if let Some(tv_on) = tv_state {
                        self.tv_mode_active = tv_on;
                        self.model.gamebar.tv_mode_active = tv_on;
                        self.model.gamebar.status_text = body.clone();
                    }
                    if self.settings_win.is_some() {
                        self.push_settings_update(body.clone());
                    }
                    if self.model.state == IslandState::GameBar {
                        self.render_now(false);
                    } else {
                        self.trigger_toast(&title, &body, 2.8);
                    }
                }
                AsyncToast::LiveProgress { title, progress, ttl_secs } => {
                    self.set_internal_live_activity(title, progress, ttl_secs);
                }
                AsyncToast::LiveClear => {
                    self.clear_internal_live_activity();
                }
                AsyncToast::ShelfZipReady { path, ok, msg } => {
                    self.clear_internal_live_activity();
                    if ok {
                        self.shelf.add_files(&[path], true);
                        self.sync_shelf_items();
                        self.model.active_tab = HubTab::Shelf;
                        self.trigger_toast("ZIP creado", &msg, 3.0);
                    } else {
                        self.trigger_toast("Error ZIP", &msg, 3.0);
                    }
                }
                AsyncToast::GameCoversReady(covers) => {
                    if self.model.state == IslandState::GameBar {
                        let mut changed = false;
                        for (appid, art, acc) in covers {
                            if let Some(g) = self.model.gamebar.games.iter_mut().find(|x| x.appid == appid) {
                                g.cover = Some(art);
                                g.accent = acc;
                                changed = true;
                            }
                        }
                        if changed {
                            self.render_now(false);
                        }
                    }
                }
                AsyncToast::ClipThumbsReady { gen, thumbs } => {
                    if gen == self.clip_thumb_gen
                        && self.model.state == IslandState::Expanded
                        && self.model.active_tab == HubTab::Clipboard
                    {
                        self.render.sync_clip_thumbs(&thumbs);
                        self.render_now(false);
                    }
                }
                AsyncToast::WeatherCityResolved(city_opt) => {
                    if let Some(city) = city_opt {
                        let label = format!("{}, {}", city.name, city.region)
                            .trim_end_matches([',', ' '])
                            .to_string();
                        self.apply_resolved_weather_city(city, label);
                    } else {
                        self.push_settings_update("Ciudad no encontrada en Open-Meteo".into());
                    }
                }
                AsyncToast::UpdateCheckReady(res) => self.on_update_check_ready(res),
                AsyncToast::UpdateStaged(res) => self.on_update_staged(res),
            }
        }
    }

    pub(super) fn on_dpi_changed(&mut self, new_dpi: f32) {
        self.dpi = new_dpi.max(48.0);
        self.scale = (self.dpi / 96.0).max(0.5);
        if let Some(ref handle) = self.dnd_handle {
            handle.set_dpi(self.scale);
        }
        self.screen = crate::monitor::monitor_for_index(self.model.settings.monitor_index).1.screen;
        self.force_stage_geometry(self.stage_mode);
        self.render_now(true);
    }
}
