//! Pure Rust app launch animation specs, classifier, and 4-phase native icon spin curve.

mod classify;
mod curve;

pub use classify::classify_app_launch;
pub use curve::{
    compute_app_launch_frame, AppLaunchFrame, APP_LAUNCH_BADGE_SIZE, APP_LAUNCH_FULL_H,
    APP_LAUNCH_FULL_RADIUS, APP_LAUNCH_FULL_W, APP_LAUNCH_PULSE_H, APP_LAUNCH_PULSE_RADIUS,
    APP_LAUNCH_PULSE_W,
};

use crate::layout::RectF;
use crate::media::MediaArtwork;
use crate::theme::ColorRgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLaunchKind {
    Full,
    Pulse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLaunchStage {
    Spin,
    Expand,
    Hold,
    SmoothOut,
    PulseIn,
    PulseOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppLaunchSpec {
    pub display_name: String,
    pub subtitle: String,
    pub accent: ColorRgba,
    pub kind: AppLaunchKind,
    pub duration_sec: f32,
    pub icon: Option<MediaArtwork>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppLaunchData {
    pub app_name: String,
    pub subtitle: String,
    pub accent: ColorRgba,
    pub kind: AppLaunchKind,
    pub total_sec: f32,
    pub elapsed_sec: f32,
    pub icon: Option<MediaArtwork>,
    pub start_rect: RectF,
    pub end_rect: RectF,
}

impl AppLaunchData {
    pub fn from_spec(spec: AppLaunchSpec, start_rect: RectF, end_rect: RectF) -> Self {
        Self {
            app_name: spec.display_name,
            subtitle: spec.subtitle,
            accent: spec.accent,
            kind: spec.kind,
            total_sec: spec.duration_sec.max(0.8),
            elapsed_sec: 0.0,
            icon: spec.icon,
            start_rect,
            end_rect,
        }
    }

    pub fn progress(&self) -> f32 {
        (self.elapsed_sec / self.total_sec).clamp(0.0, 1.0)
    }

    pub fn frame(&self) -> AppLaunchFrame {
        compute_app_launch_frame(self.progress(), self.kind, self.start_rect, self.end_rect)
    }
}
