//! 4-phase native icon spin & morph curve for `AppLaunchData`.

use crate::layout::RectF;

use super::{AppLaunchKind, AppLaunchStage};

pub const APP_LAUNCH_FULL_W: f32 = 310.0;
pub const APP_LAUNCH_FULL_H: f32 = 52.0;
pub const APP_LAUNCH_FULL_RADIUS: f32 = 26.0;
pub const APP_LAUNCH_BADGE_SIZE: f32 = 52.0;
pub const APP_LAUNCH_PULSE_W: f32 = 248.0;
pub const APP_LAUNCH_PULSE_H: f32 = 44.0;
pub const APP_LAUNCH_PULSE_RADIUS: f32 = 22.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppLaunchFrame {
    pub stage: AppLaunchStage,
    pub rect: RectF,
    pub radius: f32,
    pub logo_angle_deg: f32,
    pub logo_scale: f32,
    pub logo_alpha: f32,
    pub orbit_alpha: f32,
    pub orbit_deg: f32,
    pub text_alpha: f32,
    pub text_slide_x: f32,
    pub glow_alpha: f32,
    pub pulse_ring: f32,
    pub launch_opacity: f32,
    pub sweep_phase: f32,
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    if u < 0.5 { 4.0 * u * u * u } else { 1.0 - (-2.0 * u + 2.0).powi(3) * 0.5 }
}

fn ease_out_back_soft(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    let c1 = 1.15;
    let c3 = c1 + 1.0;
    1.0 + c3 * (u - 1.0).powi(3) + c1 * (u - 1.0).powi(2)
}

fn lerp_rect(a: RectF, b: RectF, k: f32) -> RectF {
    let cx = a.center_x() + (b.center_x() - a.center_x()) * k;
    let cy = a.center_y() + (b.center_y() - a.center_y()) * k;
    let w = (a.w + (b.w - a.w) * k).max(8.0);
    let h = (a.h + (b.h - a.h) * k).max(6.0);
    RectF::new(cx - w * 0.5, cy - h * 0.5, w, h)
}

