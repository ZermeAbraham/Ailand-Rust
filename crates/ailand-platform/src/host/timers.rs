//! Event-driven Win32 timer management (zero polling at idle, adaptive music cadence).

use std::sync::atomic::Ordering;
use std::time::Instant;

use ailand_core::{HubTab, IslandState, ThemeId};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::telemetry::local_time_hhmm;

use super::AppState;

const TIMER_ANIM: usize = 1;
const TIMER_MINUTE: usize = 2;
const TIMER_HOVER_OPEN: usize = 3;
const TIMER_LEAVE_CLOSE: usize = 4;
const TIMER_MEDIA_UI: usize = 5;
const TIMER_CLIP_DEBOUNCE: usize = 6;
const TIMER_DRAG_OPEN: usize = 7;
const TIMER_OLED_SHIFT: usize = 8;
const TIMER_GP_COMBO: usize = 9;
const TIMER_GAMEBAR_INPUT: usize = 10;
const TIMER_FG_DEBOUNCE: usize = 11;
const TIMER_SHOT_DELAY: usize = 12;
const TIMER_DEVCHANGE: usize = 13;
pub(super) const TIMER_QUICK_ASK_ESC: usize = 14;
pub(super) const TIMER_DISCORD_EXIT_CHECK: usize = 15;
pub(super) const TIMER_DISCORD_TOPMOST: usize = 16;
const TIMER_IDLE_TRIM: usize = 17;
const TIMER_PEEK_DWELL: usize = 18;
const TIMER_LIVE_TICK: usize = 19;
const TIMER_SHELL_PROGRESS: usize = 20;
const TIMER_VAULT_AUTOLOCK: usize = 21;
const TIMER_VAULT_CLIP_CLEAR: usize = 22;
const TIMER_VAULT_TOTP_TICK: usize = 23;

const LIVE_TICK_INTERVAL_MS: u32 = 1_000;
const SHELL_PROGRESS_INTERVAL_MS: u32 = 500;

const ANIM_INTERVAL_MS: u32 = 8;
const ANIM_INTERVAL_ECO_MS: u32 = 16;
const IDLE_TRIM_DELAY_MS: u32 = 45_000; // One-shot idle trim after 45 s of inactivity
pub(super) const IDLE_TRIM_PEEK_DELAY_MS: u32 = 5_000; // Fast RAM trim after settling in hidden Peek
const IDLE_TRIM_MINUTE_DELAY_MS: u32 = 10_000; // Re-trim 10 s after minute clock redraw in idle
const PEEK_DWELL_MS: u32 = ailand_core::AILAND_REACTIVE_CONFIG.dwell_time_ms as u32;
const HOVER_OPEN_DELAY_MS: u32 = 260;
const LEAVE_CLOSE_DELAY_MS: u32 = 240;
const MEDIA_UI_FAST_MS: u32 = 33; // ~30 Hz for Aura reactive waves in Compact & Expanded
const MEDIA_UI_PEEK_MS: u32 = 50; // ~20 Hz for Peek micro-equalizer bars
const MEDIA_UI_LYRIC_MS: u32 = 100; // 10 Hz for snappy lyric sync while playing
const MEDIA_UI_IDLE_MS: u32 = 500;
const MEDIA_UI_ECO_MS: u32 = 1_000; // 1 Hz max while playing in Eco Mode
const CLIP_DEBOUNCE_MS: u32 = 65;
const DRAG_OPEN_DELAY_MS: u32 = 120;
const OLED_SHIFT_INTERVAL_MS: u32 = 180_000;
const GP_COMBO_INTERVAL_MS: u32 = 50; // Fast enough for crisp Home/Guide/PS taps (only when connected)
const GAMEBAR_INPUT_MS: u32 = 16; // 60 Hz ONLY while IslandState::GameBar is active
const FG_DEBOUNCE_MS: u32 = 240;
const SHOT_HIDE_DELAY_MS: u32 = 150;
const DEVCHANGE_DEBOUNCE_MS: u32 = 350;

const OLED_SHIFT_PATTERN: [(f32, f32); 5] = [
    (0.0, 0.0),
    (1.2, 0.6),
    (0.6, 1.4),
    (-1.2, 0.8),
    (-0.8, -1.0),
];

