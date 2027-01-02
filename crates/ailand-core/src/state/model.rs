//! `IslandModel` struct definition, construction, resource release, and media/aura helpers.

use crate::app_launch::AppLaunchData;
use crate::discord::DiscordModel;
use crate::gaming::GameBarModel;
use crate::layout::{
    compute_target_pill_with_compact_w, stage_size_for_mode, ExpandedAction, HubTab, PillGeometry,
    RectF, StageMode, COMPACT_H, COMPACT_MEDIA_H, COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W,
    COMPACT_MEDIA_W, COMPACT_RADIUS, TOAST_H, TOAST_RADIUS, TOAST_W, TOP_PAD_NORMAL,
};
use crate::media::{resolve_compact_lyric_text, MediaSnapshot, PlaybackClock};
use crate::motion::{Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_LYRIC_GLIDE};
use crate::productivity::{
    ClipboardFilter, ClipboardItem, ShelfItem, TempUnit, WeatherSnapshot, CLIPBOARD_VISIBLE_ROWS,
    SHELF_VISIBLE_TILES,
};
use crate::settings::AppSettings;
use crate::theme::{theme_spec, ColorRgba, ThemeId};

use super::{IslandState, QuickAskModel, ToastData};

/// Pure application model shared between renderer and platform loop.
#[derive(Debug, Clone)]
pub struct IslandModel {
    pub state: IslandState,
    pub return_state: IslandState,
    pub theme: ThemeId,
    pub hovered: bool,
    pub hovered_action: Option<ExpandedAction>,
    pub hover_spring: Spring1D,
    pub hover_pop_spring: Spring1D,
    pub cursor_dip: Option<(f32, f32)>,
    pub pill_spring: SpringRect,
    pub toast: Option<ToastData>,
    pub app_launch: Option<AppLaunchData>,
    pub media: MediaSnapshot,
    pub compact_media_w_dip: f32,
    pub last_compact_text: String,
    pub lyric_fade: f32,
    pub aura_phase: f32,
    pub aura_bass: f32,
    pub aura_mid: f32,
    pub aura_high: f32,
    pub playback_clock: PlaybackClock,
    pub stage_w_dip: f32,
    pub stage_h_dip: f32,
    pub clock_text: String,
    pub private_mb: f32,
    pub ws_mb: f32,
    pub backdrop_mode: &'static str,
    // Productivity Core (Hito 1C)
    pub active_tab: HubTab,
    pub clipboard_items: Vec<ClipboardItem>,
    pub clipboard_filter: ClipboardFilter,
    pub clipboard_incognito: bool,
    pub clipboard_incognito_label: String,
    pub clipboard_search: String,
    pub clipboard_search_active: bool,
    pub clipboard_scroll: usize,
    pub lyric_offset_ms: i32,
    pub lyrics_expanded: bool,
    pub shelf_items: Vec<ShelfItem>,
    pub shelf_scroll: usize,
    pub weather: Option<WeatherSnapshot>,
    pub weather_unit: TempUnit,
    pub weather_loading: bool,
    pub weather_error: Option<String>,
    pub drag_active: bool,
    pub drag_pos_dip: Option<(f32, f32)>,
    pub drop_burst_progress: f32,
    pub drop_burst_origin_dip: Option<(f32, f32)>,
    pub settings: AppSettings,
    pub recent_clip: Option<ClipboardItem>,
    pub oled_shift_dip: (f32, f32),
    pub in_game_hidden: bool,
    pub system_battery_saver: bool,
    pub system_reduced_motion: bool,
    pub smooth_lite_active: bool,
    pub smooth_accent_override: Option<ColorRgba>,
    // Integrated Quick Ask, Game Bar, Discord & Smart Edge Peek
    pub quick_ask: QuickAskModel,
    pub gamebar: GameBarModel,
    pub discord: DiscordModel,
    /// Lazy UI projection for `HubTab::Vault` (strictly `None` = 0 bytes when closed; NO secrets).
    pub vault: Option<Box<crate::vault_ui::VaultViewModel>>,
    pub onboarding_step: u8,
    pub smart_peek_active: bool,
    pub manual_peek: bool,
    pub peek_hover_wake: bool,
    pub ferro: super::FerrofluidState,
    pub privacy: crate::privacy::PrivacyState,
    pub osd: Option<crate::osd::OsdState>,
    pub sys_audio: crate::osd::SystemAudioSnapshot,
    pub live_display_level: f32,
    pub live_pulse: f32,
    pub live_activity: Option<crate::live_activity::LiveActivity>,
    pub express_timer: Option<crate::live_activity::ExpressTimer>,
    pub(super) active_spring: SpringParams,
}

