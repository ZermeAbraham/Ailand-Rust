//! SMTC media controller, Nusa compact lyric width sync, adaptive WASAPI gating, and periodic RAM trim.

use std::time::Instant;

use ailand_core::{
    compute_compact_media_width, ExpandedAction, IslandState, MediaCommand, StageMode, ThemeId,
};
use ailand_media::MediaService;

use super::{AppState, WM_APP_MEDIA};

const PERIODIC_TRIM_SEC: f32 = 8.0;

impl AppState {
    pub(super) fn start_media_service(&mut self) {
        if self.media_service.is_none() {
            let svc = MediaService::start(self.hwnd.0 as isize, WM_APP_MEDIA);
            self.media_service = Some(svc);
            self.sync_media_visualizer_state();
        }
    }

    pub(super) fn sync_media_visualizer_state(&self) {
        if let Some(svc) = &self.media_service {
            let want = self.model.settings.audio_reactive_waves && !self.model.in_game_hidden;
            svc.set_visualizer_enabled(want);
        }
    }

    /// Returns true if the compact single-line lyric text changed.
    pub(super) fn sync_compact_media_width(&mut self) -> bool {
        let Some(line) = self.model.active_compact_lyric_line() else {
            return false;
        };
        if line == self.model.last_compact_text {
            return false;
        }
        let measured = self.render.measure_compact_lyric_width(&line);
        let target_w = compute_compact_media_width(measured);
        self.model.last_compact_text = line;
        self.model.set_compact_media_width(target_w);
        self.sync_anim_timer();
        true
    }

    pub(super) fn on_media_update(&mut self) {
        let Some(svc) = &self.media_service else {
            return;
        };
        let snap = svc.snapshot();
        let had_media = self.model.media.has_media;
        let has_media = snap.has_media;
        if had_media != has_media && self.model.state == IslandState::Compact && has_media {
            self.ensure_stage_mode(StageMode::TightCompactMedia);
        }
        self.model.apply_media_snapshot(snap);
        self.sync_compact_media_width();
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        self.sync_anim_timer();
        if !self.model.in_game_hidden {
            self.render.trim_idle();
            self.refresh_telemetry();
            let _ = self.render.render(&self.model, false);
        }
    }

    pub(super) fn on_media_ui_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_media_tick).as_secs_f32();
        self.last_media_tick = now;
        if !self.model.media.is_playing || self.model.in_game_hidden {
            self.model.update_audio_aura(dt);
            self.sync_media_timer();
            return;
        }
        self.model.playback_elapsed_sec += dt.clamp(0.0, 0.75);
        self.media_trim_accum_sec += dt.clamp(0.0, 0.75);

        let waves_on = self.model.settings.audio_reactive_waves;
        let visual_wave_visible = waves_on
            && (self.model.state == IslandState::Expanded
                || self.model.state == IslandState::Peek
                || (self.model.state == IslandState::Compact
                    && self.model.theme == ThemeId::AlbumAura));

        if visual_wave_visible {
            if let Some(svc) = &self.media_service {
                self.model.media.audio_bars = svc.audio_bars();
            }
            self.model.update_audio_aura(dt);
        }

        let lyric_changed = self.sync_compact_media_width();
        let should_render = visual_wave_visible
            || lyric_changed
            || self.model.state == IslandState::Expanded;

        if should_render {
            let _ = self.render.render(&self.model, false);
        }
        if self.media_trim_accum_sec >= PERIODIC_TRIM_SEC {
            self.media_trim_accum_sec = 0.0;
            self.render.trim_idle();
        }
    }

    pub(super) fn handle_media_action(&mut self, action: ExpandedAction) -> bool {
        match action {
            ExpandedAction::MediaPrev => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::PrevTrack);
                }
                true
            }
            ExpandedAction::MediaPlayPause => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::TogglePlayPause);
                }
                true
            }
            ExpandedAction::MediaNext => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::NextTrack);
                }
                true
            }
            ExpandedAction::MediaFocusApp => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::FocusApp);
                }
                true
            }
            ExpandedAction::MediaSeek(permille) => {
                if self.model.media.duration_ms > 0 {
                    let pos_ms = (permille as u64 * self.model.media.duration_ms) / 1000;
                    self.model.playback_anchor_ms = pos_ms;
                    self.model.playback_elapsed_sec = 0.0;
                    if let Some(svc) = &self.media_service {
                        svc.send_command(MediaCommand::Seek(pos_ms));
                    }
                    self.sync_compact_media_width();
                }
                true
            }
            _ => false,
        }
    }
}
