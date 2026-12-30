//! Host controller for the event-driven mic/cam privacy watcher and 1-click mic mute toggle.

use crate::services::{toggle_system_mic_mute, PrivacyMonitor};

use super::{AppState, WM_APP_PRIVACY};

impl AppState {
    pub(super) fn start_privacy_monitor(&mut self) {
        if self.privacy_monitor.is_none() && !self.demo_mode {
            self.privacy_monitor = PrivacyMonitor::start(self.hwnd.0 as isize, WM_APP_PRIVACY);
        }
    }

    pub(super) fn stop_privacy_monitor(&mut self) {
        self.privacy_monitor = None;
    }

    pub(super) fn on_privacy_events(&mut self) {
        let Some(ref svc) = self.privacy_monitor else {
            return;
        };
        let next = svc.snapshot();
        let prev_active = self.model.privacy.is_any_active();
        if !self.model.apply_privacy_state(next) {
            return;
        }
        if self.model.media.has_media && self.model.privacy.is_any_active() != prev_active {
            self.recalc_compact_media_width();
        }
        if !self.model.in_game_hidden {
            self.sync_anim_timer();
            self.render_now(false);
        }
    }

    pub(super) fn toggle_mic_mute_now(&mut self) {
        match toggle_system_mic_mute() {
            Some(new_muted) => {
                self.model.privacy.mic_muted = new_muted;
                self.model.privacy.has_mic_device = true;
                self.cancel_hover_open_timer();
                if !self.model.in_game_hidden {
                    self.render_now(false);
                }
            }
            None => {
                self.trigger_toast("Micrófono", "No hay micrófono de sistema activo", 2.0);
            }
        }
    }
}
