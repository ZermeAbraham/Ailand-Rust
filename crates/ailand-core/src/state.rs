//! Pure state machine coordinating island modes, media, elastic springs, toasts, and telemetry.

use crate::layout::{
    compute_target_pill_with_compact_w, stage_size_for_mode, ExpandedAction, HubTab, PillGeometry,
    RectF, StageMode, COMPACT_MEDIA_H, COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_W,
    SHADOW_MARGIN,
};
use crate::media::MediaSnapshot;
use crate::motion::{
    Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER,
    SPRING_HOVER_POP, SPRING_LYRIC_GLIDE, SPRING_ORB, SPRING_TOAST,
};
use crate::productivity::{
    ClipboardFilter, ClipboardItem, ShelfItem, TempUnit, WeatherSnapshot, CLIPBOARD_VISIBLE_ROWS,
    SHELF_VISIBLE_TILES,
};
use crate::theme::{theme_spec, ColorRgba, ThemeId};

/// Visual state of the Dynamic Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandState {
    Compact,
    Expanded,
    Orb,
    Toast,
}

/// Payload shown in `IslandState::Toast`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastData {
    pub title: String,
    pub subtitle: String,
    pub total_sec: f32,
    pub remaining_sec: f32,
}

impl ToastData {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, duration_sec: f32) -> Self {
        let dur = duration_sec.max(0.5);
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            total_sec: dur,
            remaining_sec: dur,
        }
    }

    pub fn progress(&self) -> f32 {
        (self.remaining_sec / self.total_sec).clamp(0.0, 1.0)
    }
}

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
    pub media: MediaSnapshot,
    pub compact_media_w_dip: f32,
    pub last_compact_text: String,
    pub aura_phase: f32,
    pub aura_bass: f32,
    pub aura_mid: f32,
    pub aura_high: f32,
    pub playback_anchor_ms: u64,
    pub playback_elapsed_sec: f32,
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
    pub clipboard_scroll: usize,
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
    active_spring: SpringParams,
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
            SHADOW_MARGIN,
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
            media: MediaSnapshot::default(),
            compact_media_w_dip: COMPACT_MEDIA_W,
            last_compact_text: String::new(),
            aura_phase: 0.0,
            aura_bass: 0.0,
            aura_mid: 0.0,
            aura_high: 0.0,
            playback_anchor_ms: 0,
            playback_elapsed_sec: 0.0,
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
            clipboard_scroll: 0,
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
            active_spring: SPRING_COLLAPSE,
        }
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
        let extra = if self.media.is_playing {
            (self.playback_elapsed_sec.max(0.0) * 1000.0) as u64
        } else {
            0
        };
        let pos = self.playback_anchor_ms.saturating_add(extra);
        if self.media.duration_ms > 0 {
            pos.min(self.media.duration_ms)
        } else {
            pos
        }
    }

    pub fn effective_accent(&self) -> ColorRgba {
        if self.media.has_media {
            if let Some(aura) = self.media.aura_color {
                return aura;
            }
        }
        theme_spec(self.theme).accent
    }

    /// Active `(top_line, sub_line)` rendered inside the compact media pill.
    pub fn active_compact_display_lines(&self) -> Option<(&str, &str)> {
        if !self.media.has_media {
            return None;
        }
        let pos_ms = self.effective_position_ms();
        if self.media.is_playing {
            if let Some(lyric) = self.media.active_lyric(pos_ms) {
                return Some((lyric, self.media.title.as_str()));
            }
        }
        let sub = if !self.media.artist.is_empty() {
            self.media.artist.as_str()
        } else {
            "Reproduciendo"
        };
        Some((self.media.title.as_str(), sub))
    }

    /// Smoothly updates the compact media pill width to fit the current lyric verse.
    pub fn set_compact_media_width(&mut self, width_dip: f32) {
        let clamped = width_dip.clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W);
        if (clamped - self.compact_media_w_dip).abs() < 1.0 {
            return;
        }
        self.compact_media_w_dip = clamped;
        if self.state == IslandState::Compact && self.media.has_media {
            // Do not override SPRING_COLLAPSE if a lyric changes mid-collapse.
            if (self.pill_spring.h.value - COMPACT_MEDIA_H).abs() < 8.0 {
                self.active_spring = SPRING_LYRIC_GLIDE;
            }
            let target = compute_target_pill_with_compact_w(
                IslandState::Compact,
                true,
                self.compact_media_w_dip,
                self.stage_w_dip,
                SHADOW_MARGIN,
                0.0,
            );
            self.pill_spring.set_target(target);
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
        let smooth = |cur: &mut f32, raw: f32| {
            let alpha = if raw > *cur { 0.38 } else { 0.14 };
            *cur += (raw - *cur) * alpha;
        };
        smooth(&mut self.aura_bass, raw_b);
        smooth(&mut self.aura_mid, raw_m);
        smooth(&mut self.aura_high, raw_h);
        if self.media.has_media && self.media.is_playing {
            self.aura_phase = (self.aura_phase
                + dt * (0.95 + self.aura_bass * 1.45 + self.aura_mid * 0.75))
                % std::f32::consts::TAU;
        }
    }

    /// Updates media state and widens/shrinks the compact pill smoothly on `has_media` changes.
    pub fn apply_media_snapshot(&mut self, snap: MediaSnapshot) {
        let had_media = self.media.has_media;
        let has_media = snap.has_media;
        self.playback_anchor_ms = snap.position_ms;
        self.playback_elapsed_sec = 0.0;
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
            let target = compute_target_pill_with_compact_w(
                IslandState::Compact,
                has_media,
                self.compact_media_w_dip,
                self.stage_w_dip,
                SHADOW_MARGIN,
                0.0,
            );
            self.pill_spring.set_target(target);
        }
    }

    /// Returns the rendered pill geometry with elastic hover pop-up applied.
    pub fn current_pill(&self) -> PillGeometry {
        let base = self.pill_spring.current();
        let pop = self.hover_pop_spring.value;
        if pop.abs() < 0.001 || !matches!(self.state, IslandState::Compact | IslandState::Orb) {
            return base;
        }
        let (dw, dh, dy) = match self.state {
            IslandState::Compact => (16.0 * pop, 5.0 * pop, 1.5 * pop),
            IslandState::Orb => (7.0 * pop, 7.0 * pop, 1.0 * pop),
            IslandState::Expanded | IslandState::Toast => (0.0, 0.0, 0.0),
        };
        let w = (base.rect.w + dw).max(12.0);
        let h = (base.rect.h + dh).max(12.0);
        let r = (base.radius + dh * 0.5).clamp(0.0, w.min(h) * 0.5);
        PillGeometry {
            rect: RectF::new(
                base.rect.center_x() - w * 0.5,
                base.rect.center_y() - h * 0.5 + dy,
                w,
                h,
            ),
            radius: r,
        }
    }

    /// Exact `StageMode` required for the current state and pill spring.
    pub fn required_stage_mode(&self) -> StageMode {
        if matches!(self.state, IslandState::Expanded | IslandState::Toast) {
            return StageMode::FullStage;
        }
        if !self.pill_spring.is_settled() {
            return StageMode::FullStage;
        }
        match self.state {
            IslandState::Compact if self.media.has_media => StageMode::TightCompactMedia,
            IslandState::Compact => StageMode::TightCompact,
            IslandState::Orb => StageMode::TightOrb,
            IslandState::Expanded | IslandState::Toast => StageMode::FullStage,
        }
    }

    pub fn is_settled(&self) -> bool {
        self.pill_spring.is_settled()
            && self.hover_spring.is_settled(0.004, 0.02)
            && self.hover_pop_spring.is_settled(0.004, 0.02)
            && self.state != IslandState::Toast
            && self.drop_burst_progress <= 0.0
    }

    pub fn needs_animation_timer(&self) -> bool {
        !self.pill_spring.is_settled()
            || !self.hover_spring.is_settled(0.004, 0.02)
            || !self.hover_pop_spring.is_settled(0.004, 0.02)
            || self.state == IslandState::Toast
            || self.drop_burst_progress > 0.0
    }

    pub fn wants_max_stage(&self) -> bool {
        self.required_stage_mode() == StageMode::FullStage
    }

    pub fn sync_stage_size(&mut self, new_w: f32, new_h: f32) {
        if (new_w - self.stage_w_dip).abs() < 0.01 && (new_h - self.stage_h_dip).abs() < 0.01 {
            return;
        }
        let old_w = self.stage_w_dip;
        self.stage_w_dip = new_w;
        self.stage_h_dip = new_h;
        self.pill_spring.rebase_center_x(old_w, new_w);
        if let Some((cx, cy)) = self.cursor_dip {
            self.cursor_dip = Some((cx + (new_w - old_w) * 0.5, cy));
        }
        let target = compute_target_pill_with_compact_w(
            self.state,
            self.media.has_media,
            self.compact_media_w_dip,
            new_w,
            SHADOW_MARGIN,
            0.0,
        );
        self.pill_spring.set_target(target);
    }

    pub fn snap_to_state(&mut self, next: IslandState) {
        self.state = next;
        if next != IslandState::Toast {
            self.toast = None;
        }
        let mode = match next {
            IslandState::Expanded | IslandState::Toast => StageMode::FullStage,
            IslandState::Compact if self.media.has_media => StageMode::TightCompactMedia,
            IslandState::Compact => StageMode::TightCompact,
            IslandState::Orb => StageMode::TightOrb,
        };
        let (sw, sh) = stage_size_for_mode(mode);
        self.stage_w_dip = sw;
        self.stage_h_dip = sh;
        let target = compute_target_pill_with_compact_w(
            next,
            self.media.has_media,
            self.compact_media_w_dip,
            sw,
            SHADOW_MARGIN,
            0.0,
        );
        self.pill_spring.snap(target);
        self.hover_pop_spring.snap(0.0);
    }

    pub fn transition_to(&mut self, next: IslandState) {
        if next != IslandState::Toast {
            self.toast = None;
        }
        let params = match next {
            IslandState::Expanded => SPRING_EXPAND,
            IslandState::Orb => SPRING_ORB,
            IslandState::Toast => SPRING_TOAST,
            IslandState::Compact => SPRING_COLLAPSE,
        };
        self.active_spring = params;
        self.state = next;

        if matches!(next, IslandState::Expanded | IslandState::Toast) {
            let (mw, mh) = stage_size_for_mode(StageMode::FullStage);
            self.sync_stage_size(mw, mh);
            self.hover_pop_spring.set_target(0.0);
        }
        if next != IslandState::Expanded {
            self.hovered_action = None;
        }
        let target = compute_target_pill_with_compact_w(
            next,
            self.media.has_media,
            self.compact_media_w_dip,
            self.stage_w_dip,
            SHADOW_MARGIN,
            0.0,
        );
        self.pill_spring.set_target(target);
    }

    pub fn set_hovered(&mut self, hovered: bool) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        let target = if hovered { 1.0 } else { 0.0 };
        self.hover_spring.set_target(target);
        if matches!(self.state, IslandState::Compact | IslandState::Orb) {
            self.hover_pop_spring.set_target(target);
        } else {
            self.hover_pop_spring.set_target(0.0);
        }
        if !hovered {
            self.cursor_dip = None;
            self.hovered_action = None;
        }
    }

    pub fn trigger_toast(
        &mut self,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        duration_sec: f32,
    ) {
        if self.state != IslandState::Toast {
            self.return_state = self.state;
        }
        self.toast = Some(ToastData::new(title, subtitle, duration_sec));
        self.transition_to(IslandState::Toast);
    }

    /// Handles UI-only expanded actions; platform-backed actions are dispatched by `ailand-platform`.
    pub fn handle_expanded_action(&mut self, action: ExpandedAction) {
        match action {
            ExpandedAction::SelectTab(tab) => {
                if self.active_tab != tab {
                    self.active_tab = tab;
                    self.hovered_action = None;
                }
            }
            ExpandedAction::SetTheme(theme) => self.theme = theme,
            ExpandedAction::EnterOrb => self.transition_to(IslandState::Orb),
            ExpandedAction::DemoToast => self.trigger_toast(
                "Ailand Native • Rust",
                "Live Glass + SMTC nativo activo",
                3.0,
            ),
            ExpandedAction::Collapse => self.transition_to(IslandState::Compact),
            _ => {}
        }
    }

    pub fn step(&mut self, dt_sec: f32) -> bool {
        let clamped_dt = dt_sec.clamp(0.0, 0.033);
        let pill_active = self.pill_spring.step(clamped_dt, self.active_spring);

        self.hover_spring.step(clamped_dt, SPRING_HOVER);
        let hover_active = !self.hover_spring.settle_if_close(0.004, 0.02);

        self.hover_pop_spring.step(clamped_dt, SPRING_HOVER_POP);
        let pop_active = !self.hover_pop_spring.settle_if_close(0.004, 0.02);

        let mut toast_active = false;
        if self.state == IslandState::Toast {
            if let Some(toast) = self.toast.as_mut() {
                toast.remaining_sec -= clamped_dt;
                if toast.remaining_sec <= 0.0 {
                    let back = self.return_state;
                    self.transition_to(back);
                    return true;
                }
                toast_active = true;
            } else {
                let back = self.return_state;
                self.transition_to(back);
                return true;
            }
        }

        let mut burst_active = false;
        if self.drop_burst_progress > 0.0 {
            self.drop_burst_progress += clamped_dt / 0.48;
            if self.drop_burst_progress >= 1.0 {
                self.drop_burst_progress = 0.0;
                self.drop_burst_origin_dip = None;
            } else {
                burst_active = true;
            }
        }

        pill_active || hover_active || pop_active || toast_active || burst_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        compute_stage_bounds, compute_target_pill, hit_test_expanded, rounded_rect_contains,
        ExpandedButtons, ScreenRect, COMPACT_H, COMPACT_MEDIA_W, COMPACT_W, EXPANDED_H, EXPANDED_W,
        HOVER_POP_H, HOVER_POP_W, ORB_SIZE, OVERSHOOT_PAD,
    };

    #[test]
    fn spring_converges_and_settles() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);
        for _ in 0..240 {
            s.step(1.0 / 60.0, SPRING_EXPAND);
        }
        assert!(s.is_settled(0.2, 0.5), "spring did not settle: {s:?}");
        assert!((s.value - 100.0).abs() < 0.2);
    }

    #[test]
    fn rounded_rect_hit_test_rejects_corners() {
        let r = RectF::new(10.0, 10.0, 100.0, 40.0);
        assert!(rounded_rect_contains(r, 20.0, 60.0, 30.0));
        assert!(!rounded_rect_contains(r, 20.0, 11.0, 11.0));
        assert!(!rounded_rect_contains(r, 20.0, 5.0, 30.0));
    }

    #[test]
    fn stage_shrinks_when_settled_compact_and_expands_for_hub() {
        let screen = ScreenRect {
            left: 0,
            top: 0,
            width: 2560,
            height: 1440,
        };
        let (cx, _cy, cw, ch) = compute_stage_bounds(IslandState::Compact, true, screen, 1.0, 0.0);
        let (ex, _ey, ew, eh) =
            compute_stage_bounds(IslandState::Expanded, true, screen, 1.0, 0.0);
        assert!(cw < ew);
        assert!(ch < eh);
        assert_eq!(cw as f32, COMPACT_W + HOVER_POP_W + SHADOW_MARGIN * 2.0);
        assert_eq!(ch as f32, COMPACT_H + HOVER_POP_H + SHADOW_MARGIN * 2.0);
        assert_eq!(
            ew as f32,
            EXPANDED_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0
        );
        assert_eq!(
            eh as f32,
            EXPANDED_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0
        );
        assert_eq!(cx + cw / 2, 1280);
        assert_eq!(ex + ew / 2, 1280);
    }

    #[test]
    fn hovering_compact_then_expanding_always_requests_full_stage() {
        let mut model = IslandModel::new();
        assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
        model.set_hovered(true);
        model.step(1.0 / 60.0);
        assert!(model.hover_pop_spring.value > 0.0);
        assert_eq!(model.required_stage_mode(), StageMode::TightCompact);

        model.transition_to(IslandState::Expanded);
        assert_eq!(model.required_stage_mode(), StageMode::FullStage);
        assert!(model.wants_max_stage());
    }

    #[test]
    fn expand_overshoot_fits_inside_full_stage() {
        let mut model = IslandModel::new();
        model.transition_to(IslandState::Expanded);
        let (sw, sh) = stage_size_for_mode(StageMode::FullStage);
        let mut max_w = 0.0f32;
        let mut max_h = 0.0f32;
        while model.step(1.0 / 60.0) {
            let r = model.current_pill().rect;
            max_w = max_w.max(r.w);
            max_h = max_h.max(r.h);
            assert!(r.x >= 0.0 && r.right() <= sw, "horizontal clip: {r:?} in {sw}");
            assert!(r.y >= 0.0 && r.bottom() <= sh, "vertical clip: {r:?} in {sh}");
        }
        assert!(max_w > EXPANDED_W);
        assert!(max_h > EXPANDED_H);
    }

    #[test]
    fn media_widens_compact_pill_and_enables_media_buttons() {
        let mut model = IslandModel::new();
        let snap = MediaSnapshot {
            has_media: true,
            is_playing: true,
            title: "15 Step".into(),
            artist: "Radiohead".into(),
            ..Default::default()
        };
        model.apply_media_snapshot(snap);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - COMPACT_MEDIA_W).abs() < 0.5);
        assert_eq!(model.required_stage_mode(), StageMode::TightCompactMedia);

        let (sw, _) = stage_size_for_mode(StageMode::FullStage);
        let pill = compute_target_pill(IslandState::Expanded, sw, SHADOW_MARGIN).rect;
        let btns = ExpandedButtons::for_pill(pill);
        assert_eq!(
            hit_test_expanded(pill, true, btns.media_play.center_x(), btns.media_play.center_y()),
            Some(ExpandedAction::MediaPlayPause)
        );
        assert_eq!(
            hit_test_expanded(pill, false, btns.media_play.center_x(), btns.media_play.center_y()),
            None
        );
    }

    #[test]
    fn full_state_cycle_and_toast_expiry() {
        let mut model = IslandModel::new();
        model.transition_to(IslandState::Expanded);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - EXPANDED_W).abs() < 0.5);

        model.transition_to(IslandState::Orb);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - ORB_SIZE).abs() < 0.5);

        model.trigger_toast("Hi", "Test", 1.0);
        for _ in 0..200 {
            if !model.step(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(model.state, IslandState::Orb);
        assert!(model.toast.is_none());
    }

    #[test]
    fn compact_media_width_clamps_and_buckets() {
        use crate::layout::{compute_compact_media_width, COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W};
        assert_eq!(compute_compact_media_width(0.0), COMPACT_MEDIA_MIN_W);
        assert_eq!(compute_compact_media_width(40.0), COMPACT_MEDIA_MIN_W);
        let mid = compute_compact_media_width(221.0);
        assert_eq!(mid, 324.0); // 221 + 100 = 321 -> ceil to 4px bucket = 324
        assert_eq!(compute_compact_media_width(900.0), COMPACT_MEDIA_MAX_W);
    }

    #[test]
    fn lyric_glide_and_collapse_preserve_dynamic_width() {
        let mut model = IslandModel::new();
        model.apply_media_snapshot(MediaSnapshot {
            has_media: true,
            is_playing: true,
            title: "All I Need".into(),
            artist: "Radiohead".into(),
            ..Default::default()
        });
        while model.step(1.0 / 60.0) {}

        // Dynamic lyric resize while compact glides smoothly to the verse width.
        model.set_compact_media_width(412.0);
        assert_eq!(model.active_spring, SPRING_LYRIC_GLIDE);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - 412.0).abs() < 0.5);

        // Expand then collapse; a lyric change mid-collapse must NOT override SPRING_COLLAPSE.
        model.transition_to(IslandState::Expanded);
        while model.step(1.0 / 60.0) {}
        model.transition_to(IslandState::Compact);
        model.step(1.0 / 60.0);
        assert_eq!(model.active_spring, SPRING_COLLAPSE);
        model.set_compact_media_width(380.0);
        assert_eq!(model.active_spring, SPRING_COLLAPSE);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - 380.0).abs() < 0.5);
    }
}
