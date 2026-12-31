//! Pointer hit-testing, cursor shape, mouse wheel, Shelf drag-out, and Smart Edge Peek wake.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ailand_core::{
    hit_test_expanded_hub_with_extras, rounded_rect_contains, DiscordStatus, ExpandedAction,
    GameBarHover, HubTab, IslandState, RectF, ShelfKind, ShelfLayout, SHELF_VISIBLE_TILES,
};
use ailand_productivity::ShelfService;
use ailand_render::{
    hit_test_gamebar_in_pill, hit_test_onboarding_in_pill, hit_test_quick_ask_in_pill, GameBarHit,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, LoadCursorW, SetCursor, IDC_ARROW, IDC_HAND};

use super::drag_out::{is_ctrl_down, resolve_shelf_mouse_down, PendingDrag, ShelfDragCandidate};
use super::AppState;

fn in_top_hover_bridge(pill: RectF, px: f32, py: f32) -> bool {
    px >= pill.x + 6.0 && px <= pill.right() - 6.0 && py >= 0.0 && py <= pill.y + 2.0
}

impl AppState {
    pub(super) fn hit_test_current_hub(&self, px: f32, py: f32) -> Option<ExpandedAction> {
        let pill = self.model.current_pill();
        let mut zip_mask = 0u8;
        if self.model.active_tab == HubTab::Shelf {
            for (i, item) in self.model.shelf_items.iter().skip(self.model.shelf_scroll).take(SHELF_VISIBLE_TILES.min(8)).enumerate() {
                if item.kind == ShelfKind::File && item.name.to_ascii_lowercase().ends_with(".zip") {
                    zip_mask |= 1u8 << i;
                }
            }
        }
        let modules = self.model.effective_modules();
        if ailand_core::hit_test_expanded_privacy(pill.rect, modules, &self.model.privacy, px, py) {
            return Some(ExpandedAction::ToggleMicMute);
        }
        if self.model.active_tab == HubTab::Vault {
            let hdr = ailand_core::ExpandedHeaderLayout::for_pill_with_modules_and_timer(
                pill.rect, modules, self.model.express_timer.is_some(),
            );
            for &(id, r) in hdr.active_tabs() {
                if r.contains(px, py) { return Some(ExpandedAction::SelectTab(id)); }
            }
            if modules.gaming && rounded_rect_contains(hdr.gamebar_btn, 13.0, px, py) {
                return Some(ExpandedAction::OpenGameBar);
            }
            if rounded_rect_contains(hdr.settings_btn, 13.0, px, py) {
                return Some(ExpandedAction::OpenSettings);
            }
            if let Some(ref vm) = self.model.vault {
                return ailand_core::hit_test_vault_tab(pill.rect, vm, px, py);
            }
            return None;
        }
        let d = &self.model.discord;
        let discord_show_participants = d.in_call && !d.participants.is_empty();
        let discord_has_channels = matches!(d.status, DiscordStatus::Connected) && !d.channels.is_empty();
        let discord_multi_channels = d.channels.len() > 1;
        hit_test_expanded_hub_with_extras(
            pill.rect, self.model.active_tab, self.model.media.has_media,
            self.model.recent_clip.is_some(), self.model.visible_clipboard_count(),
            self.model.visible_shelf_count(), self.model.lyrics_expanded, zip_mask,
            discord_show_participants, discord_has_channels, discord_multi_channels,
            self.model.express_timer.is_some(),
            self.model.sys_audio.brightness_pct.is_some(),
            modules, px, py,
        )
    }

    pub(super) fn peek_hitbox_rect(&self) -> RectF {
        let (hw, hh) = ailand_core::AILAND_REACTIVE_CONFIG.hitbox_size;
        let x = ((self.model.stage_w_dip - hw) * 0.5).max(0.0);
        RectF::new(x, 0.0, hw, hh)
    }