pub fn compute_app_launch_frame(
    progress: f32,
    kind: AppLaunchKind,
    start_rect: RectF,
    end_rect: RectF,
) -> AppLaunchFrame {
    let t = progress.clamp(0.0, 1.0);
    let cx = end_rect.center_x();
    let cy = end_rect.y + APP_LAUNCH_FULL_H * 0.5;
    let badge_rect = RectF::new(
        cx - APP_LAUNCH_BADGE_SIZE * 0.5,
        cy - APP_LAUNCH_BADGE_SIZE * 0.5,
        APP_LAUNCH_BADGE_SIZE,
        APP_LAUNCH_BADGE_SIZE,
    );
    let (exp_w, exp_h) = match kind {
        AppLaunchKind::Full => (APP_LAUNCH_FULL_W, APP_LAUNCH_FULL_H),
        AppLaunchKind::Pulse => (APP_LAUNCH_PULSE_W, APP_LAUNCH_PULSE_H),
    };
    let expanded_rect = RectF::new(cx - exp_w * 0.5, end_rect.y, exp_w, exp_h);

    if kind == AppLaunchKind::Pulse {
        if t < 0.24 {
            let u = ease_out_back_soft(t / 0.24);
            let rect = lerp_rect(start_rect, expanded_rect, u);
            let tx = ((t - 0.06) / 0.18).clamp(0.0, 1.0);
            return AppLaunchFrame {
                stage: AppLaunchStage::PulseIn,
                rect,
                radius: rect.h * 0.5,
                logo_angle_deg: -14.0 * (1.0 - u.min(1.0)),
                logo_scale: 0.65 + 0.35 * u.min(1.0),
                logo_alpha: ((t / 0.22) * 1.35).min(1.0),
                orbit_alpha: 0.0,
                orbit_deg: 0.0,
                text_alpha: tx,
                text_slide_x: 8.0 * (1.0 - tx),
                glow_alpha: (t / 0.24).min(1.0),
                pulse_ring: (1.0 - t / 0.24).max(0.0),
                launch_opacity: (t / 0.14).min(1.0),
                sweep_phase: t,
            };
        }
        if t < 0.76 {
            let hold_u = (t - 0.24) / 0.52;
            return AppLaunchFrame {
                stage: AppLaunchStage::Hold,
                rect: expanded_rect,
                radius: expanded_rect.h * 0.5,
                logo_angle_deg: 0.0,
                logo_scale: 1.0,
                logo_alpha: 1.0,
                orbit_alpha: 0.0,
                orbit_deg: 0.0,
                text_alpha: 1.0,
                text_slide_x: 0.0,
                glow_alpha: 1.0 - 0.22 * hold_u,
                pulse_ring: 0.0,
                launch_opacity: 1.0,
                sweep_phase: hold_u,
            };
        }
        let u = ease_out_cubic((t - 0.76) / 0.24);
        let rect = lerp_rect(expanded_rect, end_rect, u);
        return AppLaunchFrame {
            stage: AppLaunchStage::PulseOut,
            rect,
            radius: rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0 - 0.18 * u,
            logo_alpha: (1.0 - u * 1.65).max(0.0),
            orbit_alpha: 0.0,
            orbit_deg: 0.0,
            text_alpha: (1.0 - u * 1.9).max(0.0),
            text_slide_x: -6.0 * u,
            glow_alpha: (1.0 - u * 1.4).max(0.0),
            pulse_ring: 0.0,
            launch_opacity: (1.0 - u * 1.35).max(0.0),
            sweep_phase: 1.0,
        };
    }

    if t < 0.34 {
        let u = t / 0.34;
        let rect = lerp_rect(start_rect, badge_rect, ease_out_cubic((u / 0.34).min(1.0)));
        let spin_u = ease_in_out_cubic(((u - 0.05) / 0.95).max(0.0));
        return AppLaunchFrame {
            stage: AppLaunchStage::Spin,
            rect,
            radius: rect.w.min(rect.h) * 0.5,
            logo_angle_deg: 360.0 * spin_u,
            logo_scale: 0.55 + 0.45 * ease_out_cubic((u / 0.40).min(1.0)),
            logo_alpha: (u / 0.24).min(1.0),
            orbit_alpha: (u * std::f32::consts::PI).sin() * 0.95,
            orbit_deg: 540.0 * u,
            text_alpha: 0.0,
            text_slide_x: 12.0,
            glow_alpha: 0.45 + 0.45 * (u * std::f32::consts::PI).sin(),
            pulse_ring: if u < 0.42 { (1.0 - u * 2.4).max(0.0) } else { 0.0 },
            launch_opacity: (u / 0.22).min(1.0),
            sweep_phase: 0.0,
        };
    }
    if t < 0.52 {
        let u = (t - 0.34) / 0.18;
        let rect = lerp_rect(badge_rect, expanded_rect, ease_out_back_soft(u));
        let txt_u = ease_out_cubic(((u - 0.26) / 0.74).max(0.0));
        return AppLaunchFrame {
            stage: AppLaunchStage::Expand,
            rect,
            radius: rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0,
            logo_alpha: 1.0,
            orbit_alpha: ((1.0 - u * 2.2) * 0.45).max(0.0),
            orbit_deg: 540.0 + u * 90.0,
            text_alpha: txt_u,
            text_slide_x: 12.0 * (1.0 - txt_u),
            glow_alpha: 0.72 + 0.28 * u.min(1.0),
            pulse_ring: 0.0,
            launch_opacity: 1.0,
            sweep_phase: u * 0.25,
        };
    }
    if t < 0.80 {
        let hold_u = (t - 0.52) / 0.28;
        return AppLaunchFrame {
            stage: AppLaunchStage::Hold,
            rect: expanded_rect,
            radius: expanded_rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0,
            logo_alpha: 1.0,
            orbit_alpha: 0.0,
            orbit_deg: 0.0,
            text_alpha: 1.0,
            text_slide_x: 0.0,
            glow_alpha: 0.90 + 0.10 * (hold_u * std::f32::consts::TAU).sin(),
            pulse_ring: 0.0,
            launch_opacity: 1.0,
            sweep_phase: 0.25 + hold_u * 0.75,
        };
    }
    let k = ease_out_cubic((t - 0.80) / 0.20);
    let rect = lerp_rect(expanded_rect, end_rect, k);
    AppLaunchFrame {
        stage: AppLaunchStage::SmoothOut,
        rect,
        radius: rect.h * 0.5,
        logo_angle_deg: 0.0,
        logo_scale: 1.0 - 0.16 * k,
        logo_alpha: (1.0 - k * 1.75).max(0.0),
        orbit_alpha: 0.0,
        orbit_deg: 0.0,
        text_alpha: (1.0 - k * 2.0).max(0.0),
        text_slide_x: -8.0 * k,
        glow_alpha: (1.0 - k * 1.4).max(0.0),
        pulse_ring: 0.0,
        launch_opacity: (1.0 - k * 1.15).max(0.0),
        sweep_phase: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_phase_launch_curve_spins_expands_holds_and_returns() {
        let start = RectF::new(200.0, 24.0, 152.0, 34.0);
        let f_spin = compute_app_launch_frame(0.18, AppLaunchKind::Full, start, start);
        assert_eq!(f_spin.stage, AppLaunchStage::Spin);
        assert!(f_spin.logo_angle_deg > 90.0 && f_spin.logo_angle_deg < 350.0);
        assert_eq!(compute_app_launch_frame(0.45, AppLaunchKind::Full, start, start).stage, AppLaunchStage::Expand);
        assert_eq!(compute_app_launch_frame(0.65, AppLaunchKind::Full, start, start).stage, AppLaunchStage::Hold);
        assert_eq!(compute_app_launch_frame(0.95, AppLaunchKind::Full, start, start).stage, AppLaunchStage::SmoothOut);
    }
}
