//! Pointer hit-testing, cursor shape, mouse wheel, Shelf drag-out, Smart Edge Peek wake,
//! integrated Game Bar mouse input, and Expanded action router.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ailand_core::{
    hit_test_expanded_hub_with_settings, rounded_rect_contains, visible_hub_tabs, ExpandedAction,
    ExpandedHeaderLayout, GameBarTab, HubTab, IslandState, RectF, ShelfKind, ShelfLayout,
    StageMode, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
use ailand_productivity::ShelfService;
use ailand_render::{
    hit_test_gamebar_in_pill, hit_test_onboarding_in_pill, hit_test_quick_ask_in_pill,
    GameBarHit, OnboardingHit,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{LoadCursorW, SetCursor, IDC_ARROW, IDC_HAND};

use crate::dnd::{start_shelf_drag_out, start_shelf_drag_out_all};

use super::AppState;

const WHEEL_TAB_DEBOUNCE_MS: u128 = 85;

/// Keeps hover alive while the island descends from `Peek (y=2)` down to `Compact/Expanded (y=24)`.
fn in_top_hover_corridor(pill: RectF, px: f32, py: f32) -> bool {
    px >= pill.x - 16.0 && px <= pill.right() + 16.0 && py >= 0.0 && py <= pill.bottom() + 8.0
}

impl AppState {
    pub(super) fn hit_test_current_hub(&self, px: f32, py: f32) -> Option<ExpandedAction> {
        let pill = self.model.current_pill();
        hit_test_expanded_hub_with_settings(
            pill.rect,
            self.model.active_tab,
            self.model.media.has_media,
            self.model.recent_clip.is_some(),
            self.model.visible_clipboard_count(),
            self.model.visible_shelf_count(),
            &self.model.settings,
            px,
            py,
        )
    }

    /// Returns true only when `(px, py)` (in client DIPs) belongs to the visible pill or active
    /// hover corridor. Everything outside returns `HTTRANSPARENT` so clicks reach tabs underneath!
    pub(super) fn hit_test_window_client(&self, px: f32, py: f32) -> bool {
        if self.model.in_game_hidden {
            return false;
        }
        if self.model.drag_active {
            return true;
        }
        let pill = self.model.current_pill();
        if self.model.state == IslandState::Peek {
            return RectF::new(pill.rect.x - 10.0, 0.0, pill.rect.w + 20.0, 12.0).contains(px, py);
        }
        if rounded_rect_contains(pill.rect, pill.radius, px, py) {
            return true;
        }
        let corridor_active = self.model.hovered
            || self.model.peek_hover_wake
            || self.peek_wake_until.is_some_and(|t| Instant::now() < t)
            || !self.model.pill_spring.is_settled();
        corridor_active
            && px >= pill.rect.x - 6.0
            && px <= pill.rect.right() + 6.0
            && py >= 0.0
            && py <= pill.rect.bottom() + 4.0
    }

    pub(super) fn desired_cursor_is_hand(&self) -> bool {
        match self.model.state {
            IslandState::Onboarding => self
                .model
                .cursor_dip
                .is_some_and(|(cx, cy)| {
                    hit_test_onboarding_in_pill(
                        self.model.current_pill().rect,
                        self.model.onboarding_step,
                        cx,
                        cy,
                    )
                    .is_some()
                }),
            IslandState::QuickAsk => self
                .model
                .cursor_dip
                .is_some_and(|(cx, cy)| {
                    hit_test_quick_ask_in_pill(
                        self.model.current_pill().rect,
                        &self.model.quick_ask,
                        cx,
                        cy,
                    )
                    .is_some()
                }),
            IslandState::GameBar => self
                .model
                .cursor_dip
                .is_some_and(|(cx, cy)| {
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
        let cid = if self.desired_cursor_is_hand() {
            IDC_HAND
        } else {
            IDC_ARROW
        };
        if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
            unsafe {
                SetCursor(Some(cur));
            }
        }
    }

    pub(super) fn on_mouse_down(&mut self, px_phys: f32, py_phys: f32) {
        self.drag_candidate = None;
        self.drag_all_candidate = None;
        self.drag_started = false;
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Shelf {
            let px = px_phys / self.scale;
            let py = py_phys / self.scale;
            match self.hit_test_current_hub(px, py) {
                Some(ExpandedAction::ShelfTile(vis_idx)) => {
                    let abs_idx = self.model.shelf_scroll + vis_idx;
                    if abs_idx < self.model.shelf_items.len() {
                        self.drag_candidate = Some((abs_idx, px, py));
                    }
                }
                Some(ExpandedAction::ShelfDragAll) if !self.shelf.items.is_empty() => {
                    self.drag_all_candidate = Some((px, py));
                }
                _ => {}
            }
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

    pub(super) fn on_mouse_wheel(&mut self, delta: i16) {
        let step_up = delta > 0;
        if self.model.state == IslandState::GameBar {
            if self.last_wheel.elapsed().as_millis() >= 65 {
                self.last_wheel = Instant::now();
                if self.model.gamebar.active_tab == GameBarTab::Games {
                    self.model.gamebar.move_focus(if step_up { -1 } else { 1 });
                } else {
                    self.model.gamebar.step_tab(if step_up { -1 } else { 1 });
                }
                self.sync_anim_timer();
                let _ = self.render.render(&self.model, false);
            }
            return;
        }
        if self.model.state != IslandState::Expanded {
            return;
        }
        let in_header = self.model.cursor_dip.is_some_and(|(cx, cy)| {
            ExpandedHeaderLayout::for_pill(self.model.current_pill().rect)
                .header_band
                .contains(cx, cy)
        });
        if in_header || matches!(self.model.active_tab, HubTab::Home | HubTab::Weather) {
            if self.last_wheel.elapsed().as_millis() >= WHEEL_TAB_DEBOUNCE_MS {
                self.last_wheel = Instant::now();
                let tabs = visible_hub_tabs(&self.model.settings);
                if tabs.len() > 1 {
                    let cur_i = tabs
                        .iter()
                        .position(|&t| t == self.model.active_tab)
                        .unwrap_or(0) as i32;
                    let delta = if step_up { -1 } else { 1 };
                    let next_i = (cur_i + delta).rem_euclid(tabs.len() as i32) as usize;
                    self.activate_tab(tabs[next_i]);
                    let _ = self.render.render(&self.model, false);
                }
            }
            return;
        }
        match self.model.active_tab {
            HubTab::Clipboard => {
                let max_scroll = self.model.clipboard_items.len().saturating_sub(CLIPBOARD_VISIBLE_ROWS);
                if step_up {
                    self.model.clipboard_scroll = self.model.clipboard_scroll.saturating_sub(1);
                } else {
                    self.model.clipboard_scroll = (self.model.clipboard_scroll + 1).min(max_scroll);
                }
                let _ = self.render.render(&self.model, false);
            }
            HubTab::Shelf => {
                let max_scroll = self.model.shelf_items.len().saturating_sub(SHELF_VISIBLE_TILES);
                if step_up {
                    self.model.shelf_scroll = self.model.shelf_scroll.saturating_sub(1);
                } else {
                    self.model.shelf_scroll = (self.model.shelf_scroll + 1).min(max_scroll);
                }
                let _ = self.render.render(&self.model, false);
            }
            HubTab::Home | HubTab::Weather => {}
        }
    }

    pub(super) fn on_mouse_move(&mut self, px_phys: f32, py_phys: f32) {
        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_leave = true;
        }
        let px = px_phys / self.scale;
        let py = py_phys / self.scale;

        if let Some((abs_idx, sx, sy)) = self.drag_candidate {
            if (px - sx).abs() + (py - sy).abs() > 7.0 {
                self.drag_candidate = None;
                self.drag_started = true;
                if let Some(item) = self.model.shelf_items.get(abs_idx).cloned() {
                    self.cancel_hover_timers();
                    self.outgoing_drag.store(true, Ordering::Relaxed);
                    let snippet =
                        (item.kind == ShelfKind::Text).then_some(item.preview_text.as_str());
                    let _ = start_shelf_drag_out(Path::new(&item.path), snippet);
                    self.outgoing_drag.store(false, Ordering::Relaxed);
                    self.tracking_leave = false;
                }
                return;
            }
        }

        if let Some((sx, sy)) = self.drag_all_candidate {
            if (px - sx).abs() + (py - sy).abs() > 6.0 {
                self.drag_all_candidate = None;
                self.drag_started = true;
                let paths = self.shelf.existing_paths();
                if !paths.is_empty() {
                    self.cancel_hover_timers();
                    self.outgoing_drag.store(true, Ordering::Relaxed);
                    let _ = start_shelf_drag_out_all(&paths);
                    self.outgoing_drag.store(false, Ordering::Relaxed);
                    self.tracking_leave = false;
                }
                return;
            }
        }

        let pill = self.model.current_pill();
        if self.model.state == IslandState::Peek {
            // Generous invisible edge hit-strip + wake grace prevents Peek <-> Compact bounce loops.
            let wake_zone = RectF::new(pill.rect.x - 14.0, 0.0, pill.rect.w + 28.0, 16.0);
            if wake_zone.contains(px, py) {
                self.peek_wake_until = Some(Instant::now() + Duration::from_millis(600));
                self.model.peek_hover_wake = true;
                self.model.set_hovered(true);
                self.transition_to(IslandState::Compact);
                self.arm_hover_open();
                self.apply_cursor();
            }
            return;
        }

        if self.model.state == IslandState::QuickAsk {
            self.model.cursor_dip = Some((px, py));
            self.apply_cursor();
            return;
        }

        if self.model.state == IslandState::GameBar {
            self.model.cursor_dip = Some((px, py));
            let hit = hit_test_gamebar_in_pill(pill.rect, &self.model.gamebar, px, py);
            let new_close = hit == Some(GameBarHit::Close);
            let new_tab = match hit {
                Some(GameBarHit::Tab(t)) => Some(t),
                _ => None,
            };
            if new_close != self.model.gamebar.hover_close || new_tab != self.model.gamebar.hover_tab {
                self.model.gamebar.hover_close = new_close;
                self.model.gamebar.hover_tab = new_tab;
                let _ = self.render.render(&self.model, false);
            }
            self.apply_cursor();
            return;
        }

        let in_corridor = (self.model.hovered
            || self.model.peek_hover_wake
            || self.peek_wake_until.is_some_and(|t| Instant::now() < t)
            || !self.model.pill_spring.is_settled())
            && in_top_hover_corridor(pill.rect, px, py);
        let inside = rounded_rect_contains(pill.rect, pill.radius, px, py) || in_corridor;
        if inside {
            let prev_hand = self.desired_cursor_is_hand();
            self.model.cursor_dip = Some((px, py));
            self.model.hovered_action = if self.model.state == IslandState::Expanded {
                self.hit_test_current_hub(px, py)
            } else {
                None
            };
            self.cancel_leave_close_timer();
            if !self.model.hovered {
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
            let _ = self.render.render(&self.model, false);
        } else if self.model.hovered {
            self.on_cursor_exited_pill();
            self.apply_cursor();
        }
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
        let _ = self.render.render(&self.model, false);
    }

    pub(super) fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        self.drag_candidate = None;
        self.drag_all_candidate = None;
        self.peek_wake_until = None;
        if self.model.hovered {
            self.on_cursor_exited_pill();
        }
    }

    pub(super) fn on_left_click(&mut self, px_phys: f32, py_phys: f32) {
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
            if let Some(hit) =
                hit_test_quick_ask_in_pill(pill.rect, &self.model.quick_ask, px, py)
            {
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
        if !rounded_rect_contains(pill.rect, pill.radius, px, py) {
            return;
        }
        match self.model.state {
            IslandState::Toast => {
                if self
                    .model
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.kind == ailand_core::ToastKind::Otp)
                {
                    self.paste_active_otp_now();
                } else if let Some(path) = self
                    .model
                    .toast
                    .as_ref()
                    .and_then(|t| t.action_path.clone())
                {
                    ShelfService::open_item(&path);
                    let back = self.idle_return_state();
                    self.transition_to(back);
                } else {
                    self.transition_to(IslandState::Expanded);
                }
            }
            IslandState::Peek | IslandState::Compact | IslandState::AppLaunch => {
                self.transition_to(IslandState::Expanded);
            }
            IslandState::Expanded => {
                if let Some(action) = self.hit_test_current_hub(px, py) {
                    self.dispatch_expanded_action(action);
                    self.refresh_telemetry();
                    let _ = self.render.render(&self.model, true);
                    self.sync_anim_timer();
                } else {
                    let back = self.idle_return_state();
                    self.transition_to(back);
                }
            }
            IslandState::Onboarding => {
                if let Some(hit) = hit_test_onboarding_in_pill(
                    pill.rect,
                    self.model.onboarding_step,
                    px,
                    py,
                ) {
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
                    let _ = self.render.render(&self.model, false);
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
            ExpandedAction::SelectTab(tab) => self.activate_tab(tab),
            ExpandedAction::OpenGameBar => self.toggle_gamebar(GameBarTab::Utilities),
            ExpandedAction::OpenSettings => self.open_settings_window(),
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