impl Default for IslandModel {
    fn default() -> Self {
        Self::new()
    }
}

impl IslandModel {
    pub fn new() -> Self {
        let (stage_w_dip, stage_h_dip) = stage_size_for_mode(StageMode::TightCompact);
        let initial_pill = compute_target_pill_with_compact_w(
            IslandState::Compact,
            false,
            COMPACT_MEDIA_W,
            stage_w_dip,
            TOP_PAD_NORMAL,
            0.0,
        );
        Self {
            state: IslandState::Compact,
            return_state: IslandState::Compact,
            theme: ThemeId::LiquidGlass,
            hovered: false,
            hovered_action: None,
            hover_spring: Spring1D::new(0.0),
            hover_pop_spring: Spring1D::new(0.0),
            cursor_dip: None,
            pill_spring: SpringRect::from_geometry(initial_pill),
            toast: None,
            app_launch: None,
            media: MediaSnapshot::default(),
            compact_media_w_dip: COMPACT_MEDIA_W,
            last_compact_text: String::new(),
            lyric_fade: 1.0,
            aura_phase: 0.0,
            aura_bass: 0.0,
            aura_mid: 0.0,
            aura_high: 0.0,
            playback_clock: PlaybackClock::new(),
            stage_w_dip,
            stage_h_dip,
            clock_text: String::from("00:00"),
            private_mb: 0.0,
            ws_mb: 0.0,
            backdrop_mode: "Initializing",
            active_tab: HubTab::Home,
            clipboard_items: Vec::new(),
            clipboard_filter: ClipboardFilter::All,
            clipboard_incognito: false,
            clipboard_incognito_label: String::from("Incógnito"),
            clipboard_search: String::new(),
            clipboard_search_active: false,
            clipboard_scroll: 0,
            lyric_offset_ms: 0,
            lyrics_expanded: false,
            shelf_items: Vec::new(),
            shelf_scroll: 0,
            weather: None,
            weather_unit: TempUnit::Celsius,
            weather_loading: false,
            weather_error: None,
            drag_active: false,
            drag_pos_dip: None,
            drop_burst_progress: 0.0,
            drop_burst_origin_dip: None,
            settings: AppSettings::default(),
            recent_clip: None,
            oled_shift_dip: (0.0, 0.0),
            in_game_hidden: false,
            system_battery_saver: false,
            system_reduced_motion: false,
            smooth_lite_active: false,
            smooth_accent_override: None,
            quick_ask: QuickAskModel::new(),
            gamebar: GameBarModel::new(),
            discord: DiscordModel::new(),
            vault: None,
            onboarding_step: 0,
            smart_peek_active: false,
            manual_peek: false,
            peek_hover_wake: false,
            ferro: super::FerrofluidState::new_floating(),
            privacy: crate::privacy::PrivacyState::default(),
            osd: None,
            sys_audio: crate::osd::SystemAudioSnapshot::default(),
            live_display_level: 0.0,
            live_pulse: 0.0,
            live_activity: None,
            express_timer: None,
            active_spring: SPRING_COLLAPSE,
        }
    }

    /// Frees Game Bar covers and game list memory immediately when closing `IslandState::GameBar`.
    pub fn release_gamebar_resources(&mut self) {
        self.gamebar.games.clear();
        self.gamebar.games.shrink_to_fit();
        self.gamebar.selected_game = 0;
        self.gamebar.carousel_spring.snap(0.0);
        self.gamebar.status_text.clear();
        self.gamebar.hover_close = false;
        self.gamebar.hover_tab = None;
    }

