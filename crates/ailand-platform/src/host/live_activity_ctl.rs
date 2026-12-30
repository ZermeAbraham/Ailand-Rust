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
            self.model.liquid_energy = 1.0;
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
        self.model.liquid_energy = 1.0;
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
                self.model.liquid_energy = 0.7;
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
            self.model.liquid_energy = 0.9;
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
            if !self.model.in_game_hidden {
                self.render_now(false);
            }
        }
    }

    pub(super) fn on_live_tick(&mut self) {
        let mut dirty = false;
        let now = now_ms();
        if self
            .model
            .live_activity
            .as_ref()
            .is_some_and(|la| now >= la.expires_at_ms)
        {
            self.model.live_activity = None;
            dirty = true;
        }

        let mut finished_label: Option<String> = None;
        if let Some(ref mut t) = self.model.express_timer {
            if !t.paused {
                if t.remaining_secs <= 1 {
                    finished_label = Some(t.label.clone());
                } else {
                    t.remaining_secs -= 1;
                    self.model.liquid_energy = 0.65;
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
}
