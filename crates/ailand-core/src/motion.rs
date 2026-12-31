//! Analytical closed-form damped harmonic spring primitives for fluid island morphs.

use crate::layout::{PillGeometry, RectF};

/// Maximum simulated timestep per tick for linear/non-analytical animations after stalls.
pub const MAX_DT_SEC: f32 = 0.033;

const ZETA_CRIT_EPS: f64 = 1e-6;

/// Spring tuning constants (`stiffness`, `damping`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    pub stiffness: f32,
    pub damping: f32,
}

impl SpringParams {
    /// Softened, slightly overdamped spring parameters for Eco Mode (zero elastic bounce, fewer frames).
    pub fn eco_softened(self) -> Self {
        let stiffness = (self.stiffness * 0.72).max(120.0);
        let damping = 2.0 * stiffness.sqrt() * 1.05;
        Self { stiffness, damping }
    }

    /// Undamped natural angular frequency `omega = sqrt(stiffness)` in rad/s (mass = 1).
    pub fn omega(self) -> f32 {
        if self.stiffness.is_finite() && self.stiffness > 0.0 {
            self.stiffness.sqrt()
        } else {
            0.0
        }
    }

    /// Damping ratio `zeta = damping / (2 * omega)`.
    pub fn zeta(self) -> f32 {
        let w = self.omega();
        if w <= 1e-6 || !self.damping.is_finite() {
            1.0
        } else {
            self.damping.max(0.0) / (2.0 * w)
        }
    }

    /// Characteristic period `1 / omega` in seconds for `SpringScalarNaturalMotionAnimation`.
    pub fn period_sec(self) -> f32 {
        let w = self.omega();
        if w <= 1e-6 {
            0.05
        } else {
            1.0 / w
        }
    }

    /// Alias of [`Self::zeta`] matching Windows Composition's `DampingRatio`.
    pub fn damping_ratio(self) -> f32 {
        self.zeta()
    }

    /// Closed-form analytical evaluation `(x(t), v(t))` from initial state `(x0, v0)` toward `target`.
    pub fn sample(self, x0: f32, v0: f32, target: f32, t: f32) -> (f32, f32) {
        if !target.is_finite() {
            return (if x0.is_finite() { x0 } else { 0.0 }, 0.0);
        }
        if !x0.is_finite() || !v0.is_finite() {
            return (target, 0.0);
        }
        if !t.is_finite() || t <= 0.0 {
            return (x0, v0);
        }
        if !self.stiffness.is_finite()
            || self.stiffness <= 0.0
            || !self.damping.is_finite()
            || self.damping < 0.0
        {
            return (target, 0.0);
        }

        let k = self.stiffness as f64;
        let c = self.damping as f64;
        let w = k.sqrt();
        let zeta = c / (2.0 * w);
        let u0 = x0 as f64 - target as f64;
        let v0d = v0 as f64;
        let td = t as f64;

        if u0 == 0.0 && v0d == 0.0 {
            return (target, 0.0);
        }

        let (u, v) = if zeta < 1.0 - ZETA_CRIT_EPS {
            let wd = w * (1.0 - zeta * zeta).sqrt();
            let decay = (-zeta * w * td).exp();
            let a = u0;
            let b = (v0d + zeta * w * u0) / wd;
            let (sin_t, cos_t) = (wd * td).sin_cos();
            let u = decay * (a * cos_t + b * sin_t);
            let v = decay * ((b * wd - a * zeta * w) * cos_t - (a * wd + b * zeta * w) * sin_t);
            (u, v)
        } else if (zeta - 1.0).abs() <= ZETA_CRIT_EPS {
            let decay = (-w * td).exp();
            let a = u0;
            let b = v0d + w * u0;
            let u = decay * (a + b * td);
            let v = decay * (v0d - w * b * td);
            (u, v)
        } else {
            let gamma = w * (zeta * zeta - 1.0).sqrt();
            let r1 = -zeta * w + gamma;
            let r2 = -zeta * w - gamma;
            let c1 = (v0d - r2 * u0) / (2.0 * gamma);
            let c2 = u0 - c1;
            let e1 = (r1 * td).exp();
            let e2 = (r2 * td).exp();
            let u = c1 * e1 + c2 * e2;
            let v = c1 * r1 * e1 + c2 * r2 * e2;
            (u, v)
        };

        ((target as f64 + u) as f32, v as f32)
    }