    /// Frees Quick Ask query, search hits, and AI response buffers immediately on close.
    pub fn release_quick_ask_resources(&mut self) {
        self.quick_ask.reset();
    }

    pub fn release_discord_view_cache(&mut self) {
        self.discord.release_cache();
    }

    /// Drops the lazy Vault UI projection immediately (0 bytes overhead when closed).
    pub fn release_vault_view(&mut self) {
        self.vault = None;
    }

    pub fn visible_clipboard_count(&self) -> usize {
        self.clipboard_items
            .len()
            .saturating_sub(self.clipboard_scroll)
            .min(CLIPBOARD_VISIBLE_ROWS)
    }

    pub fn visible_shelf_count(&self) -> usize {
        self.shelf_items
            .len()
            .saturating_sub(self.shelf_scroll)
            .min(SHELF_VISIBLE_TILES)
    }

    pub fn trigger_drop_burst(&mut self, origin_dip: Option<(f32, f32)>) {
        self.drag_active = false;
        self.drag_pos_dip = None;
        self.drop_burst_origin_dip = origin_dip;
        self.drop_burst_progress = 0.001;
    }

    pub fn effective_position_ms(&self) -> u64 {
        if !self.media.has_media {
            return 0;
        }
        self.playback_clock.position_ms(self.media.duration_ms)
    }

    /// Falls back to neutral `LiquidGlass` when `AlbumAura` is selected with no active media.
    pub fn effective_theme_id(&self) -> ThemeId {
        if self.theme == ThemeId::AlbumAura && !self.media.has_media {
            ThemeId::LiquidGlass
        } else {
            self.theme
        }
    }

    pub fn is_eco_mode(&self) -> bool {
        self.settings.eco_mode || self.system_battery_saver
    }

    pub fn is_reduced_motion(&self) -> bool {
        self.system_reduced_motion
    }

    pub fn effective_pill_spring(&self) -> SpringParams {
        if self.is_eco_mode() {
            self.active_spring.eco_softened()
        } else {
            self.active_spring
        }
    }

    pub fn effective_audio_waves(&self) -> bool {
        self.settings.audio_reactive_waves && !self.is_eco_mode()
    }

    /// Returns `true` when media visuals (word-sync lyrics, seek bar, waves) are hidden or off-tab.
    pub fn is_media_visually_suspended(&self) -> bool {
        self.in_game_hidden
            || matches!(
                self.state,
                IslandState::Peek | IslandState::GameBar | IslandState::QuickAsk
            )
            || (self.state == IslandState::Expanded && self.active_tab != HubTab::Home)
    }

    /// Returns `true` strictly when WASAPI audio-reactive waves are visible and active.
    pub fn needs_live_audio_waves(&self) -> bool {
        self.effective_audio_waves()
            && !self.in_game_hidden
            && self.media.has_media
            && self.media.is_playing
            && self.theme.supports_album_aura()
            && matches!(
                (self.state, self.active_tab),
                (IslandState::Compact, _) | (IslandState::Expanded, HubTab::Home)
            )
    }

    pub fn effective_uses_backdrop_blur(&self) -> bool {
        self.effective_theme_id().uses_backdrop_blur() && !self.is_eco_mode()
    }

    pub fn effective_mod_clipboard(&self) -> bool {
        self.settings.mod_clipboard && !self.smooth_lite_active
    }

    pub fn effective_mod_weather(&self) -> bool {
        self.settings.mod_weather && !self.smooth_lite_active
    }

    pub fn effective_mod_notifications(&self) -> bool {
        self.settings.mod_notifications && !self.smooth_lite_active
    }

    pub fn effective_modules(&self) -> crate::settings::ModuleFlags {
        let mut m = crate::settings::ModuleFlags::from_settings(&self.settings);
        if self.smooth_lite_active {
            m.clipboard = false;
            m.weather = false;
        }
        if self.active_tab != HubTab::Vault && self.vault.is_none() {
            m.vault = false;
        }
        m
    }

