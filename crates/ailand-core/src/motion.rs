//! Damped harmonic spring primitives for fluid island morphs with elastic bounce.

use crate::layout::{PillGeometry, RectF};

/// Maximum simulated timestep per tick to guarantee numerical stability after stalls.
pub const MAX_DT_SEC: f32 = 0.033;

/// Spring tuning constants (`stiffness`, `damping`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    pub stiffness: f32,
    pub damping: f32,
}

/// Satisfying elastic bounce (~9-10% overshoot) when expanding into the hub.
pub const SPRING_EXPAND: SpringParams = SpringParams {
    stiffness: 380.0,
    damping: 21.0,
};

/// Crisp micro-elastic spring when collapsing back to compact.
pub const SPRING_COLLAPSE: SpringParams = SpringParams {
    stiffness: 430.0,
    damping: 28.0,
};

/// Crisp micro-elastic spring when tucking into top-edge Peek handle.
pub const SPRING_PEEK: SpringParams = SpringParams {
    stiffness: 460.0,
    damping: 32.0,
};

/// Fluid elastic spring when morphing into the integrated Game Bar.
pub const SPRING_GAMEBAR: SpringParams = SpringParams {
    stiffness: 340.0,
    damping: 23.0,
};

/// Smooth elastic spring for toast entry/exit.
pub const SPRING_TOAST: SpringParams = SpringParams {
    stiffness: 390.0,
    damping: 24.0,
};

/// Instant elastic pop spring on hover (inspired by Smooth's taskbar pop-up bounce).
pub const SPRING_HOVER_POP: SpringParams = SpringParams {
    stiffness: 560.0,
    damping: 18.5,
};

/// Smooth spring for specular hover glow feedback.
pub const SPRING_HOVER: SpringParams = SpringParams {
    stiffness: 440.0,
    damping: 32.0,
};

/// Smooth, critically-damped organic width glide when switching between lyric verses.
pub const SPRING_LYRIC_GLIDE: SpringParams = SpringParams {
    stiffness: 185.0,
    damping: 27.2,
};

/// Scalar damped spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring1D {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
}

impl Spring1D {
    pub const fn new(initial: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
        }
    }

    pub fn snap(&mut self, value: f32) {
        if !value.is_finite() {
            return;
        }
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn set_target(&mut self, target: f32) {
        if !target.is_finite() {
            return;
        }
        self.target = target;
    }

    /// Advances the spring using semi-implicit Euler integration with sub-stepping.
    pub fn step(&mut self, dt_sec: f32, params: SpringParams) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = if self.target.is_finite() { self.target } else { 0.0 };
            self.velocity = 0.0;
            return;
        }
        let clamped_dt = dt_sec.min(MAX_DT_SEC);
        // Two sub-steps keep high-stiffness springs rock-solid at any refresh rate.
        let sub_steps = 2;
        let h = clamped_dt / sub_steps as f32;
        for _ in 0..sub_steps {
            let disp = self.value - self.target;
            let accel = -params.stiffness * disp - params.damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
    }

    pub fn is_settled(&self, pos_eps: f32, vel_eps: f32) -> bool {
        (self.value - self.target).abs() <= pos_eps && self.velocity.abs() <= vel_eps
    }

    pub fn settle_if_close(&mut self, pos_eps: f32, vel_eps: f32) -> bool {
        if self.is_settled(pos_eps, vel_eps) {
            self.value = self.target;
            self.velocity = 0.0;
            true
        } else {
            false
        }
    }
}

/// Center-anchored spring animating `(cx, cy, w, h, radius)` simultaneously.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringRect {
    pub cx: Spring1D,
    pub cy: Spring1D,
    pub w: Spring1D,
    pub h: Spring1D,
    pub radius: Spring1D,
}

impl SpringRect {
    pub fn from_geometry(geom: PillGeometry) -> Self {
        Self {
            cx: Spring1D::new(geom.rect.center_x()),
            cy: Spring1D::new(geom.rect.center_y()),
            w: Spring1D::new(geom.rect.w),
            h: Spring1D::new(geom.rect.h),
            radius: Spring1D::new(geom.radius),
        }
    }

    pub fn snap(&mut self, geom: PillGeometry) {
        self.cx.snap(geom.rect.center_x());
        self.cy.snap(geom.rect.center_y());
        self.w.snap(geom.rect.w);
        self.h.snap(geom.rect.h);
        self.radius.snap(geom.radius);
    }

