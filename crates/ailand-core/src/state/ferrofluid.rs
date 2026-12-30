//! Ferrofluid surface-tension, pinch-off, retraction physics and OLED filament color state.

use crate::motion::{Spring1D, SpringParams};
use crate::theme::ColorRgba;

/// Tunable parameters for the reactive OLED filament and ferrofluid Peek transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AilandReactiveConfig {
    pub filament_brightness: f32,
    pub music_reactivity: f32,
    pub gap_y_px: f32,
    pub dwell_time_ms: u64,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub hitbox_size: (f32, f32),
}

pub const AILAND_REACTIVE_CONFIG: AilandReactiveConfig = AilandReactiveConfig {
    filament_brightness: 1.05,
    music_reactivity: 1.20,
    gap_y_px: 12.0,
    dwell_time_ms: 100,
    spring_stiffness: 350.0,
    spring_damping: 25.0,
    hitbox_size: (108.0, 7.0),
};

pub const FERRO_BREAK_DIST: f32 = 10.0;
pub const FERRO_MAG_DIST: f32 = 11.2;

pub const SPRING_FERRO: SpringParams = SpringParams {
    stiffness: AILAND_REACTIVE_CONFIG.spring_stiffness,
    damping: AILAND_REACTIVE_CONFIG.spring_damping,
};
pub const SPRING_FERRO_RETRACT: SpringParams = SpringParams {
    stiffness: 300.0,
    damping: 28.0,
};
pub const SPRING_FERRO_DROOP: SpringParams = SpringParams {
    stiffness: 280.0,
    damping: 20.0,
};
pub const SPRING_FERRO_OFFSET_X: SpringParams = SpringParams {
    stiffness: 220.0,
    damping: 22.0,
};
pub const SPRING_FERRO_OP: SpringParams = SpringParams {
    stiffness: 280.0,
    damping: 25.0,
};
pub const SPRING_FERRO_REMNANT: SpringParams = SpringParams {
    stiffness: 460.0,
    damping: 22.0,
};
pub const SPRING_FERRO_VIS: SpringParams = SpringParams {
    stiffness: 240.0,
    damping: 22.0,
};

const CALM_C1: [f32; 3] = [186.0 / 255.0, 200.0 / 255.0, 224.0 / 255.0];
const CALM_C2: [f32; 3] = [216.0 / 255.0, 224.0 / 255.0, 238.0 / 255.0];
const CALM_CORE: [f32; 3] = [248.0 / 255.0, 250.0 / 255.0, 1.0];

/// Sub-phase of the top-edge OLED filament <-> floating pill ferrofluid transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FerroPhase {
    Idle,
    Tension,
    Dropping,
    #[default]
    Floating,
    Retracting,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FerrofluidState {
    pub phase: FerroPhase,
    pub droop: Spring1D,
    pub offset_x: Spring1D,
    pub pill_op: Spring1D,
    pub remnant: Spring1D,
    pub fil_vis: Spring1D,
    pub neck_attached: bool,
    pub color_c1: [f32; 3],
    pub color_c2: [f32; 3],
    pub color_core: [f32; 3],
}

impl Default for FerrofluidState {
    fn default() -> Self {
        Self::new_floating()
    }
}

impl FerrofluidState {
    pub const PROXIMITY_RADIUS_DIP: f32 = 85.0;

    pub fn new_floating() -> Self {
        Self {
            phase: FerroPhase::Floating,
            droop: Spring1D::new(0.0),
            offset_x: Spring1D::new(0.0),
            pill_op: Spring1D::new(1.0),
            remnant: Spring1D::new(0.0),
            fil_vis: Spring1D::new(0.0),
            neck_attached: false,
            color_c1: CALM_C1,
            color_c2: CALM_C2,
            color_core: CALM_CORE,
        }
    }

    pub fn snap_idle(&mut self) {
        self.phase = FerroPhase::Idle;
        self.droop.snap(0.0);
        self.offset_x.snap(0.0);
        self.pill_op.snap(0.0);
        self.remnant.snap(0.0);
        self.fil_vis.snap(1.0);
        self.neck_attached = true;
    }

    pub fn snap_floating(&mut self) {
        self.phase = FerroPhase::Floating;
        self.droop.snap(0.0);
        self.offset_x.snap(0.0);
        self.pill_op.snap(1.0);
        self.remnant.snap(0.0);
        self.fil_vis.snap(0.0);
        self.neck_attached = false;
    }