    pub fn effective_accent(&self) -> ColorRgba {
        if self.media.has_media {
            if let Some(aura) = self.media.aura_color {
                return aura;
            }
        }
        if let Some(smooth_acc) = self.smooth_accent_override {
            return smooth_acc;
        }
        theme_spec(self.effective_theme_id()).accent
    }

    /// Single-line compact media label (lyric ONLY when playing with synced lyrics).
    pub fn active_compact_lyric_line(&self) -> Option<String> {
        if !self.media.has_media {
            return None;
        }
        let pos_ms = self.lyric_position_ms();
        Some(resolve_compact_lyric_text(
            &self.media,
            pos_ms,
            self.settings.show_lyrics,
        ))
    }

    /// Active compact lyric `LyricLine` reference when playing with synced lyrics enabled.
    pub fn active_compact_lyric_ref(&self) -> Option<&crate::media::LyricLine> {
        if !self.media.has_media || !self.settings.show_lyrics || !self.media.is_playing {
            return None;
        }
        let pos_ms = self.lyric_position_ms();
        self.media.active_lyric_line(pos_ms)
    }

    pub fn lyric_position_ms(&self) -> u64 {
        let base = self.effective_position_ms() as i64;
        (base + self.lyric_offset_ms as i64).max(0) as u64
    }

    /// Returns `(prev_line, current_line, next_line)` references without heap allocations.
    pub fn surrounding_lyric_refs(
        &self,
    ) -> (
        Option<&crate::media::LyricLine>,
        Option<&crate::media::LyricLine>,
        Option<&crate::media::LyricLine>,
    ) {
        if self.media.lyrics.is_empty() {
            return (None, None, None);
        }
        let pos = self.lyric_position_ms();
        let next_idx = self.media.lyrics.partition_point(|l| l.time_ms <= pos);
        if next_idx == 0 {
            return (None, None, self.media.lyrics.first());
        }
        let cur = next_idx - 1;
        let prev = cur.checked_sub(1).and_then(|i| self.media.lyrics.get(i));
        let curr = self.media.lyrics.get(cur);
        let next = self.media.lyrics.get(cur + 1);
        (prev, curr, next)
    }

    /// Returns `(prev_line, current_line, next_line)` text without heap allocations.
    pub fn surrounding_lyric_lines(&self) -> (Option<&str>, Option<&str>, Option<&str>) {
        let (p, c, n) = self.surrounding_lyric_refs();
        (
            p.map(|l| l.text.as_str()),
            c.map(|l| l.text.as_str()),
            n.map(|l| l.text.as_str()),
        )
    }