    pub(super) fn hit_test_window_client(&self, px: f32, py: f32) -> bool {
        if self.model.in_game_hidden {
            return false;
        }
        if self.model.drag_active {
            return true;
        }
        if self.model.state == IslandState::Peek {
            return self.peek_hitbox_rect().contains(px, py);
        }
        let pill = self.model.current_pill();
        if rounded_rect_contains(pill.rect, pill.radius, px, py) {
            return true;
        }
        if matches!(self.model.state, IslandState::Compact | IslandState::Expanded) {
            let bridge_active = self.model.hovered
                || self.model.peek_hover_wake
                || self.peek_wake_until.is_some_and(|t| Instant::now() < t)
                || !self.model.pill_spring.is_settled();
            return bridge_active && in_top_hover_bridge(pill.rect, px, py);
        }
        false
    }

    pub(super) fn desired_cursor_is_hand(&self) -> bool {
        match self.model.state {
            IslandState::Onboarding => self.model.cursor_dip.is_some_and(|(cx, cy)| {
                hit_test_onboarding_in_pill(
                    self.model.current_pill().rect, self.model.onboarding_step, cx, cy,
                )
                .is_some()
            }),
            IslandState::QuickAsk => self.model.cursor_dip.is_some_and(|(cx, cy)| {
                hit_test_quick_ask_in_pill(
                    self.model.current_pill().rect, &self.model.quick_ask, cx, cy,
                )
                .is_some()
            }),
            IslandState::GameBar => self.model.cursor_dip.is_some_and(|(cx, cy)| {
                hit_test_gamebar_in_pill(self.model.current_pill().rect, &self.model.gamebar, cx, cy)
                    .is_some()
            }),
            IslandState::Expanded => self.model.hovered && self.model.hovered_action.is_some(),
            IslandState::Compact | IslandState::Peek | IslandState::Toast | IslandState::AppLaunch => {
                self.model.hovered
            }
        }
    }