    pub fn update_magnetic_proximity(&mut self, dx: f32, dy: f32) {
        if self.phase != FerroPhase::Idle {
            return;
        }
        let dist = dx.hypot(dy.max(0.0));
        if dist < Self::PROXIMITY_RADIUS_DIP {
            let prox = (1.0 - dist / Self::PROXIMITY_RADIUS_DIP).clamp(0.0, 1.0);
            self.droop.set_target(prox * 3.6);
            self.offset_x.set_target((dx * 0.10).clamp(-8.0, 8.0));
        } else {
            self.clear_magnetic_proximity();
        }
    }

    pub fn clear_magnetic_proximity(&mut self) {
        if self.phase == FerroPhase::Idle {
            self.droop.set_target(0.0);
            self.offset_x.set_target(0.0);
        }
    }

    pub fn update_tension_offset(&mut self, dx: f32) {
        if self.phase == FerroPhase::Tension {
            self.offset_x.set_target((dx * 0.08).clamp(-6.0, 6.0));
        }
    }

    pub fn begin_tension(&mut self) {
        self.phase = FerroPhase::Tension;
        self.droop.set_target(6.5);
        self.pill_op.set_target(0.0);
        self.fil_vis.set_target(1.15);
        self.neck_attached = true;
    }

    pub fn cancel_tension(&mut self) {
        self.phase = FerroPhase::Idle;
        self.droop.set_target(0.0);
        self.offset_x.set_target(0.0);
        self.pill_op.set_target(0.0);
        self.fil_vis.set_target(1.0);
    }

    pub fn begin_drop(&mut self) {
        self.phase = FerroPhase::Dropping;
        self.neck_attached = true;
        self.droop.set_target(0.0);
        self.offset_x.set_target(0.0);
        self.pill_op.snap(0.0);
        self.pill_op.set_target(1.0);
        self.fil_vis.set_target(0.0);
    }

    pub fn begin_retract(&mut self) {
        self.phase = FerroPhase::Retracting;
        self.neck_attached = true;
        self.droop.set_target(0.0);
        self.offset_x.set_target(0.0);
        self.pill_op.set_target(0.0);
        self.fil_vis.set_target(1.0);
    }

    pub fn target_palette(
        playing: bool,
        aura_palette: Option<[ColorRgba; 3]>,
        fallback_accent: ColorRgba,
    ) -> ([f32; 3], [f32; 3], [f32; 3]) {
        if !playing {
            return (CALM_C1, CALM_C2, CALM_CORE);
        }
        let [main, left, mid] = aura_palette.unwrap_or([fallback_accent, fallback_accent, fallback_accent]);
        let c1 = [left.r.clamp(0.0, 1.0), left.g.clamp(0.0, 1.0), left.b.clamp(0.0, 1.0)];
        let c2 = [main.r.clamp(0.0, 1.0), main.g.clamp(0.0, 1.0), main.b.clamp(0.0, 1.0)];
        let core = [
            (mid.r * 0.45 + 0.55).clamp(0.0, 1.0),
            (mid.g * 0.45 + 0.55).clamp(0.0, 1.0),
            (mid.b * 0.45 + 0.55).clamp(0.0, 1.0),
        ];
        (c1, c2, core)
    }

    /// Advances springs and color interpolation; returns `true` while still animating.
    pub fn step(
        &mut self,
        dt_sec: f32,
        pill_y: f32,
        break_dist: f32,
        playing: bool,
        aura_palette: Option<[ColorRgba; 3]>,
        fallback_accent: ColorRgba,
    ) -> bool {
        let dt = dt_sec.clamp(0.0, 0.033);
        self.droop.step(dt, SPRING_FERRO_DROOP);
        self.offset_x.step(dt, SPRING_FERRO_OFFSET_X);
        self.pill_op.step(dt, SPRING_FERRO_OP);
        self.remnant.step(dt, SPRING_FERRO_REMNANT);
        self.fil_vis.step(dt, SPRING_FERRO_VIS);

        let d_done = self.droop.settle_if_close(0.02, 0.08);
        let ox_done = self.offset_x.settle_if_close(0.02, 0.08);
        let op_done = self.pill_op.settle_if_close(0.01, 0.05);
        let r_done = self.remnant.settle_if_close(0.02, 0.08);
        let v_done = self.fil_vis.settle_if_close(0.02, 0.08);

        if self.phase == FerroPhase::Dropping && self.neck_attached && pill_y >= break_dist {
            self.neck_attached = false;
            self.remnant.value = 5.5;
            self.remnant.velocity = -28.0;
            self.remnant.target = 0.0;
            self.phase = FerroPhase::Floating;
        } else if self.phase == FerroPhase::Retracting && pill_y <= 1.2 && self.pill_op.value <= 0.06 {
            self.phase = FerroPhase::Idle;
        }

        let (tc1, tc2, tcore) = Self::target_palette(playing, aura_palette, fallback_accent);
        let rate = 1.0 - (-dt * 4.5).exp();
        let lerp3 = |cur: &mut [f32; 3], dst: [f32; 3]| -> bool {
            let mut moved = false;
            for i in 0..3 {
                let delta = dst[i] - cur[i];
                if delta.abs() < 0.004 {
                    cur[i] = dst[i];
                } else {
                    cur[i] += delta * rate;
                    moved = true;
                }
            }
            moved
        };
        let c1_m = lerp3(&mut self.color_c1, tc1);
        let c2_m = lerp3(&mut self.color_c2, tc2);
        let cc_m = lerp3(&mut self.color_core, tcore);

        !d_done || !ox_done || !op_done || !r_done || !v_done || c1_m || c2_m || cc_m
    }