    /// Exact time `t >= 0` after which `|x(tau) - target| <= eps` for all `tau >= t`.
    pub fn settle(self, x0: f32, v0: f32, target: f32, eps: f32) -> f32 {
        self.settle_with_vel(x0, v0, target, eps, f32::INFINITY)
    }

    /// Exact time `t >= 0` after which `|x(tau) - target| <= pos_eps` and
    /// `|v(tau)| <= vel_eps` (when finite) for all `tau >= t`.
    pub fn settle_with_vel(self, x0: f32, v0: f32, target: f32, pos_eps: f32, vel_eps: f32) -> f32 {
        if !x0.is_finite()
            || !v0.is_finite()
            || !target.is_finite()
            || !pos_eps.is_finite()
            || pos_eps <= 0.0
            || !self.stiffness.is_finite()
            || self.stiffness <= 0.0
            || !self.damping.is_finite()
            || self.damping < 0.0
        {
            return 0.0;
        }

        let k = self.stiffness as f64;
        let c = self.damping as f64;
        let w = k.sqrt();
        let zeta = c / (2.0 * w);
        let u0 = x0 as f64 - target as f64;
        let v0d = v0 as f64;
        let p_eps = pos_eps as f64;
        let v_eps = vel_eps as f64;

        if u0 == 0.0 && v0d == 0.0 {
            return 0.0;
        }

        let t_settle = if zeta < 1.0 - ZETA_CRIT_EPS {
            if zeta <= 1e-9 {
                let check_v = !v_eps.is_finite() || v0d.abs() <= v_eps;
                return if u0.abs() <= p_eps && check_v {
                    0.0
                } else {
                    f32::INFINITY
                };
            }
            let wd = w * (1.0 - zeta * zeta).sqrt();
            let b = (v0d + zeta * w * u0) / wd;
            let r = (u0 * u0 + b * b).sqrt();
            let tu = if r <= p_eps {
                0.0
            } else {
                (r / p_eps).ln() / (zeta * w)
            };
            let rv = r * w;
            let tv = if !v_eps.is_finite() || rv <= v_eps {
                0.0
            } else {
                (rv / v_eps).ln() / (zeta * w)
            };
            tu.max(tv)
        } else if (zeta - 1.0).abs() <= ZETA_CRIT_EPS {
            let a = u0;
            let b = v0d + w * u0;
            let hint = (1.0 / w).max(0.05);
            let u_fn = |t: f64| (-w * t).exp() * (a + b * t);
            let t_peak = if b.abs() > 1e-12 {
                (v0d / (w * b)).max(0.0)
            } else {
                0.0
            };
            let tu = solve_unimodal_settle(t_peak, u_fn, p_eps, hint);
            let tv = if !v_eps.is_finite() {
                0.0
            } else {
                let v_fn = |t: f64| (-w * t).exp() * (v0d - w * b * t);
                let tv_peak = if b.abs() > 1e-12 {
                    ((v0d + b) / (w * b)).max(0.0)
                } else {
                    0.0
                };
                solve_unimodal_settle(tv_peak, v_fn, v_eps, hint)
            };
            tu.max(tv)
        } else {
            let gamma = w * (zeta * zeta - 1.0).sqrt();
            let r1 = -zeta * w + gamma;
            let r2 = -zeta * w - gamma;
            let c1 = (v0d - r2 * u0) / (2.0 * gamma);
            let c2 = u0 - c1;
            let hint = (1.0 / (-r1)).max(0.05);
            let u_fn = |t: f64| c1 * (r1 * t).exp() + c2 * (r2 * t).exp();
            let t_peak = if (c1 * r1).abs() > 1e-15 {
                let ratio = (-c2 * r2) / (c1 * r1);
                if ratio > 1.0 {
                    ratio.ln() / (r1 - r2)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let tu = solve_unimodal_settle(t_peak, u_fn, p_eps, hint);
            let tv = if !v_eps.is_finite() {
                0.0
            } else {
                let v_fn = |t: f64| c1 * r1 * (r1 * t).exp() + c2 * r2 * (r2 * t).exp();
                let tv_peak = if (c1 * r1 * r1).abs() > 1e-15 {
                    let ratio = (-c2 * r2 * r2) / (c1 * r1 * r1);
                    if ratio > 1.0 {
                        ratio.ln() / (r1 - r2)
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };
                solve_unimodal_settle(tv_peak, v_fn, v_eps, hint)
            };
            tu.max(tv)
        };

        t_settle.max(0.0) as f32
    }
}

/// Solves for the earliest `t >= 0` after which `|f(tau)| <= tol` for all `tau >= t`,
/// given a unimodal decaying response with unique extremum (if any) at `t_peak >= 0`.
fn solve_unimodal_settle(t_peak: f64, f: impl Fn(f64) -> f64, tol: f64, hint_step: f64) -> f64 {
    let f0 = f(0.0);
    let fp = if t_peak > 0.0 { f(t_peak) } else { f0 };
    if fp.abs() > tol {
        let mut lo = t_peak;
        let mut hi = (t_peak + hint_step).max(0.05);
        while f(hi).abs() > tol && hi < 60.0 {
            lo = hi;
            hi = (hi * 2.0).min(60.0);
            if hi == 60.0 && f(hi).abs() > tol {
                return 60.0;
            }
        }
        for _ in 0..36 {
            let mid = 0.5 * (lo + hi);
            if f(mid).abs() > tol {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    } else if f0.abs() > tol {
        let s = f0.signum();
        let mut lo = 0.0;
        let mut hi = if t_peak > 0.0 {
            t_peak
        } else {
            let mut h = hint_step.max(0.05);
            while f(h) * s > tol && h < 60.0 {
                lo = h;
                h = (h * 2.0).min(60.0);
                if h == 60.0 && f(h) * s > tol {
                    return 60.0;
                }
            }
            h
        };
        for _ in 0..36 {
            let mid = 0.5 * (lo + hi);
            if f(mid) * s > tol {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    } else {
        0.0
    }
}

/// Pure specification for animating a `CompositionRoundedRectangleGeometry` backdrop clip
/// with `SpringScalarNaturalMotionAnimation` matching the CPU analytical spring ODE.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipSpringSpec {
    pub current_rect: RectF,
    pub current_radius: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_w: f32,
    pub vel_h: f32,
    pub vel_r: f32,
    pub target_rect: RectF,
    pub target_radius: f32,
    pub params: SpringParams,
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

    /// Samples the analytical spring `(value, velocity)` after `dt_sec` without mutating state.
    pub fn sample_at(&self, dt_sec: f32, params: SpringParams) -> (f32, f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return (self.value, self.velocity);
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            let fallback = if self.target.is_finite() { self.target } else { 0.0 };
            return (fallback, 0.0);
        }
        params.sample(self.value, self.velocity, self.target, dt_sec)
    }

    /// Advances the spring using the exact closed-form analytical solution (clamped to `MAX_DT_SEC`).
    pub fn step(&mut self, dt_sec: f32, params: SpringParams) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        self.step_exact(dt_sec.min(MAX_DT_SEC), params);
    }

    /// Advances the spring using the exact closed-form analytical solution for any `dt_sec > 0`.
    /// Because the solver is closed-form, large timesteps stay exact and unconditionally stable.
    pub fn step_exact(&mut self, dt_sec: f32, params: SpringParams) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = if self.target.is_finite() { self.target } else { 0.0 };
            self.velocity = 0.0;
            return;
        }
        let (x, v) = params.sample(self.value, self.velocity, self.target, dt_sec);
        self.value = x;
        self.velocity = v;
    }

    /// Evaluates the exact position & velocity at `elapsed_sec` and switches target with C¹ continuity.
    pub fn retarget_after(&mut self, elapsed_sec: f32, params: SpringParams, new_target: f32) {
        self.step_exact(elapsed_sec, params);
        self.set_target(new_target);
    }

    /// Exact remaining time (seconds) until `|value - target| <= pos_eps` and `|velocity| <= vel_eps`.
    pub fn settle_time(&self, params: SpringParams, pos_eps: f32, vel_eps: f32) -> f32 {
        if self.is_settled(pos_eps, vel_eps) {
            return 0.0;
        }
        params.settle_with_vel(self.value, self.velocity, self.target, pos_eps, vel_eps)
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

    pub fn step_exact(&mut self, dt_sec: f32, params: SpringParams) -> bool {
        self.cx.step_exact(dt_sec, params);
        self.cy.step_exact(dt_sec, params);
        self.w.step_exact(dt_sec, params);
        self.h.step_exact(dt_sec, params);
        self.radius.step_exact(dt_sec, params);

        let settled = self.cx.settle_if_close(0.15, 0.35)
            & self.cy.settle_if_close(0.15, 0.35)
            & self.w.settle_if_close(0.20, 0.40)
            & self.h.settle_if_close(0.20, 0.40)
            & self.radius.settle_if_close(0.15, 0.35);
        !settled
    }

    /// Evaluates exact position & velocity at `elapsed_sec` and switches target with C¹ continuity.
    pub fn retarget_after(&mut self, elapsed_sec: f32, params: SpringParams, geom: PillGeometry) {
        self.cx.retarget_after(elapsed_sec, params, geom.rect.center_x());
        self.cy.retarget_after(elapsed_sec, params, geom.rect.center_y());
        self.w.retarget_after(elapsed_sec, params, geom.rect.w);
        self.h.retarget_after(elapsed_sec, params, geom.rect.h);
        self.radius.retarget_after(elapsed_sec, params, geom.radius);
    }

    /// Exact remaining settle time (seconds) across all five animated components.
    pub fn settle_time(&self, params: SpringParams) -> f32 {
        self.cx
            .settle_time(params, 0.15, 0.35)
            .max(self.cy.settle_time(params, 0.15, 0.35))
            .max(self.w.settle_time(params, 0.20, 0.40))
            .max(self.h.settle_time(params, 0.20, 0.40))
            .max(self.radius.settle_time(params, 0.15, 0.35))
    }

    pub fn target_geometry(&self) -> PillGeometry {
        let w = self.w.target.max(12.0);
        let h = self.h.target.max(4.0);
        let r = self.radius.target.clamp(0.0, w.min(h) * 0.5);
        PillGeometry {
            rect: RectF {
                x: self.cx.target - w * 0.5,
                y: self.cy.target - h * 0.5,
                w,
                h,
            },
            radius: r,
        }
    }

    /// Top-left edge velocities `(vx, vy, vw, vh, vr)` derived from center-anchored state.
    pub fn top_left_velocities(&self) -> (f32, f32, f32, f32, f32) {
        (
            self.cx.velocity - 0.5 * self.w.velocity,
            self.cy.velocity - 0.5 * self.h.velocity,
            self.w.velocity,
            self.h.velocity,
            self.radius.velocity,
        )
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

    #[test]
    fn eco_softened_spring_converges_without_overshoot() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);
        let eco = SPRING_EXPAND.eco_softened();
        let mut max_val = 0.0f32;
        for _ in 0..240 {
            s.step(1.0 / 60.0, eco);
            if s.value > max_val {
                max_val = s.value;
            }
        }
        assert!(max_val <= 100.5, "eco spring overshot to {max_val}");
        assert!(s.settle_if_close(0.2, 0.5));
        assert_eq!(s.value, 100.0);
    }

    #[test]
    fn analytical_semigroup_matches_across_framerates() {
        let regimes = [
            ("expand_underdamped", SPRING_EXPAND),
            ("lyric_critical", SPRING_LYRIC_GLIDE),
            ("eco_overdamped", SPRING_EXPAND.eco_softened()),
        ];
        for (name, params) in regimes {
            let (x_direct, v_direct) = params.sample(0.0, 12.5, 100.0, 0.5);

            let mut s60 = Spring1D { value: 0.0, target: 100.0, velocity: 12.5 };
            for _ in 0..30 {
                s60.step(1.0 / 60.0, params);
            }

            let mut s144 = Spring1D { value: 0.0, target: 100.0, velocity: 12.5 };
            for _ in 0..72 {
                s144.step(1.0 / 144.0, params);
            }

            assert!(
                (s60.value - x_direct).abs() < 1e-3 && (s60.velocity - v_direct).abs() < 1e-3,
                "{name} 60Hz mismatch: ({}, {}) vs ({x_direct}, {v_direct})",
                s60.value,
                s60.velocity
            );
            assert!(
                (s144.value - x_direct).abs() < 1e-3 && (s144.velocity - v_direct).abs() < 1e-3,
                "{name} 144Hz mismatch: ({}, {}) vs ({x_direct}, {v_direct})",
                s144.value,
                s144.velocity
            );
        }
    }

    #[test]
    fn interruption_preserves_position_and_velocity_continuity() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);
        let t_interrupt = 0.095;
        let (x_before, v_before) = s.sample_at(t_interrupt, SPRING_EXPAND);
        assert!(v_before > 50.0);

        s.retarget_after(t_interrupt, SPRING_EXPAND, 20.0);
        assert!((s.value - x_before).abs() < 1e-5, "position jumped on retarget");
        assert!((s.velocity - v_before).abs() < 1e-5, "velocity jumped on retarget");
        assert_eq!(s.target, 20.0);

        // Immediately after interruption, positive momentum carries value slightly upward before turning back.
        let (x_tiny, _) = s.sample_at(0.002, SPRING_EXPAND);
        assert!(x_tiny > x_before);

        let settle_t = s.settle_time(SPRING_EXPAND, 0.15, 0.35);
        s.step_exact(settle_t, SPRING_EXPAND);
        assert!(s.is_settled(0.15, 0.35));

        let start = PillGeometry { rect: RectF::new(100.0, 12.0, 152.0, 34.0), radius: 17.0 };
        let mid_goal = PillGeometry { rect: RectF::new(40.0, 12.0, 524.0, 198.0), radius: 24.0 };
        let retarget_goal = PillGeometry { rect: RectF::new(80.0, 12.0, 280.0, 40.0), radius: 20.0 };
        let mut sr = SpringRect::from_geometry(start);
        sr.set_target(mid_goal);
        let (wx_before, vw_before) = sr.w.sample_at(0.08, SPRING_EXPAND);
        sr.retarget_after(0.08, SPRING_EXPAND, retarget_goal);
        assert!((sr.w.value - wx_before).abs() < 1e-5);
        assert!((sr.w.velocity - vw_before).abs() < 1e-5);
        assert_eq!(sr.target_geometry().rect.w, retarget_goal.rect.w);
    }