    pub(super) fn apply_cursor(&self) {
        let cid = if self.desired_cursor_is_hand() { IDC_HAND } else { IDC_ARROW };
        if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
            unsafe { SetCursor(Some(cur)); }
        }
    }

    pub(super) fn release_shelf_capture(&mut self) {
        if self.shelf_drag_captured {
            self.shelf_drag_captured = false;
            unsafe { let _ = ReleaseCapture(); }
        }
    }

    pub(super) fn on_mouse_down(&mut self, px_phys: f32, py_phys: f32, wparam_flags: usize) {
        self.drag_candidate = None;
        self.drag_all_candidate = None;
        self.drag_started = false;
        let alt_down = unsafe { (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0 };
        if alt_down && matches!(self.model.state, IslandState::Compact | IslandState::Expanded | IslandState::Peek) {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                self.alt_drag_start = Some((pt.x, self.x_offset_dip));
                self.cancel_hover_timers();
                unsafe { SetCapture(self.hwnd); }
                return;
            }
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Shelf {
            let (px, py) = (px_phys / self.scale, py_phys / self.scale);
            let layout = ShelfLayout::for_pill(self.model.current_pill().rect);
            let in_grid = layout.grid_rect.contains(px, py);
            let ctrl_down = is_ctrl_down(wparam_flags);
            let hit = self.hit_test_current_hub(px, py);
            match resolve_shelf_mouse_down(
                hit,
                in_grid,
                ctrl_down,
                self.shelf.items.len(),
                self.model.shelf_scroll,
            ) {
                ShelfDragCandidate::All => {
                    self.drag_all_candidate = Some((px, py));
                    self.shelf_drag_captured = true;
                    unsafe { SetCapture(self.hwnd); }
                }
                ShelfDragCandidate::Single(abs_idx) => {
                    self.drag_candidate = Some((abs_idx, px, py));
                    self.shelf_drag_captured = true;
                    unsafe { SetCapture(self.hwnd); }
                }
                ShelfDragCandidate::None => {}
            }
        }
    }

    pub(super) fn finish_alt_drag(&mut self) {
        if self.alt_drag_start.take().is_some() {
            unsafe { let _ = ReleaseCapture(); }
            self.model.settings.x_offset_dip = self.x_offset_dip.round() as i32;
            self.persist_settings();
            self.drag_started = true;
        }
    }

    pub(super) fn on_mouse_dblclk(&mut self, px_phys: f32, py_phys: f32) {
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Shelf {
            let px = px_phys / self.scale;
            let py = py_phys / self.scale;
            let layout = ShelfLayout::for_pill(self.model.current_pill().rect);
            let count = self.model.visible_shelf_count();
            for (i, tr) in layout.tiles.iter().enumerate().take(count) {
                if rounded_rect_contains(tr.tile_rect, 11.0, px, py) {
                    let abs_idx = self.model.shelf_scroll + i;
                    if let Some(item) = self.model.shelf_items.get(abs_idx) {
                        ShelfService::open_item(&item.path);
                    }
                    break;
                }
            }
        }
    }

    pub(super) fn on_mouse_move(&mut self, px_phys: f32, py_phys: f32, wparam_flags: usize) -> Option<PendingDrag> {
        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe { let _ = TrackMouseEvent(&mut tme); }
            self.tracking_leave = true;
        }
        let px = px_phys / self.scale;
        let py = py_phys / self.scale;

        if let Some((start_sx, start_off)) = self.alt_drag_start {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let (m_idx, met) = crate::monitor::monitor_at_point(pt.x, pt.y);
                if met.screen != self.screen {
                    self.screen = met.screen;
                    self.dpi = met.dpi;
                    self.scale = met.scale;
                    if let Some(ref handle) = self.dnd_handle {
                        handle.set_dpi(self.scale);
                    }
                    self.model.settings.monitor_index = m_idx as i32;
                    let mon_center_x = met.screen.left + met.screen.width / 2;
                    self.x_offset_dip = (pt.x - mon_center_x) as f32 / self.scale;
                    self.alt_drag_start = Some((pt.x, self.x_offset_dip));
                } else {
                    let dx_dip = (pt.x - start_sx) as f32 / self.scale;
                    let max_off = ((self.screen.width as f32 / self.scale) * 0.42).max(120.0);
                    self.x_offset_dip = (start_off + dx_dip).clamp(-max_off, max_off);
                }
                self.force_stage_geometry(self.stage_mode);
                self.render_now(true);
            }
            return None;
        }

        if let Some((abs_idx, sx, sy)) = self.drag_candidate {
            if (px - sx).abs() + (py - sy).abs() > 6.0 {
                self.drag_candidate = None;
                self.drag_started = true;
                self.release_shelf_capture();
                if is_ctrl_down(wparam_flags) && !self.shelf.items.is_empty() {
                    let paths = self.shelf.existing_paths();
                    if !paths.is_empty() {
                        self.cancel_hover_timers();
                        self.tracking_leave = false;
                        return Some(PendingDrag::All { paths, flag: Arc::clone(&self.outgoing_drag) });
                    }
                    return None;
                }
                if let Some(item) = self.model.shelf_items.get(abs_idx).cloned() {
                    self.cancel_hover_timers();
                    self.tracking_leave = false;
                    let is_text = item.kind == ShelfKind::Text;
                    let snippet = is_text.then_some(item.preview_text);
                    return Some(PendingDrag::Single {
                        path: PathBuf::from(item.path), snippet, is_text,
                        flag: Arc::clone(&self.outgoing_drag),
                    });
                }
                return None;
            }
        }

        if let Some((sx, sy)) = self.drag_all_candidate {
            if (px - sx).abs() + (py - sy).abs() > 6.0 {
                self.drag_all_candidate = None;
                self.drag_started = true;
                self.release_shelf_capture();
                let paths = self.shelf.existing_paths();
                if !paths.is_empty() {
                    self.cancel_hover_timers();
                    self.tracking_leave = false;
                    return Some(PendingDrag::All { paths, flag: Arc::clone(&self.outgoing_drag) });
                }
                return None;
            }
        }

        let pill = self.model.current_pill();
        if self.model.state == IslandState::Peek {
            if self.peek_hitbox_rect().contains(px, py) {
                if !self.peek_dwell_armed {
                    self.model.ferro.begin_tension();
                    self.arm_peek_dwell();
                    self.sync_anim_timer();
                    self.render_now(false);
                    self.apply_cursor();
                }
            } else if self.peek_dwell_armed
                || self.model.ferro.phase == ailand_core::FerroPhase::Tension
            {
                self.cancel_peek_dwell();
                self.model.ferro.cancel_tension();
                self.sync_anim_timer();
                self.render_now(false);
                self.apply_cursor();
            }
            return None;
        }

        if self.model.state == IslandState::QuickAsk {
            self.model.cursor_dip = Some((px, py));
            self.apply_cursor();
            return None;
        }

        if self.model.state == IslandState::GameBar {
            self.model.cursor_dip = Some((px, py));
            let hit = hit_test_gamebar_in_pill(pill.rect, &self.model.gamebar, px, py);
            let new_close = hit == Some(GameBarHit::Close);
            let new_tab = match hit { Some(GameBarHit::Tab(t)) => Some(t), _ => None };
            let new_item = match hit {
                Some(GameBarHit::ToggleTvMode) => GameBarHover::Utility(0),
                Some(GameBarHit::LaunchPlaynite) => GameBarHover::Utility(1),
                Some(GameBarHit::GameCard(i)) => GameBarHover::Game(i),
                Some(GameBarHit::DiscordJoinLeave) => GameBarHover::Discord(0),
                Some(GameBarHit::DiscordMute) => GameBarHover::Discord(1),
                Some(GameBarHit::DiscordDeaf) => GameBarHover::Discord(2),
                Some(GameBarHit::DiscordCloseApp) => GameBarHover::Discord(3),
                _ => GameBarHover::None,
            };
            if new_close != self.model.gamebar.hover_close
                || new_tab != self.model.gamebar.hover_tab
                || new_item != self.model.gamebar.hover_item
            {
                self.model.gamebar.hover_close = new_close;
                self.model.gamebar.hover_tab = new_tab;
                self.model.gamebar.hover_item = new_item;
                self.render_now(false);
            }
            self.apply_cursor();
            return None;
        }

        let in_corridor = (self.model.hovered
            || self.model.peek_hover_wake
            || self.peek_wake_until.is_some_and(|t| Instant::now() < t)
            || !self.model.pill_spring.is_settled())
            && in_top_hover_bridge(pill.rect, px, py);
        let inside = rounded_rect_contains(pill.rect, pill.radius, px, py) || in_corridor;
        if inside {
            let prev_hand = self.desired_cursor_is_hand();
            let prev_hovered = self.model.hovered;
            let prev_action = self.model.hovered_action;
            self.model.cursor_dip = Some((px, py));
            self.model.hovered_action = if self.model.state == IslandState::Expanded {
                self.hit_test_current_hub(px, py)
            } else {
                None
            };
            self.cancel_leave_close_timer();
            if !prev_hovered {
                self.model.set_hovered(true);
                self.refresh_telemetry();
                if self.model.state == IslandState::Compact {
                    self.arm_hover_open();
                }
                self.sync_anim_timer();
            }
            if self.desired_cursor_is_hand() != prev_hand {
                self.apply_cursor();
            }
            let state_changed = !prev_hovered || self.model.hovered_action != prev_action;
            let now = Instant::now();
            let due = state_changed
                || self
                    .last_move_paint
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(16));
            if due {
                self.last_move_paint = Some(now);
                self.render_now(false);
            }
        } else if self.model.hovered {
            self.on_cursor_exited_pill();
            self.apply_cursor();
        }
        None
    }

    pub(super) fn on_cursor_exited_pill(&mut self) {
        self.model.set_hovered(false);
        self.cancel_hover_open_timer();
        if self.model.state == IslandState::Expanded
            || (self.model.state == IslandState::Compact && self.model.peek_hover_wake)
        {
            self.arm_leave_close();
        }
        self.sync_anim_timer();
        self.render_now(false);
    }

    pub(super) fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        if self.peek_dwell_armed || self.model.ferro.phase == ailand_core::FerroPhase::Tension {
            self.cancel_peek_dwell();
            self.model.ferro.cancel_tension();
            self.sync_anim_timer();
            self.render_now(false);
        }
        if self.model.state == IslandState::GameBar
            && (self.model.gamebar.hover_close
                || self.model.gamebar.hover_tab.is_some()
                || self.model.gamebar.hover_item != GameBarHover::None)
        {
            self.model.gamebar.hover_close = false;
            self.model.gamebar.hover_tab = None;
            self.model.gamebar.hover_item = GameBarHover::None;
            self.render_now(false);
        }
        if !self.shelf_drag_captured {
            self.drag_candidate = None;
            self.drag_all_candidate = None;
        }
        self.peek_wake_until = None;
        if self.model.hovered && !self.shelf_drag_captured {
            self.on_cursor_exited_pill();
        }
    }
}
