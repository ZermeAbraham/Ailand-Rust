//! Host controller for universal Live Activities (`--activity` / downloads / ZIP)
//! and Quick Ask Express countdown timers (`10m café`). Zero timers armed in idle!

use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::{ColorRgba, ExpressTimer, ExpressTimerSpec, HubTab, LiveActivity, ToastKind};

use crate::services::read_live_activity_file;

use super::AppState;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl AppState {
    pub(super) fn on_live_activity_ipc(&mut self) {
        let Some(payload) = read_live_activity_file() else {
            return;
        };
        if payload.clear || payload.title.trim().is_empty() {
            self.clear_internal_live_activity();
            return;
        }
        let ttl = if payload.progress == Some(100) {
            payload.ttl_secs.clamp(2, 5)
        } else {
            payload.ttl_secs.clamp(3, 3600)
        };
        self.set_internal_live_activity(payload.title, payload.progress, ttl);
    }

    pub(super) fn set_internal_live_activity(
        &mut self,
        title: impl Into<String>,
        progress: Option<u8>,
        ttl_secs: u64,
    ) {
        let expires_at_ms = now_ms().saturating_add(ttl_secs.clamp(1, 3600) * 1000);
        let new_prog = progress.map(|p| p.min(100));
        let changed_prog = self
            .model
            .live_activity
            .as_ref()
            .is_none_or(|a| a.progress != new_prog);
        self.model.live_activity = Some(LiveActivity {
            title: title.into(),
            progress: new_prog,
            expires_at_ms,
        });
        if changed_prog {
            self.model.live_pulse = 1.0;
        }
        if !self.model.manual_peek
            && self.model.state == ailand_core::IslandState::Peek
            && !self.model.in_game_hidden
        {
            self.transition_to(ailand_core::IslandState::Compact);
        }
        self.model.sync_compact_idle_width();
        self.sync_live_tick_timer();
        self.sync_anim_timer();
        if !self.model.in_game_hidden {
            self.render_now(false);
        }
    }

    pub(super) fn clear_internal_live_activity(&mut self) {
        if self.model.live_activity.take().is_some() {
            self.model.sync_compact_idle_width();
            self.sync_live_tick_timer();
            self.sync_anim_timer();
            if self.model.state == ailand_core::IslandState::Compact
                && !self.model.hovered
                && self.model.express_timer.is_none()
                && (self.model.smart_peek_active || self.model.manual_peek)
            {
                self.transition_to(ailand_core::IslandState::Peek);
                return;
            }
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        }
    }

    pub(super) fn start_express_timer(&mut self, spec: ExpressTimerSpec) {
        self.model.express_timer = Some(ExpressTimer {
            label: spec.label,
            total_secs: spec.total_secs,
            remaining_secs: spec.total_secs,
            paused: false,
        });
        self.model.live_display_level = 1.0;
        self.model.live_pulse = 1.0;
        if !self.model.manual_peek
            && self.model.state == ailand_core::IslandState::Peek
            && !self.model.in_game_hidden
        {
            self.transition_to(ailand_core::IslandState::Compact);
        }
        self.model.sync_compact_idle_width();
        self.sync_live_tick_timer();
        self.sync_anim_timer();
        if !self.model.in_game_hidden {
            self.render_now(false);
        }
    }

    pub(super) fn toggle_express_timer_pause(&mut self) {
        if let Some(ref mut t) = self.model.express_timer {
            t.paused = !t.paused;
            if !t.paused {
                self.model.live_pulse = 0.8;
            }
            self.sync_live_tick_timer();
            self.sync_anim_timer();
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        }
    }

    pub(super) fn add_express_timer_minute(&mut self) {
        if let Some(ref mut t) = self.model.express_timer {
            t.total_secs = t.total_secs.saturating_add(60);
            t.remaining_secs = t.remaining_secs.saturating_add(60);
            self.model.live_pulse = 1.0;
            self.sync_anim_timer();
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        }
    }

    pub(super) fn cancel_express_timer(&mut self) {
        if self.model.express_timer.take().is_some() {
            if self.model.active_tab == HubTab::Timer {
                self.model.active_tab = HubTab::Home;
            }
            self.model.sync_compact_idle_width();
            self.sync_live_tick_timer();
            self.sync_anim_timer();
            if self.model.state == ailand_core::IslandState::Compact
                && !self.model.hovered
                && self.model.live_activity.is_none()
                && (self.model.smart_peek_active || self.model.manual_peek)
            {
                self.transition_to(ailand_core::IslandState::Peek);
                return;
            }
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        }
    }

    pub(super) fn on_live_tick(&mut self) {
        let mut dirty = false;
        let now = now_ms();
        let mut cleared_live = false;
        if self
            .model
            .live_activity
            .as_ref()
            .is_some_and(|la| now >= la.expires_at_ms)
        {
            self.model.live_activity = None;
            cleared_live = true;
            dirty = true;
        }

        let mut finished_label: Option<String> = None;
        if let Some(ref mut t) = self.model.express_timer {
            if !t.paused {
                if t.remaining_secs <= 1 {
                    finished_label = Some(t.label.clone());
                } else {
                    t.remaining_secs -= 1;
                    self.model.live_pulse = 0.5;
                    dirty = true;
                }
            }
        }
        if let Some(label) = finished_label {
            self.model.express_timer = None;
            if self.model.active_tab == HubTab::Timer {
                self.model.active_tab = HubTab::Home;
            }
            self.model.sync_compact_idle_width();
            self.sync_live_tick_timer();
            self.trigger_toast_kind(
                "Temporizador finalizado",
                &label,
                6.0,
                ToastKind::Info,
                Some(ColorRgba::from_hex(0xF59E0B, 1.0)),
                None,
            );
            return;
        }

        if cleared_live
            && self.model.state == ailand_core::IslandState::Compact
            && !self.model.hovered
            && self.model.express_timer.is_none()
            && (self.model.smart_peek_active || self.model.manual_peek)
        {
            self.model.sync_compact_idle_width();
            self.sync_live_tick_timer();
            self.transition_to(ailand_core::IslandState::Peek);
            return;
        }

        if dirty {
            self.model.sync_compact_idle_width();
            self.sync_live_tick_timer();
            self.sync_anim_timer();
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        } else {
            self.sync_live_tick_timer();
        }
    }

    pub(super) fn on_shell_hook_event(&mut self, event: usize, hwnd_raw: isize) {
        use crate::services::shell_progress::{
            inspect_progress_window, HSHELL_REDRAW, HSHELL_WINDOWCREATED, HSHELL_WINDOWDESTROYED,
        };
        if self.demo_mode || hwnd_raw == 0 {
            return;
        }
        match event {
            HSHELL_WINDOWCREATED | HSHELL_REDRAW => {
                if let Some((label, pct)) =
                    inspect_progress_window(windows::Win32::Foundation::HWND(hwnd_raw as *mut _))
                {
                    self.shell_progress_hwnd = Some(hwnd_raw);
                    self.sync_shell_progress_timer();
                    self.set_internal_live_activity(label, pct, 15);
                }
            }
            HSHELL_WINDOWDESTROYED if self.shell_progress_hwnd == Some(hwnd_raw) => {
                self.shell_progress_hwnd = None;
                self.sync_shell_progress_timer();
                self.clear_internal_live_activity();
            }
            _ => {}
        }
    }

    pub(super) fn on_shell_progress_tick(&mut self) {
        let Some(hwnd_raw) = self.shell_progress_hwnd else {
            self.sync_shell_progress_timer();
            return;
        };
        if let Some((label, pct)) = crate::services::shell_progress::inspect_progress_window(
            windows::Win32::Foundation::HWND(hwnd_raw as *mut _),
        ) {
            self.set_internal_live_activity(label, pct, 15);
        } else {
            self.shell_progress_hwnd = None;
            self.sync_shell_progress_timer();
            self.clear_internal_live_activity();
        }
    }
}