    /// Shifts the horizontal center instantaneously (used when resizing the HWND stage).
    pub fn rebase_center_x(&mut self, old_stage_w: f32, new_stage_w: f32) {
        let delta = (new_stage_w - old_stage_w) * 0.5;
        self.cx.value += delta;
        self.cx.target += delta;
    }

    pub fn set_target(&mut self, geom: PillGeometry) {
        self.cx.set_target(geom.rect.center_x());
        self.cy.set_target(geom.rect.center_y());
        self.w.set_target(geom.rect.w);
        self.h.set_target(geom.rect.h);
        self.radius.set_target(geom.radius);
    }

    pub fn step(&mut self, dt_sec: f32, params: SpringParams) -> bool {
        self.cx.step(dt_sec, params);
        self.cy.step(dt_sec, params);
        self.w.step(dt_sec, params);
        self.h.step(dt_sec, params);
        self.radius.step(dt_sec, params);

        let settled = self.cx.settle_if_close(0.15, 0.35)
            & self.cy.settle_if_close(0.15, 0.35)
            & self.w.settle_if_close(0.20, 0.40)
            & self.h.settle_if_close(0.20, 0.40)
            & self.radius.settle_if_close(0.15, 0.35);
        !settled
    }

    pub fn current(&self) -> PillGeometry {
        let w = self.w.value.max(12.0);
        let h = self.h.value.max(4.0);
        let r = self.radius.value.clamp(0.0, w.min(h) * 0.5);
        PillGeometry {
            rect: RectF {
                x: self.cx.value - w * 0.5,
                y: self.cy.value - h * 0.5,
                w,
                h,
            },
            radius: r,
        }
    }

    pub fn is_settled(&self) -> bool {
        self.cx.is_settled(0.15, 0.35)
            && self.cy.is_settled(0.15, 0.35)
            && self.w.is_settled(0.20, 0.40)
            && self.h.is_settled(0.20, 0.40)
            && self.radius.is_settled(0.15, 0.35)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_ignores_nan_and_inf_and_recovers() {
        let mut s = Spring1D::new(10.0);
        s.set_target(f32::NAN);
        s.set_target(f32::INFINITY);
        assert_eq!(s.target, 10.0);
        s.snap(f32::NAN);
        assert_eq!(s.value, 10.0);
        s.step(f32::NAN, SPRING_EXPAND);
        s.step(f32::INFINITY, SPRING_EXPAND);
        assert!(s.value.is_finite() && s.velocity.is_finite());
        s.value = f32::NAN;
        s.step(1.0 / 60.0, SPRING_EXPAND);
        assert_eq!(s.value, 10.0);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn spring_clamps_huge_dt_and_wakes_on_new_target() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);
        s.step(10.0, SPRING_EXPAND); // must clamp to MAX_DT_SEC instead of exploding
        assert!(s.value.is_finite() && s.value > 0.0 && s.value < 150.0);
        assert!(s.velocity.is_finite());

        s.snap(50.0);
        assert!(s.is_settled(0.01, 0.01));
        s.set_target(120.0);
        assert!(!s.is_settled(0.1, 0.1));
        for _ in 0..240 {
            s.step(1.0 / 60.0, SPRING_COLLAPSE);
        }
        assert!(s.settle_if_close(0.2, 0.5));
        assert_eq!(s.value, 120.0);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn spring_rect_converges_and_rebases_cleanly() {
        let start = PillGeometry { rect: RectF::new(100.0, 20.0, 150.0, 34.0), radius: 17.0 };
        let goal = PillGeometry { rect: RectF::new(50.0, 24.0, 524.0, 198.0), radius: 24.0 };
        let mut sr = SpringRect::from_geometry(start);
        assert!(sr.is_settled());
        sr.set_target(goal);
        assert!(!sr.is_settled());
        for _ in 0..300 {
            if !sr.step(1.0 / 60.0, SPRING_EXPAND) {
                break;
            }
        }
        assert!(sr.is_settled());
        let cur = sr.current();
        assert!((cur.rect.w - 524.0).abs() < 0.25);
        assert!((cur.rect.h - 198.0).abs() < 0.25);
        assert!((cur.radius - 24.0).abs() < 0.25);

        sr.snap(start);
        let before = sr.cx.value;
        sr.rebase_center_x(300.0, 500.0);
        assert!((sr.cx.value - (before + 100.0)).abs() < 0.01);
        assert!((sr.cx.target - (before + 100.0)).abs() < 0.01);
    }
}