    pub fn is_settled(&self) -> bool {
        self.droop.is_settled(0.02, 0.08)
            && self.offset_x.is_settled(0.02, 0.08)
            && self.pill_op.is_settled(0.01, 0.05)
            && self.remnant.is_settled(0.02, 0.08)
            && self.fil_vis.is_settled(0.02, 0.08)
    }

    pub fn has_visual_effect(&self) -> bool {
        self.fil_vis.value > 0.02
            || self.droop.value > 0.25
            || self.remnant.value > 0.25
            || self.offset_x.value.abs() > 0.1
            || matches!(
                self.phase,
                FerroPhase::Dropping | FerroPhase::Retracting | FerroPhase::Tension
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ferrofluid_cycle_tension_pinch_off_float_retract_idle() {
        let mut f = FerrofluidState::new_floating();
        f.snap_idle();
        assert_eq!(f.phase, FerroPhase::Idle);
        assert_eq!(f.pill_op.value, 0.0);
        assert!(f.is_settled());

        f.begin_tension();
        assert_eq!(f.phase, FerroPhase::Tension);
        assert!(!f.is_settled());
        for _ in 0..60 {
            f.step(1.0 / 60.0, 0.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        }
        assert!(f.droop.value > 5.5);

        f.begin_drop();
        assert_eq!(f.phase, FerroPhase::Dropping);
        assert!(f.neck_attached);
        assert_eq!(f.pill_op.value, 0.0);
        assert_eq!(f.pill_op.target, 1.0);
        // Before break_dist, neck stays attached
        f.step(1.0 / 60.0, 8.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        assert!(f.neck_attached);
        assert!(f.pill_op.value > 0.0);
        // Past break_dist, clean pinch-off + remnant rebound
        f.step(1.0 / 60.0, 15.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        assert!(!f.neck_attached);
        assert_eq!(f.phase, FerroPhase::Floating);
        assert!(f.remnant.value > 4.0);

        for _ in 0..180 {
            f.step(1.0 / 60.0, 24.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        }
        assert!(f.is_settled());
        assert!((f.pill_op.value - 1.0).abs() < 0.02);

        f.begin_retract();
        assert_eq!(f.phase, FerroPhase::Retracting);
        // While pill_op is still high, stays in Retracting even near y = 0
        f.step(1.0 / 60.0, 0.5, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        assert_eq!(f.phase, FerroPhase::Retracting);
        for _ in 0..180 {
            f.step(1.0 / 60.0, 0.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        }
        assert_eq!(f.phase, FerroPhase::Idle);
        assert!(f.is_settled());
        assert_eq!(f.pill_op.value, 0.0);
        assert_eq!(f.color_core, CALM_CORE);
    }

    #[test]
    fn magnetic_proximity_pulls_and_settles_cleanly() {
        let mut f = FerrofluidState::new_floating();
        f.snap_idle();
        f.update_magnetic_proximity(40.0, 20.0);
        assert!(f.droop.target > 1.0);
        assert!(f.offset_x.target > 3.0);
        for _ in 0..60 {
            f.step(1.0 / 60.0, 0.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        }
        assert!(f.droop.value > 1.0);
        assert!(f.offset_x.value > 3.0);
        assert!(f.has_visual_effect());

        f.clear_magnetic_proximity();
        for _ in 0..180 {
            f.step(1.0 / 60.0, 0.0, 14.0, false, None, ColorRgba::from_hex(0xFFFFFF, 1.0));
        }
        assert!(f.is_settled());
        assert_eq!(f.droop.value, 0.0);
        assert_eq!(f.offset_x.value, 0.0);
    }

    #[test]
    fn static_idle_settles_without_drift() {
        let mut f = FerrofluidState::new_floating();
        f.snap_idle();
        let active = f.step(1.0 / 60.0, 0.0, 14.0, false, None, ColorRgba::from_hex(0xE4E8F0, 1.0));
        assert!(!active);
        assert!(f.is_settled());
    }
}
