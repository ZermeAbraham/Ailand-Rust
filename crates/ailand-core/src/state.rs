//! Pure state machine coordinating island modes, elastic springs, toasts, and telemetry.

use crate::layout::{
    compute_target_pill, compute_target_pill_in_mode, stage_size_for_mode, ExpandedAction,
    PillGeometry, RectF, StageMode, SHADOW_MARGIN,
};
use crate::motion::{
    Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER,
    SPRING_HOVER_POP, SPRING_ORB, SPRING_TOAST,
};
use crate::theme::ThemeId;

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
    pub stage_w_dip: f32,
    pub stage_h_dip: f32,
    pub clock_text: String,
    pub private_mb: f32,
    pub ws_mb: f32,
    pub backdrop_mode: &'static str,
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
        let initial_pill = compute_target_pill(IslandState::Compact, stage_w_dip, SHADOW_MARGIN);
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
            stage_w_dip,
            stage_h_dip,
            clock_text: String::from("00:00"),
            private_mb: 0.0,
            ws_mb: 0.0,
            backdrop_mode: "Initializing",
            active_spring: SPRING_COLLAPSE,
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
    }

    pub fn needs_animation_timer(&self) -> bool {
        !self.pill_spring.is_settled()
            || !self.hover_spring.is_settled(0.004, 0.02)
            || !self.hover_pop_spring.is_settled(0.004, 0.02)
            || self.state == IslandState::Toast
    }

    /// Returns whether the stage HWND should currently be expanded to full size.
    pub fn wants_max_stage(&self) -> bool {
        self.required_stage_mode() == StageMode::FullStage
    }

    /// Updates the logical stage size while preserving the animated pill's visual center.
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
        let target = compute_target_pill(self.state, new_w, SHADOW_MARGIN);
        self.pill_spring.set_target(target);
    }

    /// Immediately snaps the pill geometry to the target state (used for `--start-expanded`).
    pub fn snap_to_state(&mut self, next: IslandState) {
        self.state = next;
        if next != IslandState::Toast {
            self.toast = None;
        }
        let mode = match next {
            IslandState::Expanded | IslandState::Toast => StageMode::FullStage,
            IslandState::Compact => StageMode::TightCompact,
            IslandState::Orb => StageMode::TightOrb,
        };
        let (sw, sh) = stage_size_for_mode(mode);
        self.stage_w_dip = sw;
        self.stage_h_dip = sh;
        let target = compute_target_pill_in_mode(next, sw, SHADOW_MARGIN, 0.0);
        self.pill_spring.snap(target);
        self.hover_pop_spring.snap(0.0);
    }

    /// Transitions to a new state and automatically requests FullStage when needed.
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
        let target = compute_target_pill(next, self.stage_w_dip, SHADOW_MARGIN);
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

    pub fn handle_expanded_action(&mut self, action: ExpandedAction) {
        match action {
            ExpandedAction::SetTheme(theme) => {
                self.theme = theme;
            }
            ExpandedAction::EnterOrb => {
                self.transition_to(IslandState::Orb);
            }
            ExpandedAction::DemoToast => {
                self.trigger_toast(
                    "Ailand Native • Rust",
                    "Liquid Glass + DirectComposition activo",
                    3.0,
                );
            }
            ExpandedAction::Collapse => {
                self.transition_to(IslandState::Compact);
            }
        }
    }

    /// Advances springs and active toast countdown. Returns `true` if another frame is needed.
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

        pill_active || hover_active || pop_active || toast_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        compute_stage_bounds, hit_test_expanded, rounded_rect_contains, ExpandedButtons,
        ScreenRect, COMPACT_H, COMPACT_W, EXPANDED_H, EXPANDED_W, HOVER_POP_H, HOVER_POP_W,
        ORB_SIZE, OVERSHOOT_PAD,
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
        // Hover bounce stays inside TightCompact while still in Compact.
        assert_eq!(model.required_stage_mode(), StageMode::TightCompact);

        // Expanding while hovered MUST always request FullStage (regression test for clipping bug).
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
        assert!(max_w > EXPANDED_W, "expected elastic overshoot width > {EXPANDED_W}, got {max_w}");
        assert!(max_h > EXPANDED_H, "expected elastic overshoot height > {EXPANDED_H}, got {max_h}");
    }

    #[test]
    fn expanded_buttons_hit_test_matches_all_controls() {
        let (sw, _) = stage_size_for_mode(StageMode::FullStage);
        let pill = compute_target_pill(IslandState::Expanded, sw, SHADOW_MARGIN).rect;
        let btns = ExpandedButtons::for_pill(pill);
        for (id, rect) in btns.theme_chips {
            assert_eq!(
                hit_test_expanded(pill, rect.center_x(), rect.center_y()),
                Some(ExpandedAction::SetTheme(id))
            );
        }
        assert_eq!(
            hit_test_expanded(pill, btns.orb_btn.center_x(), btns.orb_btn.center_y()),
            Some(ExpandedAction::EnterOrb)
        );
        assert_eq!(
            hit_test_expanded(pill, btns.toast_btn.center_x(), btns.toast_btn.center_y()),
            Some(ExpandedAction::DemoToast)
        );
        assert_eq!(
            hit_test_expanded(
                pill,
                btns.collapse_btn.center_x(),
                btns.collapse_btn.center_y()
            ),
            Some(ExpandedAction::Collapse)
        );
    }

    #[test]
    fn full_state_cycle_and_toast_expiry() {
        let mut model = IslandModel::new();
        assert_eq!(model.state, IslandState::Compact);
        assert!(model.is_settled());

        model.transition_to(IslandState::Expanded);
        assert!(model.wants_max_stage());
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - EXPANDED_W).abs() < 0.5);

        model.transition_to(IslandState::Orb);
        while model.step(1.0 / 60.0) {}
        assert!((model.current_pill().rect.w - ORB_SIZE).abs() < 0.5);

        model.trigger_toast("Hi", "Test", 1.0);
        assert_eq!(model.state, IslandState::Toast);
        for _ in 0..200 {
            if !model.step(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(model.state, IslandState::Orb);
        assert!(model.toast.is_none());
    }

    #[test]
    fn theme_cycle_wraps_cleanly() {
        assert_eq!(ThemeId::LiquidGlass.next(), ThemeId::AlbumAura);
        assert_eq!(ThemeId::AlbumAura.next(), ThemeId::OledPure);
        assert_eq!(ThemeId::OledPure.next(), ThemeId::LiquidGlass);
    }
}
