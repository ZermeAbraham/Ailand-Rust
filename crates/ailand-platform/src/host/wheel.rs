//! Mouse wheel tab switching and scrolling for Expanded Hub, Quick Ask, and Game Bar.

use std::time::Instant;

use ailand_core::{
    rounded_rect_contains, visible_hub_tabs_with_timer, ExpandedButtons, ExpandedHeaderLayout,
    GameBarTab, HubTab, IslandState, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};

use super::AppState;

const WHEEL_TAB_DEBOUNCE_MS: u128 = 85;

impl AppState {
    pub(super) fn on_mouse_wheel(&mut self, delta: i16) {
        let step_up = delta > 0;
        if self.model.state == IslandState::Toast
            && self
                .model
                .toast
                .as_ref()
                .is_some_and(|t| t.kind == ailand_core::ToastKind::Osd)
        {
            if self
                .model
                .osd
                .as_ref()
                .is_some_and(|o| o.kind == ailand_core::OsdKind::Volume)
            {
                self.adjust_volume_wheel(step_up);
            } else {
                self.cycle_audio_output_wheel(step_up);
            }
            return;
        }
        if self.model.state == IslandState::QuickAsk {
            if !self.model.quick_ask.ai_text.is_empty() || !self.model.quick_ask.ai_error.is_empty()
            {
                let d = if step_up { -36.0 } else { 36.0 };
                let pill = self.model.current_pill().rect;
                let top_y = if self.model.quick_ask.calc.is_some() { pill.y + 116.0 } else { pill.y + 59.0 };
                let body_h = pill.bottom() - top_y - 44.0;
                let inner_w = (pill.w - 32.0 - 34.0).max(16.0);
                let inner_h = (body_h - 20.0).max(16.0);
                let msg = if !self.model.quick_ask.ai_error.is_empty() {
                    self.model.quick_ask.ai_error.as_str()
                } else {
                    self.model.quick_ask.ai_text.as_str()
                };
                let max_scroll = self.render.measure_quick_ask_max_scroll(msg, inner_w, inner_h);
                self.model.quick_ask.ai_scroll =
                    (self.model.quick_ask.ai_scroll + d).clamp(0.0, max_scroll);
                self.render_now(false);
            }
            return;
        }
        if self.model.state == IslandState::GameBar {
            if self.last_wheel.elapsed().as_millis() >= 65 {
                self.last_wheel = Instant::now();
                if self.model.gamebar.active_tab == GameBarTab::Games {
                    self.model.gamebar.move_focus(if step_up { -1 } else { 1 });
                } else {
                    self.model.gamebar.step_tab(if step_up { -1 } else { 1 });
                    self.sync_discord_tab_visibility();
                }
                self.sync_anim_timer();
                self.render_now(false);
            }
            return;
        }
        if self.model.state != IslandState::Expanded {
            return;
        }
        let pill = self.model.current_pill().rect;
        if self.model.active_tab == HubTab::Home {
            if let Some((cx, cy)) = self.model.cursor_dip {
                let btns = ExpandedButtons::for_pill(pill);
                let (vol_r, _br_r, out_r) =
                    btns.audio_chips(self.model.sys_audio.brightness_pct.is_some());
                if rounded_rect_contains(vol_r, 12.0, cx, cy) {
                    self.adjust_volume_wheel(step_up);
                    return;
                }
                if rounded_rect_contains(out_r, 12.0, cx, cy) {
                    self.cycle_audio_output_from_home(step_up);
                    self.render_now(false);
                    return;
                }
            }
        }
        let in_header = self.model.cursor_dip.is_some_and(|(cx, cy)| {
            ExpandedHeaderLayout::for_pill_with_modules_and_timer(
                pill,
                self.model.effective_modules(),
                self.model.express_timer.is_some(),
            )
            .header_band
            .contains(cx, cy)
        });
        if in_header || matches!(self.model.active_tab, HubTab::Home | HubTab::Weather | HubTab::Timer) {
            if self.last_wheel.elapsed().as_millis() >= WHEEL_TAB_DEBOUNCE_MS {
                self.last_wheel = Instant::now();
                let tabs = visible_hub_tabs_with_timer(
                    self.model.effective_modules(),
                    self.model.express_timer.is_some(),
                );
                if tabs.len() > 1 {
                    let cur_i = tabs
                        .iter()
                        .position(|&t| t == self.model.active_tab)
                        .unwrap_or(0) as i32;
                    let next_i = (cur_i + if step_up { -1 } else { 1 })
                        .rem_euclid(tabs.len() as i32) as usize;
                    self.activate_tab(tabs[next_i]);
                    self.render_now(false);
                }
            }
            return;
        }
        match self.model.active_tab {
            HubTab::Clipboard => {
                let max_scroll = self
                    .model
                    .clipboard_items
                    .len()
                    .saturating_sub(CLIPBOARD_VISIBLE_ROWS);
                self.model.clipboard_scroll = if step_up {
                    self.model.clipboard_scroll.saturating_sub(1)
                } else {
                    (self.model.clipboard_scroll + 1).min(max_scroll)
                };
                self.sync_clipboard_thumbs();
                self.render_now(false);
            }
            HubTab::Shelf => {
                let max_scroll = self
                    .model
                    .shelf_items
                    .len()
                    .saturating_sub(SHELF_VISIBLE_TILES);
                self.model.shelf_scroll = if step_up {
                    self.model.shelf_scroll.saturating_sub(1)
                } else {
                    (self.model.shelf_scroll + 1).min(max_scroll)
                };
                self.render_now(false);
            }
            HubTab::Discord => {
                let len = self.model.discord.channels.len();
                if len > 1 && self.last_wheel.elapsed().as_millis() >= 65 {
                    self.last_wheel = Instant::now();
                    let cur = self.model.discord.selected_channel_idx % len;
                    self.model.discord.selected_channel_idx = if step_up {
                        (cur + len - 1) % len
                    } else {
                        (cur + 1) % len
                    };
                    self.render_now(false);
                }
            }
            HubTab::Vault => {
                if let Some(ref mut vm) = self.model.vault {
                    if vm.screen == ailand_core::VaultUiScreen::Unlocked {
                        let max_scroll = vm.rows.len().saturating_sub(ailand_core::VAULT_VISIBLE_ROWS);
                        vm.scroll = if step_up {
                            vm.scroll.saturating_sub(1)
                        } else {
                            (vm.scroll + 1).min(max_scroll)
                        };
                        self.sync_vault_timers();
                        self.render_now(false);
                    }
                }
            }
            HubTab::Home | HubTab::Weather | HubTab::Timer => {}
        }
    }
}
