//! State transitions, StageMode requirements, hover/pop geometry, toasts, and spring stepping.

use crate::app_launch::{AppLaunchData, AppLaunchSpec};
use crate::layout::{
    hover_pop_delta, stage_size_for_mode, ExpandedAction, PillGeometry, RectF, StageMode,
    COMPACT_MEDIA_H, COMPACT_MEDIA_MAX_W, COMPACT_W, EXPANDED_H, EXPANDED_W, QUICK_ASK_H,
    QUICK_ASK_W,
};
use crate::motion::{
    ClipSpringSpec, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_GAMEBAR, SPRING_HOVER, SPRING_HOVER_POP,
    SPRING_PEEK, SPRING_TOAST,
};
use crate::theme::{ColorRgba, ThemeId};

use super::{
    FerroPhase, IslandModel, IslandState, ToastData, ToastKind, FERRO_BREAK_DIST, SPRING_FERRO,
    SPRING_FERRO_RETRACT,
};

impl IslandModel {
    /// Returns the rendered pill geometry with elastic hover pop-up, OLED burn-in shift,
    /// or the 4-phase AppLaunch curve (single source of truth for clip, paint, and hit-test).
    pub fn current_pill(&self) -> PillGeometry {
        let mut geom = if self.state == IslandState::AppLaunch {
            if let Some(ref launch) = self.app_launch {
                let f = launch.frame();
                PillGeometry {
                    rect: f.rect,
                    radius: f.radius,
                }
            } else {
                self.pill_spring.current()
            }
        } else {
            let base = self.pill_spring.current();
            let pop = self.hover_pop_spring.value;
            if pop.abs() < 0.001 || !matches!(self.state, IslandState::Compact | IslandState::Peek) {
                base
            } else {
                let (dw, dh, dy) = hover_pop_delta(self.state, pop);
                let w = (base.rect.w + dw).max(12.0);
                let h = (base.rect.h + dh).max(4.0);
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
        };
        if self.theme == ThemeId::OledPure && self.settings.oled_care {
            let (ox, raw_oy) = self.oled_shift_dip;
            let oy = if self.state == IslandState::Peek {
                raw_oy.max(0.0)
            } else {
                raw_oy
            };
            geom.rect.x += ox;
            geom.rect.y = (geom.rect.y + oy).max(0.0);
        }
        geom
    }

    /// Exact `StageMode` required for the current state and pill spring.
    pub fn required_stage_mode(&self) -> StageMode {
        if self.state == IslandState::GameBar {
            return StageMode::GameBarStage;
        }
        if self.state == IslandState::QuickAsk {
            return StageMode::QuickAskStage;
        }
        if self.state == IslandState::AppLaunch {
            return match self.return_state {
                IslandState::GameBar => StageMode::GameBarStage,
                IslandState::QuickAsk => StageMode::QuickAskStage,
                _ => StageMode::FullStage,
            };
        }
        if !self.pill_spring.is_settled()
            || (self.state == IslandState::Peek
                && (matches!(self.ferro.phase, FerroPhase::Retracting)
                    || self.ferro.pill_op.value > 0.02))
        {
            if self.pill_spring.w.value > QUICK_ASK_W + 40.0
                || self.pill_spring.h.value > QUICK_ASK_H + 30.0
            {
                return StageMode::GameBarStage;
            }
            if self.pill_spring.w.value > EXPANDED_W + 40.0
                || self.pill_spring.h.value > EXPANDED_H + 30.0
            {
                return StageMode::QuickAskStage;
            }
            if matches!(self.state, IslandState::Compact | IslandState::Peek)
                && self.pill_spring.h.value <= COMPACT_MEDIA_H + 14.0
                && self.pill_spring.w.value <= COMPACT_MEDIA_MAX_W
            {
                return if self.media.has_media || self.pill_spring.w.value > COMPACT_W + 60.0 {
                    StageMode::TightCompactMedia
                } else {
                    StageMode::TightCompact
                };
            }
            return StageMode::FullStage;
        }
        match self.state {
            IslandState::Peek => StageMode::TightPeek,
            IslandState::Compact if self.live_activity.is_some() || self.express_timer.is_some() => {
                StageMode::TightCompact
            }
            IslandState::Compact if self.media.has_media => StageMode::TightCompactMedia,
            IslandState::Compact => StageMode::TightCompact,
            IslandState::Expanded | IslandState::Onboarding | IslandState::Toast | IslandState::AppLaunch => {
                StageMode::FullStage
            }
            IslandState::QuickAsk => StageMode::QuickAskStage,
            IslandState::GameBar => StageMode::GameBarStage,
        }
    }

    pub fn is_settled(&self) -> bool {
        self.pill_spring.is_settled()
            && self.hover_spring.is_settled(0.004, 0.02)
            && self.hover_pop_spring.is_settled(0.004, 0.02)
            && self.ferro.is_settled()
            && self.lyric_fade >= 0.999
            && self.live_pulse <= 0.005
            && !self.live_level_needs_step()
            && !matches!(self.state, IslandState::Toast | IslandState::AppLaunch)
            && self.drop_burst_progress <= 0.0
            && (self.state != IslandState::GameBar
                || (self.gamebar.carousel_spring.is_settled(0.002, 0.008)
                    && self.gamebar.focus_pop_spring.is_settled(0.003, 0.01)))
    }

    pub fn needs_animation_timer(&self) -> bool {
        !self.is_settled()
    }

    /// Returns `true` when organic Direct2D deformations (ferrofluid, pinch-off, meniscus,
    /// WASAPI reactive waves, drag overlay, or AppLaunch curve) require per-frame D2D painting.
    pub fn has_organic_d2d_motion(&self) -> bool {
        self.state == IslandState::Peek
            || self.state == IslandState::AppLaunch
            || self.ferro.has_visual_effect()
            || (self.media.has_media && self.media.is_playing && self.effective_audio_waves())
            || self.drag_active
            || self.drop_burst_progress > 0.0
    }

    /// Returns `true` when standard capsule transitions can delegate the backdrop rounded-rect
    /// clip animation directly to `Windows.UI.Composition` via `SpringScalarNaturalMotionAnimation`.
    pub fn should_use_composition_spring_morph(&self) -> bool {
        !self.is_eco_mode()
            && !self.is_reduced_motion()
            && self.effective_uses_backdrop_blur()
            && !self.has_organic_d2d_motion()
            && !self.pill_spring.is_settled()
            && (self.state != IslandState::Compact || self.hover_pop_spring.is_settled(0.01, 0.05))
            && self.effective_pill_spring().zeta() <= 1.0001
    }

    /// Builds the physical-motion descriptor matching the current CPU analytical spring state.
    pub fn clip_spring_spec(&self) -> ClipSpringSpec {
        let cur = self.current_pill();
        let mut target = self.pill_spring.target_geometry();
        if self.theme == ThemeId::OledPure && self.settings.oled_care {
            let (ox, raw_oy) = self.oled_shift_dip;
            let oy = if self.state == IslandState::Peek {
                raw_oy.max(0.0)
            } else {
                raw_oy
            };
            target.rect.x += ox;
            target.rect.y = (target.rect.y + oy).max(0.0);
        }
        let (vel_x, vel_y, vel_w, vel_h, vel_r) = self.pill_spring.top_left_velocities();
        ClipSpringSpec {
            current_rect: cur.rect,
            current_radius: cur.radius,
            vel_x,
            vel_y,
            vel_w,
            vel_h,
            vel_r,
            target_rect: target.rect,
            target_radius: target.radius,
            params: self.effective_pill_spring(),
        }
    }

    /// Exact analytical upper bound (seconds) until all active springs and linear fades settle.
    pub fn remaining_settle_sec(&self) -> f32 {
        if self.is_settled() {
            return 0.0;
        }
        if self.is_reduced_motion() {
            let mut rem = 0.0f32;
            if self.state == IslandState::Toast {
                if let Some(ref toast) = self.toast {
                    rem = rem.max(toast.remaining_sec.max(0.0));
                }
            } else if self.state == IslandState::AppLaunch {
                if let Some(ref launch) = self.app_launch {
                    rem = rem.max((launch.total_sec - launch.elapsed_sec).max(0.0));
                }
            }
            if self.drop_burst_progress > 0.0 {
                rem = rem.max((1.0 - self.drop_burst_progress).max(0.0) * 0.48);
            }
            if self.lyric_fade < 0.999 {
                rem = rem.max((1.0 - self.lyric_fade).max(0.0) * 0.16);
            }
            if self.live_pulse > 0.005 {
                rem = rem.max(self.live_pulse / 3.8);
            }
            return rem;
        }

        let eco = self.is_eco_mode();
        let pill_p = self.effective_pill_spring();
        let hover_p = if eco { SPRING_HOVER.eco_softened() } else { SPRING_HOVER };
        let pop_p = if eco { SPRING_HOVER_POP.eco_softened() } else { SPRING_HOVER_POP };

        let mut rem = self.pill_spring.settle_time(pill_p);
        rem = rem.max(self.hover_spring.settle_time(hover_p, 0.004, 0.02));
        rem = rem.max(self.hover_pop_spring.settle_time(pop_p, 0.004, 0.02));
        rem = rem.max(
            self.ferro
                .droop
                .settle_time(super::ferrofluid::SPRING_FERRO_DROOP, 0.02, 0.08),
        );
        rem = rem.max(
            self.ferro
                .offset_x
                .settle_time(super::ferrofluid::SPRING_FERRO_OFFSET_X, 0.02, 0.08),
        );
        rem = rem.max(
            self.ferro
                .pill_op
                .settle_time(super::ferrofluid::SPRING_FERRO_OP, 0.01, 0.05),
        );
        rem = rem.max(
            self.ferro
                .remnant
                .settle_time(super::ferrofluid::SPRING_FERRO_REMNANT, 0.02, 0.08),
        );
        rem = rem.max(
            self.ferro
                .fil_vis
                .settle_time(super::ferrofluid::SPRING_FERRO_VIS, 0.02, 0.08),
        );
        if self.state == IslandState::GameBar {
            let car_p = if eco {
                crate::gaming::SPRING_CAROUSEL.eco_softened()
            } else {
                crate::gaming::SPRING_CAROUSEL
            };
            let foc_p = if eco {
                crate::gaming::SPRING_FOCUS_POP.eco_softened()
            } else {
                crate::gaming::SPRING_FOCUS_POP
            };
            rem = rem.max(self.gamebar.carousel_spring.settle_time(car_p, 0.002, 0.008));
            rem = rem.max(self.gamebar.focus_pop_spring.settle_time(foc_p, 0.003, 0.01));
        }
        if self.state == IslandState::Toast {
            if let Some(ref toast) = self.toast {
                rem = rem.max(toast.remaining_sec.max(0.0));
            }
        } else if self.state == IslandState::AppLaunch {
            if let Some(ref launch) = self.app_launch {
                rem = rem.max((launch.total_sec - launch.elapsed_sec).max(0.0));
            }
        }
        if self.drop_burst_progress > 0.0 {
            rem = rem.max((1.0 - self.drop_burst_progress).max(0.0) * 0.48);
        }
        if self.lyric_fade < 0.999 {
            rem = rem.max((1.0 - self.lyric_fade).max(0.0) * 0.16);
        }
        if self.live_pulse > 0.005 {
            rem = rem.max(self.live_pulse / 3.8);
        }
        rem
    }

    pub fn wants_max_stage(&self) -> bool {
        matches!(
            self.required_stage_mode(),
            StageMode::FullStage | StageMode::QuickAskStage | StageMode::GameBarStage
        )
    }

    pub fn sync_stage_size(&mut self, new_w: f32, new_h: f32) {
        if (new_w - self.stage_w_dip).abs() < 0.01 && (new_h - self.stage_h_dip).abs() < 0.01 {
            return;
        }
        let old_w = self.stage_w_dip;
        let dx = (new_w - old_w) * 0.5;
        self.stage_w_dip = new_w;
        self.stage_h_dip = new_h;
        self.pill_spring.rebase_center_x(old_w, new_w);
        if let Some(ref mut launch) = self.app_launch {
            launch.start_rect.x += dx;
            launch.end_rect.x += dx;
        }
        if let Some((cx, cy)) = self.cursor_dip {
            self.cursor_dip = Some((cx + dx, cy));
        }
        let target = self.target_pill_for(self.state);
        self.pill_spring.set_target(target);
    }

    pub fn snap_to_state(&mut self, next: IslandState) {
        self.state = next;
        if next != IslandState::Toast {
            self.toast = None;
            self.osd = None;
        }
        if next != IslandState::AppLaunch {
            self.app_launch = None;
        }
        let mode = match next {
            IslandState::GameBar => StageMode::GameBarStage,
            IslandState::QuickAsk => StageMode::QuickAskStage,
            IslandState::Expanded | IslandState::Onboarding | IslandState::Toast | IslandState::AppLaunch => {
                StageMode::FullStage
            }
            IslandState::Peek => StageMode::TightPeek,
            IslandState::Compact if self.media.has_media => StageMode::TightCompactMedia,
            IslandState::Compact => StageMode::TightCompact,
        };
        let (sw, sh) = stage_size_for_mode(mode);
        self.stage_w_dip = sw;
        self.stage_h_dip = sh;
        let target = self.target_pill_for(next);
        self.pill_spring.snap(target);
        self.hover_pop_spring.snap(0.0);
        if next == IslandState::Peek {
            self.ferro.snap_idle();
        } else {
            self.ferro.snap_floating();
        }
    }

    pub fn transition_to(&mut self, next: IslandState) {
        let prev = self.state;
        if next != IslandState::Toast {
            self.toast = None;
            self.osd = None;
        }
        if next != IslandState::AppLaunch {
            self.app_launch = None;
        }
        let params = if prev == IslandState::Peek && next == IslandState::Compact {
            self.ferro.begin_drop();
            let cx = self.stage_w_dip * 0.5 + self.ferro.offset_x.value;
            let seed = PillGeometry {
                rect: RectF::new((cx - 31.0).max(0.0), 0.0, 62.0, 20.0),
                radius: 10.0,
            };
            self.pill_spring.snap(seed);
            SPRING_FERRO
        } else if next == IslandState::Peek {
            self.ferro.begin_retract();
            SPRING_FERRO_RETRACT
        } else {
            self.ferro.snap_floating();
            match next {
                IslandState::Expanded | IslandState::Onboarding | IslandState::QuickAsk => SPRING_EXPAND,
                IslandState::GameBar => SPRING_GAMEBAR,
                IslandState::Peek => SPRING_PEEK,
                IslandState::Toast | IslandState::AppLaunch => SPRING_TOAST,
                IslandState::Compact => SPRING_COLLAPSE,
            }
        };
        self.active_spring = params;
        self.state = next;

        if next == IslandState::GameBar {
            let (gw, gh) = stage_size_for_mode(StageMode::GameBarStage);
            self.sync_stage_size(gw, gh);
            self.hover_pop_spring.set_target(0.0);
        } else if next == IslandState::QuickAsk {
            let (qw, qh) = stage_size_for_mode(StageMode::QuickAskStage);
            self.sync_stage_size(qw, qh);
            self.hover_pop_spring.set_target(0.0);
        } else if matches!(
            next,
            IslandState::Expanded | IslandState::Onboarding | IslandState::Toast | IslandState::AppLaunch
        ) {
            let (mw, mh) = stage_size_for_mode(StageMode::FullStage);
            self.sync_stage_size(mw, mh);
            self.hover_pop_spring.set_target(0.0);
        }
        if next != IslandState::Expanded {
            self.hovered_action = None;
        }
        let target = self.target_pill_for(next);
        if self.is_reduced_motion() {
            self.pill_spring.snap(target);
            self.hover_pop_spring.snap(0.0);
            if next == IslandState::Peek {
                self.ferro.snap_idle();
            } else {
                self.ferro.snap_floating();
            }
        } else {
            self.pill_spring.set_target(target);
        }
    }

    pub fn set_hovered(&mut self, hovered: bool) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        let target = if hovered { 1.0 } else { 0.0 };
        if self.is_reduced_motion() {
            self.hover_spring.snap(target);
            self.hover_pop_spring.snap(0.0);
        } else {
            self.hover_spring.set_target(target);
            if self.state == IslandState::Compact {
                self.hover_pop_spring.set_target(target);
            } else {
                self.hover_pop_spring.set_target(0.0);
            }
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
        self.trigger_toast_kind(title, subtitle, duration_sec, ToastKind::Info, None, None);
    }

    pub fn trigger_toast_kind(
        &mut self,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        duration_sec: f32,
        kind: ToastKind,
        accent: Option<ColorRgba>,
        action_path: Option<String>,
    ) {
        if !matches!(self.state, IslandState::Toast | IslandState::AppLaunch) {
            self.return_state = self.state;
        }
        self.app_launch = None;
        self.toast = Some(ToastData::with_kind(
            title,
            subtitle,
            duration_sec,
            kind,
            accent,
            action_path,
        ));
        self.transition_to(IslandState::Toast);
    }

    pub fn trigger_app_launch(&mut self, spec: AppLaunchSpec) {
        let prev_state = if !matches!(self.state, IslandState::Toast | IslandState::AppLaunch) {
            self.return_state = self.state;
            self.state
        } else {
            self.return_state
        };
        let start_geom = self.current_pill();
        self.toast = None;
        self.state = IslandState::AppLaunch;
        let stage_mode = match prev_state {
            IslandState::GameBar => StageMode::GameBarStage,
            IslandState::QuickAsk => StageMode::QuickAskStage,
            _ => StageMode::FullStage,
        };
        let (mw, mh) = stage_size_for_mode(stage_mode);
        let old_w = self.stage_w_dip;
        if (mw - old_w).abs() > 0.01 || (mh - self.stage_h_dip).abs() > 0.01 {
            self.stage_w_dip = mw;
            self.stage_h_dip = mh;
            if let Some((cx, cy)) = self.cursor_dip {
                self.cursor_dip = Some((cx + (mw - old_w) * 0.5, cy));
            }
        }
        let delta_x = (mw - old_w) * 0.5;
        let start_rect = RectF::new(
            start_geom.rect.x + delta_x,
            start_geom.rect.y,
            start_geom.rect.w,
            start_geom.rect.h,
        );
        let end_rect = self.target_pill_for(prev_state).rect;
        self.hover_pop_spring.snap(0.0);
        self.hovered_action = None;
        self.app_launch = Some(AppLaunchData::from_spec(spec, start_rect, end_rect));
    }

    /// Handles UI-only expanded actions; platform-backed actions are dispatched by `ailand-platform`.
    pub fn handle_expanded_action(&mut self, action: ExpandedAction) {
        if let ExpandedAction::SelectTab(tab) = action {
            if self.active_tab != tab {
                self.active_tab = tab;
                self.hovered_action = None;
            }
        }
    }

    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        let clamped_dt = dt_sec.min(0.033);
        let reduced = self.is_reduced_motion();
        let eco = self.is_eco_mode();
        let (pill_active, hover_active, pop_active, gamebar_active) = if reduced {
            let target = self.target_pill_for(self.state);
            self.pill_spring.snap(target);
            self.hover_spring.snap(if self.hovered { 1.0 } else { 0.0 });
            self.hover_pop_spring.snap(0.0);
            if self.state == IslandState::GameBar {
                self.gamebar.carousel_spring.snap(self.gamebar.carousel_spring.target);
                self.gamebar.focus_pop_spring.snap(1.0);
            }
            (false, false, false, false)
        } else {
            let pill_params = self.effective_pill_spring();
            let hover_params = if eco { SPRING_HOVER.eco_softened() } else { SPRING_HOVER };
            let pop_params = if eco { SPRING_HOVER_POP.eco_softened() } else { SPRING_HOVER_POP };
            // Keep analytical pill spring phase-locked with Composition even across brief hitches.
            let pill_dt = if self.has_organic_d2d_motion() {
                clamped_dt
            } else {
                dt_sec.min(0.25)
            };
            let pa = self.pill_spring.step_exact(pill_dt, pill_params);

            self.hover_spring.step(clamped_dt, hover_params);
            let ha = !self.hover_spring.settle_if_close(0.004, 0.02);

            self.hover_pop_spring.step(clamped_dt, pop_params);
            let poa = !self.hover_pop_spring.settle_if_close(0.004, 0.02);

            let ga = if self.state == IslandState::GameBar {
                self.gamebar.step_with_eco(clamped_dt, eco)
            } else {
                false
            };
            (pa, ha, poa, ga)
        };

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
        } else if self.state == IslandState::AppLaunch {
            if let Some(launch) = self.app_launch.as_mut() {
                launch.elapsed_sec += clamped_dt;
                if launch.elapsed_sec >= launch.total_sec {
                    let back = self.return_state;
                    self.app_launch = None;
                    self.transition_to(back);
                    self.pill_spring.snap(self.target_pill_for(back));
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

        let lyric_fade_active = if self.lyric_fade < 1.0 {
            self.lyric_fade = (self.lyric_fade + clamped_dt / 0.16).min(1.0);
            self.lyric_fade < 0.999
        } else {
            false
        };

        let osd_active = if self.state == IslandState::Toast {
            self.osd.as_mut().is_some_and(|o| o.step(clamped_dt))
        } else {
            false
        };

        let live_active = self.step_live_progress(clamped_dt);

        let pill_y = self.pill_spring.current().rect.y;
        let ferro_active = self.ferro.step(
            clamped_dt,
            pill_y,
            FERRO_BREAK_DIST,
            self.media.has_media && self.media.is_playing,
            self.media.aura_palette,
            self.effective_accent(),
        );

        pill_active || hover_active || pop_active || gamebar_active || toast_active || osd_active || live_active || burst_active || lyric_fade_active || ferro_active
    }

    fn live_target_ratio(&self) -> Option<f32> {
        if let Some(ref t) = self.express_timer {
            Some(t.progress())
        } else {
            self.live_activity
                .as_ref()
                .map(|a| a.progress_ratio().unwrap_or(0.35))
        }
    }

    fn live_level_needs_step(&self) -> bool {
        self.live_target_ratio()
            .is_some_and(|tgt| (tgt - self.live_display_level).abs() >= 0.003)
    }

    fn step_live_progress(&mut self, clamped_dt: f32) -> bool {
        let mut active = false;
        if self.live_pulse > 0.0 {
            self.live_pulse = (self.live_pulse - clamped_dt * 3.8).max(0.0);
            if self.live_pulse > 0.005 {
                active = true;
            } else {
                self.live_pulse = 0.0;
            }
        }
        if let Some(target) = self.live_target_ratio() {
            let delta = target - self.live_display_level;
            if delta.abs() < 0.003 {
                self.live_display_level = target;
            } else {
                let alpha = 1.0 - (-clamped_dt * 14.0).exp();
                self.live_display_level += delta * alpha;
                active = true;
            }
        } else {
            self.live_display_level = 0.0;
        }
        active
    }
}
