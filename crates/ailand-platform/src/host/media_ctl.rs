//! SMTC media controller, Nusa compact lyric width sync, adaptive WASAPI gating, and periodic RAM trim.

use std::time::Instant;

use ailand_core::{
    compute_compact_media_width, ExpandedAction, HubTab, IslandState, MediaCommand, StageMode,
};
use ailand_media::MediaService;

use super::{AppState, WM_APP_MEDIA};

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
            svc.set_visualizer_enabled(self.model.needs_live_audio_waves());
        }
    }

    /// Recomputes compact media pill width for the current lyric line plus optional privacy dot reserve.
    pub(super) fn recalc_compact_media_width(&mut self) {
        let Some(line) = self.model.active_compact_lyric_line() else {
            return;
        };
        let measured = self.render.measure_compact_lyric_width(&line);
        let reserve = if self.model.privacy.is_any_active() {
            ailand_core::COMPACT_MEDIA_PRIVACY_RESERVE
        } else {
            0.0
        };
        let target_w = compute_compact_media_width(measured + reserve);
        self.model.set_compact_media_width(target_w);
        self.sync_anim_timer();
    }

    /// Returns true if the compact single-line lyric text changed.
    pub(super) fn sync_compact_media_width(&mut self) -> bool {
        let Some(line) = self.model.active_compact_lyric_line() else {
            return false;
        };
        if line == self.model.last_compact_text {
            return false;
        }
        let is_first = self.model.last_compact_text.is_empty();
        self.model.last_compact_text = line;
        if !is_first {
            self.model.lyric_fade = 0.0;
        }
        self.recalc_compact_media_width();
        true
    }

    pub(super) fn on_media_update(&mut self) {
        let Some(svc) = &self.media_service else {
            return;
        };
        let prev_key = self.model.media.track_key();
        let snap = svc.snapshot();
        let next_key = snap.track_key();
        let had_media = self.model.media.has_media;
        let has_media = snap.has_media;
        if had_media != has_media && self.model.state == IslandState::Compact && has_media {
            self.ensure_stage_mode(StageMode::TightCompactMedia);
        }
        self.model.apply_media_snapshot(snap);
        if next_key != prev_key {
            self.model.lyric_offset_ms = if has_media {
                let offset = self
                    .ensure_storage()
                    .and_then(|db| db.get_setting(&format!("lyric_offset:{next_key}")))
                    .and_then(|s| s.trim().parse::<i32>().ok())
                    .map(|v| v.clamp(-30_000, 30_000))
                    .unwrap_or(0);
                if self.model.state == IslandState::Peek || self.model.in_game_hidden {
                    if let Some(db) = self.storage.take() {
                        db.shrink_memory();
                        drop(db);
                    }
                }
                offset
            } else {
                0
            };
        }
        if !self.model.in_game_hidden && self.model.state == IslandState::Compact {
            self.sync_compact_media_width();
        }
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        if self.model.state == IslandState::Peek && self.can_compact_idle_now() {
            self.arm_idle_trim_after(super::timers::IDLE_TRIM_PEEK_DELAY_MS);
        } else if self.model.media.has_media && self.model.media.is_playing {
            self.cancel_idle_trim();
        } else if self.can_compact_idle_now() {
            self.arm_idle_trim();
        }
        if self.model.state == IslandState::Peek {
            // Wake anim timer so filament color transitions smoothly (play <-> pause / track change).
            let _ = self.model.ferro.step(
                0.001,
                self.model.pill_spring.current().rect.y,
                10.0,
                self.model.media.has_media && self.model.media.is_playing,
                self.model.media.aura_palette,
                self.model.effective_accent(),
            );
        }
        self.sync_anim_timer();
        if !self.model.in_game_hidden {
            self.refresh_telemetry();
            self.render_now(false);
        }
    }

    pub(super) fn on_media_ui_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_media_tick).as_secs_f32();
        self.last_media_tick = now;
        if !self.model.media.is_playing || self.model.is_media_visually_suspended() {
            self.model.update_audio_aura(dt);
            self.sync_media_timer();
            return;
        }

        let visual_wave_visible = self.model.needs_live_audio_waves();
        if visual_wave_visible {
            if let Some(svc) = &self.media_service {
                self.model.media.audio_bars = svc.audio_bars();
            }
            self.model.update_audio_aura(dt);
        }

        let lyric_changed =
            self.model.state == IslandState::Compact && self.sync_compact_media_width();
        let cur_pos_sec = self.model.effective_position_ms() / 1000;
        let pos_sec_changed = cur_pos_sec != self.last_media_pos_sec;
        self.last_media_pos_sec = cur_pos_sec;
        let expanded_home = self.model.state == IslandState::Expanded
            && self.model.active_tab == HubTab::Home;
        let word_sweep_compact = self.model.state == IslandState::Compact
            && self.model.settings.show_lyrics
            && !self.model.is_eco_mode()
            && self.model.media.has_word_synced_lyrics();
        let expanded_home_live = expanded_home && !self.model.is_eco_mode();
        let should_render = visual_wave_visible
            || lyric_changed
            || word_sweep_compact
            || expanded_home_live
            || (expanded_home && (pos_sec_changed || self.model.lyrics_expanded));

        if should_render {
            self.render_now(false);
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
                // Run strictly on the UI thread immediately after user click so Windows grants foreground activation.
                let aumid = &self.model.media.source_app_id;
                let _ = ailand_media::focus_media_app_window(
                    aumid,
                    &self.model.media.title,
                    &self.model.media.artist,
                );
                true
            }
            ExpandedAction::MediaNextSession => {
                if let Some(svc) = &self.media_service {
                    svc.send_command(MediaCommand::NextSession);
                }
                true
            }
            ExpandedAction::MediaToggleLyricsView => {
                self.model.lyrics_expanded = !self.model.lyrics_expanded;
                self.sync_media_timer();
                true
            }
            ExpandedAction::MediaLyricOffset(delta) => {
                if delta == 0 {
                    self.model.lyric_offset_ms = 0;
                } else {
                    self.model.lyric_offset_ms =
                        (self.model.lyric_offset_ms + delta).clamp(-30_000, 30_000);
                }
                if self.model.media.has_media && !self.demo_mode {
                    let key = format!("lyric_offset:{}", self.model.media.track_key());
                    let val = self.model.lyric_offset_ms.to_string();
                    if let Some(db) = self.ensure_storage() {
                        db.set_setting(&key, &val);
                    }
                }
                self.model.last_compact_text.clear();
                self.sync_compact_media_width();
                true
            }
            ExpandedAction::MediaSeek(permille) => {
                if self.model.media.duration_ms > 0 {
                    let pos_ms = (permille as u64 * self.model.media.duration_ms) / 1000;
                    self.model.playback_clock.seek(pos_ms, Instant::now());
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