impl AppState {
    pub(super) fn schedule_minute_timer(&self) {
        let (_text, ms) = local_time_hhmm();
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None);
        }
    }

    pub(super) fn cancel_hover_timers(&mut self) {
        self.cancel_hover_open_timer();
        self.cancel_leave_close_timer();
    }

    pub(super) fn cancel_hover_open_timer(&mut self) {
        if self.hover_open_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_HOVER_OPEN); }
            self.hover_open_armed = false;
        }
    }

    pub(super) fn cancel_leave_close_timer(&mut self) {
        if self.leave_close_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE); }
            self.leave_close_armed = false;
        }
    }

    pub(super) fn arm_hover_open(&mut self) {
        if self.model.settings.hover_to_open && !self.hover_open_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_HOVER_OPEN, HOVER_OPEN_DELAY_MS, None); }
            self.hover_open_armed = true;
        }
    }

    pub(super) fn arm_leave_close(&mut self) {
        let allow_close = self.model.settings.auto_close_on_leave
            || (self.model.state == IslandState::Compact && self.model.peek_hover_wake);
        if allow_close
            && !self.leave_close_armed
            && !self.outgoing_drag.load(Ordering::Relaxed)
            && !self.model.drag_active
        {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE, LEAVE_CLOSE_DELAY_MS, None); }
            self.leave_close_armed = true;
        }
    }

    pub(super) fn arm_drag_open_timer(&mut self) {
        if !self.drag_open_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_DRAG_OPEN, DRAG_OPEN_DELAY_MS, None); }
            self.drag_open_armed = true;
        }
    }

    pub(super) fn cancel_drag_open_timer(&mut self) {
        if self.drag_open_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_DRAG_OPEN); }
            self.drag_open_armed = false;
        }
    }

    pub(super) fn arm_clipboard_debounce(&mut self) {
        if !self.clip_debounce_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_CLIP_DEBOUNCE, CLIP_DEBOUNCE_MS, None); }
            self.clip_debounce_armed = true;
        }
    }

    pub(super) fn arm_shot_delay(&mut self) {
        unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_SHOT_DELAY, SHOT_HIDE_DELAY_MS, None); }
        self.shot_delay_armed = true;
    }

    pub(super) fn cancel_shot_delay(&mut self) {
        if self.shot_delay_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_SHOT_DELAY); }
            self.shot_delay_armed = false;
        }
    }

    pub(super) fn arm_devchange_debounce(&mut self) {
        unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_DEVCHANGE, DEVCHANGE_DEBOUNCE_MS, None); }
        self.devchange_armed = true;
    }

    pub(super) fn arm_fg_debounce(&mut self) {
        unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_FG_DEBOUNCE, FG_DEBOUNCE_MS, None); }
        self.fg_debounce_armed = true;
    }

    pub(super) fn cancel_fg_debounce(&mut self) {
        if self.fg_debounce_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_FG_DEBOUNCE); }
            self.fg_debounce_armed = false;
        }
    }

    pub(super) fn arm_peek_dwell(&mut self) {
        if !self.peek_dwell_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_PEEK_DWELL, PEEK_DWELL_MS, None); }
            self.peek_dwell_armed = true;
        }
    }

    pub(super) fn cancel_peek_dwell(&mut self) {
        if self.peek_dwell_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_PEEK_DWELL); }
            self.peek_dwell_armed = false;
        }
    }

    pub(super) fn on_peek_dwell_tick(&mut self) {
        self.cancel_peek_dwell();
        if self.model.state == IslandState::Peek && self.peek_in_hitbox {
            self.peek_wake_until = Some(Instant::now() + std::time::Duration::from_millis(600));
            self.model.peek_hover_wake = true;
            self.model.set_hovered(true);
            self.transition_to(IslandState::Compact);
            self.arm_hover_open();
            self.apply_cursor();
            self.refresh_click_through_at_cursor();
        }
    }

    pub(super) fn arm_idle_trim_after(&mut self, delay_ms: u32) {
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_IDLE_TRIM, delay_ms, None);
        }
        self.idle_trim_armed = true;
    }

    pub(super) fn arm_idle_trim(&mut self) {
        self.arm_idle_trim_after(IDLE_TRIM_DELAY_MS);
    }

    pub(super) fn cancel_idle_trim(&mut self) {
        if self.idle_trim_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_IDLE_TRIM); }
            self.idle_trim_armed = false;
        }
    }

    pub(super) fn on_idle_trim_tick(&mut self) {
        self.cancel_idle_trim();
        if !self.model.in_game_hidden && self.can_compact_idle_now() {
            self.trim_idle_resources();
        }
    }

    pub(super) fn sync_shell_progress_timer(&mut self) {
        let want = self.shell_progress_hwnd.is_some();
        if want && !self.shell_progress_timer_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_SHELL_PROGRESS, SHELL_PROGRESS_INTERVAL_MS, None); }
            self.shell_progress_timer_armed = true;
        } else if !want && self.shell_progress_timer_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_SHELL_PROGRESS); }
            self.shell_progress_timer_armed = false;
        }
    }

    pub(super) fn sync_live_tick_timer(&mut self) {
        let want = self.model.live_activity.is_some() || self.model.express_timer.is_some();
        if want && !self.live_tick_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_LIVE_TICK, LIVE_TICK_INTERVAL_MS, None); }
            self.live_tick_armed = true;
        } else if !want && self.live_tick_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_LIVE_TICK); }
            self.live_tick_armed = false;
        }
    }

    pub(super) fn set_vault_autolock_timer(&mut self, active: bool) {
        if active {
            let mins = self.model.settings.vault_autolock_mins.clamp(1, 60) as u32;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_VAULT_AUTOLOCK, mins * 60_000, None);
            }
            self.vault_autolock_armed = true;
        } else if self.vault_autolock_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_VAULT_AUTOLOCK); }
            self.vault_autolock_armed = false;
        }
    }

    pub(super) fn arm_vault_clip_clear_timer(&mut self) {
        unsafe {
            let _ = SetTimer(
                Some(self.hwnd),
                TIMER_VAULT_CLIP_CLEAR,
                super::vault_ctl::VAULT_CLIP_CLEAR_MS,
                None,
            );
        }
        self.vault_clip_clear_armed = true;
    }

    pub(super) fn set_vault_totp_timer(&mut self, active: bool) {
        if active && !self.vault_totp_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_VAULT_TOTP_TICK, 1_000, None); }
            self.vault_totp_armed = true;
        } else if !active && self.vault_totp_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_VAULT_TOTP_TICK); }
            self.vault_totp_armed = false;
        }
    }

    pub(super) fn set_gp_combo_timer(&mut self, active: bool) {
        if active && !self.gp_combo_armed {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_GP_COMBO, GP_COMBO_INTERVAL_MS, None); }
            self.gp_combo_armed = true;
        } else if !active && self.gp_combo_armed {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_GP_COMBO); }
            self.gp_combo_armed = false;
        }
    }

    pub(super) fn set_gamebar_input_timer(&mut self, active: bool) {
        if active && !self.gamebar_timer_active {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_GAMEBAR_INPUT, GAMEBAR_INPUT_MS, None); }
            self.gamebar_timer_active = true;
        } else if !active && self.gamebar_timer_active {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_GAMEBAR_INPUT); }
            self.gamebar_timer_active = false;
        }
    }

    /// Advances analytical springs to `Instant::now()` before mid-flight retargeting so
    /// interrupted transitions inherit exact position and velocity with zero discontinuity.
    pub(super) fn flush_anim_to_now(&mut self) {
        if !self.anim_timer_active {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        if dt > 0.0 {
            self.last_tick = now;
            let _ = self.model.step(dt);
        }
    }

    pub(super) fn sync_anim_timer(&mut self) {
        let want = !self.model.in_game_hidden && self.model.needs_animation_timer();
        if want && !self.anim_timer_active {
            self.last_tick = Instant::now();
            let interval = if self.model.is_eco_mode() {
                ANIM_INTERVAL_ECO_MS
            } else {
                ANIM_INTERVAL_MS
            };
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_ANIM, interval, None); }
            self.anim_timer_active = true;
        } else if !want && self.anim_timer_active {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_ANIM); }
            self.anim_timer_active = false;
        }
    }

    pub(super) fn desired_media_interval_ms(&self) -> u32 {
        if self.model.is_eco_mode() {
            return MEDIA_UI_ECO_MS;
        }
        let waves = self.model.effective_audio_waves();
        let word_sync = self.model.settings.show_lyrics && self.model.media.has_word_synced_lyrics();
        match self.model.state {
            IslandState::Peek => if waves { MEDIA_UI_PEEK_MS } else { MEDIA_UI_IDLE_MS },
            IslandState::Compact => {
                if (waves && self.model.theme.supports_album_aura()) || word_sync {
                    MEDIA_UI_FAST_MS
                } else {
                    MEDIA_UI_LYRIC_MS
                }
            }
            IslandState::Expanded => {
                if self.model.active_tab == HubTab::Home {
                    MEDIA_UI_FAST_MS
                } else {
                    MEDIA_UI_LYRIC_MS
                }
            }
            _ => MEDIA_UI_LYRIC_MS,
        }
    }

    pub(super) fn sync_media_timer(&mut self) {
        let eco_ok = !self.model.is_eco_mode()
            || (self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Home)
            || (self.model.state == IslandState::Compact
                && self.model.settings.show_lyrics
                && !self.model.media.lyrics.is_empty());
        let want = !self.model.is_media_visually_suspended()
            && eco_ok
            && self.model.media.has_media
            && self.model.media.is_playing;
        if want {
            let interval = self.desired_media_interval_ms();
            if !self.media_timer_active || self.media_timer_ms != interval {
                self.last_media_tick = Instant::now();
                unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_MEDIA_UI, interval, None); }
                self.media_timer_active = true;
                self.media_timer_ms = interval;
            }
        } else if self.media_timer_active {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_MEDIA_UI); }
            self.media_timer_active = false;
            self.media_timer_ms = 0;
        }
    }

    pub(super) fn sync_oled_timer(&mut self) {
        let want = self.model.theme == ThemeId::OledPure
            && self.model.settings.oled_care
            && !self.model.in_game_hidden;
        if want && !self.oled_timer_active {
            unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_OLED_SHIFT, OLED_SHIFT_INTERVAL_MS, None); }
            self.oled_timer_active = true;
        } else if !want && self.oled_timer_active {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_OLED_SHIFT); }
            self.oled_timer_active = false;
            self.model.oled_shift_dip = (0.0, 0.0);
        }
    }

    pub(super) fn on_anim_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let prev_state = self.model.state;
        let still_animating = self.model.step(dt);
        if prev_state == IslandState::Toast && self.model.state != IslandState::Toast {
            self.discord_toast_mode = 0;
            self.pending_ram_suggest = None;
            self.active_magic_link = None;
            self.vault_state.quick_fill_item_idx = None;
            self.vault_state.quick_fill_target_hwnd = 0;
            self.stop_discord_topmost();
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
        if !still_animating {
            if !self.model.hovered || matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk) {
                let needed = self.model.required_stage_mode();
                if needed != self.stage_mode {
                    self.ensure_stage_mode(needed);
                }
            }
            self.refresh_telemetry();
        }
        self.render_now(true);
        // Stop TIMER_ANIM on the exact tick all analytical springs settle.
        self.sync_anim_timer();
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        // Trim AFTER rendering so render_now(true) never immediately re-faults evicted pages.
        if !still_animating {
            if self.pending_post_lazy_trim && !self.model.in_game_hidden {
                let empty_ws = self.model.state == IslandState::Peek
                    || !(self.model.media.has_media && self.model.media.is_playing);
                self.trim_idle_resources_with_ws(empty_ws);
            } else if self.model.state == IslandState::Peek {
                self.arm_idle_trim_after(IDLE_TRIM_PEEK_DELAY_MS);
            } else if self.model.state == IslandState::Compact
                && !(self.model.media.has_media && self.model.media.is_playing)
            {
                self.arm_idle_trim();
            }
        }
    }

    pub(super) fn on_minute_tick(&mut self) {
        self.refresh_system_reduced_motion();
        self.check_incognito_expiry();
        if self.gamepad.as_ref().is_some_and(ailand_gaming::GamepadInput::has_any_connected) {
            self.check_gamepad_battery_readings();
        }
        let (text, ms) = local_time_hhmm();
        self.model.clock_text = text.clone();
        self.model.gamebar.clock_text = text;
        let clock_visible = match self.model.state {
            IslandState::Peek => false,
            IslandState::Compact => !self.model.media.has_media,
            _ => true,
        };
        if !self.model.in_game_hidden && clock_visible {
            self.refresh_telemetry();
            self.render_now(false);
        }
        if !self.model.in_game_hidden && self.can_compact_idle_now() {
            self.arm_idle_trim_after(IDLE_TRIM_MINUTE_DELAY_MS);
        }
        unsafe { let _ = SetTimer(Some(self.hwnd), TIMER_MINUTE, ms, None); }
    }

    pub(super) fn on_oled_shift_tick(&mut self) {
        if self.model.theme != ThemeId::OledPure || !self.model.settings.oled_care {
            self.sync_oled_timer();
            return;
        }
        self.oled_shift_idx = (self.oled_shift_idx + 1) % OLED_SHIFT_PATTERN.len();
        self.model.oled_shift_dip = OLED_SHIFT_PATTERN[self.oled_shift_idx];
        if !self.model.in_game_hidden {
            self.render_now(false);
        }
    }

    pub(super) fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_ANIM => self.on_anim_tick(),
            TIMER_MINUTE => self.on_minute_tick(),
            TIMER_MEDIA_UI => self.on_media_ui_tick(),
            TIMER_OLED_SHIFT => self.on_oled_shift_tick(),
            TIMER_GP_COMBO => self.on_gamepad_combo_tick(),
            TIMER_GAMEBAR_INPUT => self.on_gamebar_input_tick(),
            TIMER_QUICK_ASK_ESC => self.on_quick_ask_esc_tick(),
            TIMER_DISCORD_EXIT_CHECK => self.on_discord_exit_check_tick(),
            TIMER_DISCORD_TOPMOST => self.on_discord_topmost_tick(),
            TIMER_IDLE_TRIM => self.on_idle_trim_tick(),
            TIMER_PEEK_DWELL => self.on_peek_dwell_tick(),
            TIMER_LIVE_TICK => self.on_live_tick(),
            TIMER_SHELL_PROGRESS => self.on_shell_progress_tick(),
            TIMER_VAULT_AUTOLOCK => {
                self.vault_autolock_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_VAULT_AUTOLOCK) };
                self.lock_vault(Some("Auto-bloqueado por inactividad"));
            }
            TIMER_VAULT_CLIP_CLEAR => {
                self.vault_clip_clear_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_VAULT_CLIP_CLEAR) };
                self.on_vault_clip_clear_tick();
            }
            TIMER_VAULT_TOTP_TICK => self.on_vault_totp_tick(),
            TIMER_SHOT_DELAY => {
                self.shot_delay_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SHOT_DELAY) };
                self.launch_screenshot_overlays_now(false);
            }
            TIMER_DEVCHANGE => {
                self.devchange_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DEVCHANGE) };
                self.refresh_gamepad_presence();
            }
            TIMER_FG_DEBOUNCE => {
                self.fg_debounce_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FG_DEBOUNCE) };
                self.apply_pending_foreground_kind();
            }
            TIMER_CLIP_DEBOUNCE => {
                self.clip_debounce_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_CLIP_DEBOUNCE) };
                self.on_clipboard_captured();
            }
            TIMER_DRAG_OPEN => {
                self.drag_open_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG_OPEN) };
                if self.model.drag_active && self.model.state != IslandState::Expanded {
                    self.model.active_tab = HubTab::Shelf;
                    self.transition_to(IslandState::Expanded);
                }
            }
            TIMER_HOVER_OPEN => {
                self.hover_open_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_HOVER_OPEN) };
                if self.model.hovered && self.model.state == IslandState::Compact {
                    self.transition_to(IslandState::Expanded);
                }
            }
            TIMER_LEAVE_CLOSE => {
                self.leave_close_armed = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_LEAVE_CLOSE) };
                if self.peek_wake_until.is_some_and(|t| Instant::now() < t) && self.tracking_leave {
                    self.arm_leave_close();
                    return;
                }
                if !self.model.hovered
                    && !self.model.drag_active
                    && !self.outgoing_drag.load(Ordering::Relaxed)
                    && !self.vault_has_text_focus()
                    && !self.vault_state.is_busy()
                    && !self.vault_state.hello_in_flight
                    && matches!(self.model.state, IslandState::Expanded | IslandState::Compact)
                {
                    let back = self.idle_return_state();
                    if back != self.model.state {
                        self.transition_to(back);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn kill_all_timers(&mut self) {
        for tid in [
            TIMER_ANIM, TIMER_MINUTE, TIMER_HOVER_OPEN, TIMER_LEAVE_CLOSE, TIMER_MEDIA_UI,
            TIMER_CLIP_DEBOUNCE, TIMER_DRAG_OPEN, TIMER_OLED_SHIFT, TIMER_GP_COMBO,
            TIMER_GAMEBAR_INPUT, TIMER_FG_DEBOUNCE, TIMER_SHOT_DELAY, TIMER_DEVCHANGE,
            TIMER_QUICK_ASK_ESC, TIMER_DISCORD_EXIT_CHECK, TIMER_DISCORD_TOPMOST,
            TIMER_IDLE_TRIM, TIMER_PEEK_DWELL, TIMER_LIVE_TICK, TIMER_SHELL_PROGRESS,
            TIMER_VAULT_AUTOLOCK, TIMER_VAULT_CLIP_CLEAR, TIMER_VAULT_TOTP_TICK,
        ] {
            let _ = unsafe { KillTimer(Some(self.hwnd), tid) };
        }
    }
}
