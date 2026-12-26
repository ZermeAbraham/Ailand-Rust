//! Pure state machine coordinating island modes, springs, toasts, and telemetry.

use crate::layout::{
    compute_target_pill, max_stage_size_dip, stage_size_dip, ExpandedAction, PillGeometry,
    SHADOW_MARGIN,
};
use crate::motion::{
    Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER, SPRING_ORB,
    SPRING_TOAST,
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
    pub hover_spring: Spring1D,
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
        let (stage_w_dip, stage_h_dip) = stage_size_dip(IslandState::Compact, true);
        let initial_pill = compute_target_pill(IslandState::Compact, stage_w_dip, SHADOW_MARGIN);
        Self {
            state: IslandState::Compact,
            return_state: IslandState::Compact,
            theme: ThemeId::LiquidGlass,
            hovered: false,
            hover_spring: Spring1D::new(0.0),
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

    pub fn current_pill(&self) -> PillGeometry {
        self.pill_spring.current()
    }

    pub fn is_settled(&self) -> bool {
        self.pill_spring.is_settled()
            && self.hover_spring.is_settled(0.004, 0.02)
            && self.state != IslandState::Toast
    }

    pub fn needs_animation_timer(&self) -> bool {
        !self.pill_spring.is_settled()
            || !self.hover_spring.is_settled(0.004, 0.02)
            || self.state == IslandState::Toast
    }

    /// Returns whether the stage HWND should currently be expanded to max size.
    pub fn wants_max_stage(&self) -> bool {
        matches!(self.state, IslandState::Expanded | IslandState::Toast)
            || !self.pill_spring.is_settled()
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
        let target = compute_target_pill(self.state, new_w, SHADOW_MARGIN);
        self.pill_spring.set_target(target);
    }

    /// Transitions to a new state and automatically expands the stage if needed.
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
            let (mw, mh) = max_stage_size_dip();
            self.sync_stage_size(mw, mh);
        }
        let target = compute_target_pill(next, self.stage_w_dip, SHADOW_MARGIN);
        self.pill_spring.set_target(target);
    }

    pub fn set_hovered(&mut self, hovered: bool) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        self.hover_spring.set_target(if hovered { 1.0 } else { 0.0 });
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
                    "HostBackdropBlur + DirectComposition activo",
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

        pill_active || hover_active || toast_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        compute_stage_bounds, hit_test_expanded, rounded_rect_contains, ExpandedButtons, RectF,
        ScreenRect, COMPACT_H, COMPACT_W, EXPANDED_H, EXPANDED_W, ORB_SIZE,
    };

    #[test]
    fn spring_converges_and_settles() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);
        for _ in 0..180 {
            s.step(1.0 / 60.0, SPRING_EXPAND);
        }
        assert!(s.is_settled(0.2, 0.5), "spring did not settle: {s:?}");
        assert!((s.value - 100.0).abs() < 0.2);
    }

    #[test]
    fn rounded_rect_hit_test_rejects_corners() {
        let r = RectF::new(10.0, 10.0, 100.0, 40.0);
        assert!(rounded_rect_contains(r, 20.0, 60.0, 30.0));
        // Outer corner square inside AABB but outside radius arc.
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
        assert_eq!(cw as f32, COMPACT_W + SHADOW_MARGIN * 2.0);
        assert_eq!(ch as f32, COMPACT_H + SHADOW_MARGIN * 2.0);
        assert_eq!(ew as f32, EXPANDED_W + SHADOW_MARGIN * 2.0);
        assert_eq!(eh as f32, EXPANDED_H + SHADOW_MARGIN * 2.0);
        assert_eq!(cx + cw / 2, 1280);
        assert_eq!(ex + ew / 2, 1280);
    }

    #[test]
    fn expanded_buttons_hit_test_matches_all_controls() {
        let pill = compute_target_pill(IslandState::Expanded, 508.0, SHADOW_MARGIN).rect;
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
        for _ in 0..160 {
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