    /// Smoothly updates the compact media pill width to fit the current lyric verse.
    pub fn set_compact_media_width(&mut self, width_dip: f32) {
        let clamped = width_dip.clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W);
        if (clamped - self.compact_media_w_dip).abs() < 1.0 {
            return;
        }
        self.compact_media_w_dip = clamped;
        if self.state == IslandState::Compact && self.media.has_media {
            if (self.pill_spring.h.value - COMPACT_MEDIA_H).abs() < 8.0 {
                self.active_spring = SPRING_LYRIC_GLIDE;
            }
            let target = compute_target_pill_with_compact_w(
                IslandState::Compact,
                true,
                self.compact_media_w_dip,
                self.stage_w_dip,
                TOP_PAD_NORMAL,
                0.0,
            );
            if self.is_reduced_motion() {
                self.pill_spring.snap(target);
            } else {
                self.pill_spring.set_target(target);
            }
        }
    }

    /// Advances smoothed bass/mid/high audio-reactive aura envelopes and drift phase.
    pub fn update_audio_aura(&mut self, dt_sec: f32) {
        let dt = dt_sec.clamp(0.0, 0.1);
        let (raw_b, raw_m, raw_h) = if self.media.has_media && self.media.is_playing {
            let bars = self.media.audio_bars;
            (
                (bars[0] * 0.60 + bars[1] * 0.40).clamp(0.0, 1.0),
                (bars[2] * 0.65 + bars[3] * 0.35).clamp(0.0, 1.0),
                bars[4].clamp(0.0, 1.0),
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        let smooth = |cur: &mut f32, raw: f32, tau_atk: f32, tau_dec: f32| {
            let tau = if raw > *cur { tau_atk } else { tau_dec };
            let alpha = 1.0 - (-dt / tau).exp();
            *cur += (raw - *cur) * alpha;
        };
        smooth(&mut self.aura_bass, raw_b, 0.040, 0.22);
        smooth(&mut self.aura_mid, raw_m, 0.065, 0.28);
        smooth(&mut self.aura_high, raw_h, 0.080, 0.24);
        if self.media.has_media && self.media.is_playing {
            self.aura_phase = (self.aura_phase
                + dt * (0.42 + self.aura_bass * 1.15 + self.aura_mid * 0.65))
                % std::f32::consts::TAU;
        }
    }

    /// Computes the resting pill geometry for `state`, widening idle Compact when privacy,
    /// a Live Activity, or an Express Timer is active.
    pub fn target_pill_for(&self, state: IslandState) -> PillGeometry {
        if state == IslandState::Toast
            && self
                .toast
                .as_ref()
                .is_some_and(|t| t.secondary_action_label.is_some())
        {
            let pw = 444.0_f32.min(self.stage_w_dip - 16.0).max(TOAST_W);
            let x = ((self.stage_w_dip - pw) * 0.5).max(0.0);
            return PillGeometry {
                rect: RectF::new(x, TOP_PAD_NORMAL, pw, TOAST_H),
                radius: TOAST_RADIUS,
            };
        }
        if state == IslandState::Compact && (self.live_activity.is_some() || self.express_timer.is_some()) {
            let pw = crate::live_activity::COMPACT_ACTIVITY_W;
            let ph = COMPACT_H;
            let x = ((self.stage_w_dip - pw) * 0.5).max(0.0);
            return PillGeometry {
                rect: RectF::new(x, TOP_PAD_NORMAL, pw, ph),
                radius: COMPACT_RADIUS,
            };
        }
        if state == IslandState::Compact && !self.media.has_media && self.privacy.is_any_active() {
            let pw = crate::privacy::COMPACT_PRIVACY_W;
            let ph = COMPACT_H;
            let x = ((self.stage_w_dip - pw) * 0.5).max(0.0);
            return PillGeometry {
                rect: RectF::new(x, TOP_PAD_NORMAL, pw, ph),
                radius: COMPACT_RADIUS,
            };
        }
        compute_target_pill_with_compact_w(
            state,
            self.media.has_media,
            self.compact_media_w_dip,
            self.stage_w_dip,
            TOP_PAD_NORMAL,
            0.0,
        )
    }

    /// Smoothly updates compact pill width when Live Activity / Timer state flips.
    pub fn sync_compact_idle_width(&mut self) {
        if self.state == IslandState::Compact {
            self.active_spring = SPRING_LYRIC_GLIDE;
            let target = self.target_pill_for(IslandState::Compact);
            if self.is_reduced_motion() {
                self.pill_spring.snap(target);
            } else {
                self.pill_spring.set_target(target);
            }
        }
    }

    /// Applies an updated privacy state; returns `true` only if the state actually changed.
    pub fn apply_privacy_state(&mut self, next: crate::privacy::PrivacyState) -> bool {
        if self.privacy == next {
            return false;
        }
        self.privacy = next;
        if self.state == IslandState::Compact && !self.media.has_media {
            self.active_spring = SPRING_LYRIC_GLIDE;
            let target = self.target_pill_for(IslandState::Compact);
            if self.is_reduced_motion() {
                self.pill_spring.snap(target);
            } else {
                self.pill_spring.set_target(target);
            }
        }
        true
    }

    /// Updates media state and widens/shrinks the compact pill smoothly on `has_media` changes.
    /// Re-anchors the monotonic clock ONLY when `timeline_seq` advances (never on async `LyricsReady`).
    pub fn apply_media_snapshot(&mut self, snap: MediaSnapshot) {
        let had_media = self.media.has_media;
        let has_media = snap.has_media;
        let now = std::time::Instant::now();
        let track_changed = snap.track_key() != self.media.track_key();
        let must_reanchor = snap.timeline_seq != self.media.timeline_seq
            || snap.timeline_seq == 0
            || snap.has_media != self.media.has_media
            || track_changed;
        if must_reanchor {
            self.playback_clock.reanchor(
                snap.position_ms,
                snap.has_media && snap.is_playing,
                snap.playback_rate,
                now,
            );
        } else if snap.is_playing != self.media.is_playing {
            // Freeze/resume at the exact monotonic position when SMTC did not send a new timeline.
            self.playback_clock.set_playing(snap.is_playing, snap.duration_ms, now);
        }
        self.media = snap;

        if !has_media {
            self.compact_media_w_dip = COMPACT_MEDIA_W;
            self.last_compact_text.clear();
            self.aura_bass = 0.0;
            self.aura_mid = 0.0;
            self.aura_high = 0.0;
        }

        if had_media != has_media && self.state == IslandState::Compact {
            let needed = if has_media {
                StageMode::TightCompactMedia
            } else {
                StageMode::TightCompact
            };
            let (sw, sh) = stage_size_for_mode(needed);
            if sw > self.stage_w_dip {
                self.sync_stage_size(sw, sh);
            }
            self.active_spring = SPRING_EXPAND;
            let target = self.target_pill_for(IslandState::Compact);
            if self.is_reduced_motion() {
                self.pill_spring.snap(target);
            } else {
                self.pill_spring.set_target(target);
            }
        }
    }
}

#[cfg(test)]
mod model_vault_tests {
    use super::*;

    #[test]
    fn effective_modules_hides_vault_when_inactive() {
        let mut m = IslandModel::new();
        m.settings.mod_vault = true;
        m.active_tab = HubTab::Home;
        m.vault = None;
        assert!(!m.effective_modules().vault);

        m.active_tab = HubTab::Vault;
        assert!(m.effective_modules().vault);
    }

    #[test]
    fn lyrics_ready_with_same_timeline_seq_does_not_rewind_clock() {
        let mut m = IslandModel::new();
        let snap1 = MediaSnapshot {
            has_media: true,
            is_playing: true,
            title: "Song".into(),
            artist: "Artist".into(),
            position_ms: 10_000,
            duration_ms: 180_000,
            timeline_seq: 5,
            playback_rate: 1.0,
            ..Default::default()
        };
        m.apply_media_snapshot(snap1.clone());
        let future = std::time::Instant::now() + std::time::Duration::from_secs(4);
        m.playback_clock.reanchor(14_000, true, 1.0, std::time::Instant::now());
        let mut snap_lyrics = snap1;
        snap_lyrics.position_ms = 10_000; // stale position carried by async LyricsReady
        snap_lyrics.lyrics = crate::media::parse_lrc("[00:10.00]Hello");
        snap_lyrics.lyrics_track_key = snap_lyrics.track_key();
        m.apply_media_snapshot(snap_lyrics);
        assert!(m.playback_clock.position_ms_at(180_000, future) >= 17_000);
        assert_eq!(m.media.lyrics.len(), 1);
    }

    #[test]
    fn pause_resume_with_same_timeline_seq_freezes_without_jumping() {
        let mut m = IslandModel::new();
        let base = MediaSnapshot {
            has_media: true,
            is_playing: true,
            title: "Song".into(),
            artist: "Artist".into(),
            position_ms: 10_000,
            duration_ms: 180_000,
            timeline_seq: 9,
            playback_rate: 1.0,
            ..Default::default()
        };
        m.apply_media_snapshot(base.clone());
        let t0 = std::time::Instant::now();
        m.playback_clock.reanchor(15_000, true, 1.0, t0);
        let mut paused = base;
        paused.is_playing = false;
        paused.position_ms = 10_000; // stale pos must NOT rewind or jump
        m.apply_media_snapshot(paused);
        let later = t0 + std::time::Duration::from_secs(30);
        let pos = m.playback_clock.position_ms_at(180_000, later);
        assert!((15_000..=16_000).contains(&pos));
    }
}