    #[test]
    fn overshoot_matches_preset_damping_regimes() {
        let peak = |params: SpringParams| -> f32 {
            let mut max_v = 0.0f32;
            for i in 0..=400 {
                let (x, _) = params.sample(0.0, 0.0, 100.0, i as f32 * 0.0025);
                max_v = max_v.max(x);
            }
            max_v
        };
        let expand_peak = peak(SPRING_EXPAND);
        let zeta = SPRING_EXPAND.zeta();
        let expected_os = (-std::f32::consts::PI * zeta / (1.0 - zeta * zeta).sqrt()).exp() * 100.0;
        assert!(
            (expand_peak - (100.0 + expected_os)).abs() < 0.35,
            "SPRING_EXPAND peak {expand_peak} != analytical {}",
            100.0 + expected_os
        );
        assert!(peak(SPRING_HOVER_POP) > 125.0);
        assert!(peak(SPRING_LYRIC_GLIDE) <= 100.05);
        assert!(peak(SPRING_EXPAND.eco_softened()) <= 100.001);
    }

    #[test]
    fn settle_and_settle_with_vel_hold_across_all_regimes() {
        let cases = [
            ("under_rest", SPRING_EXPAND, 0.0, 0.0, 100.0),
            ("under_opposing_vel", SPRING_COLLAPSE, 0.0, -400.0, 100.0),
            ("under_impulse_at_target", SPRING_HOVER_POP, 100.0, 350.0, 100.0),
            ("crit_rest", SpringParams { stiffness: 400.0, damping: 40.0 }, 0.0, 0.0, 100.0),
            ("crit_opposing_vel", SpringParams { stiffness: 400.0, damping: 40.0 }, 0.0, -300.0, 100.0),
            ("crit_impulse_at_target", SpringParams { stiffness: 400.0, damping: 40.0 }, 100.0, 250.0, 100.0),
            ("over_rest", SPRING_EXPAND.eco_softened(), 0.0, 0.0, 100.0),
            ("over_opposing_vel", SPRING_EXPAND.eco_softened(), 0.0, -300.0, 100.0),
            ("over_impulse_at_target", SPRING_EXPAND.eco_softened(), 100.0, 250.0, 100.0),
        ];
        let pos_eps = 0.15;
        let vel_eps = 0.35;
        for (name, params, x0, v0, target) in cases {
            let t_pos = params.settle(x0, v0, target, pos_eps);
            assert!(t_pos.is_finite() && t_pos > 0.0 && t_pos < 10.0, "{name} t_pos={t_pos}");
            for step in 0..=80 {
                let t = t_pos + step as f32 * 0.025;
                let (x, _) = params.sample(x0, v0, target, t);
                assert!(
                    (x - target).abs() <= pos_eps * 1.02,
                    "{name}: at t={t} >= {t_pos}, |{x} - {target}| > {pos_eps}"
                );
            }
            if (x0 - target).abs() > 10.0 {
                let (x_mid, _) = params.sample(x0, v0, target, t_pos * 0.5);
                assert!(
                    (x_mid - target).abs() > pos_eps,
                    "{name}: settle time {t_pos} unnecessarily loose at t/2"
                );
            }

            let t_both = params.settle_with_vel(x0, v0, target, pos_eps, vel_eps);
            assert!(t_both.is_finite() && t_both >= t_pos && t_both < 10.0, "{name} t_both={t_both}");
            for step in 0..=80 {
                let t = t_both + step as f32 * 0.025;
                let (x, v) = params.sample(x0, v0, target, t);
                assert!(
                    (x - target).abs() <= pos_eps * 1.02 && v.abs() <= vel_eps * 1.02,
                    "{name}: at t={t} >= {t_both}, err={}, vel={v}",
                    (x - target).abs()
                );
            }
        }
        // Already at target with zero velocity settles immediately.
        assert_eq!(SPRING_EXPAND.settle(50.0, 0.0, 50.0, 0.1), 0.0);
        assert_eq!(SPRING_EXPAND.settle_with_vel(50.0, 0.0, 50.0, 0.1, 0.1), 0.0);
    }
}
