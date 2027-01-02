//! Pure state machine coordinating island modes, media, elastic springs, toasts,
//! integrated Quick Ask, integrated Game Bar, and telemetry.

pub mod ferrofluid;
mod model;
mod transitions;

#[cfg(test)]
mod tests;

use crate::converter::QuickCalcResult;
use crate::theme::ColorRgba;

pub use ferrofluid::{
    AilandReactiveConfig, FerroPhase, FerrofluidState, AILAND_REACTIVE_CONFIG, FERRO_BREAK_DIST,
    FERRO_MAG_DIST, SPRING_FERRO, SPRING_FERRO_RETRACT,
};
pub use model::IslandModel;

/// Visual state of the Dynamic Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandState {
    Peek,
    Compact,
    Expanded,
    Onboarding,
    QuickAsk,
    GameBar,
    Toast,
    AppLaunch,
}

/// Visual category for enriched island toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToastKind {
    #[default]
    Info,
    Otp,
    MagicLink,
    VaultFill,
    Gamepad,
    Power,
    Download,
    Notification,
    Osd,
    SmartClip,
}

/// Payload shown in `IslandState::Toast`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastData {
    pub title: String,
    pub subtitle: String,
    pub total_sec: f32,
    pub remaining_sec: f32,
    pub kind: ToastKind,
    pub accent: Option<ColorRgba>,
    pub action_path: Option<String>,
    pub action_label: Option<String>,
    pub secondary_action_label: Option<String>,
    pub swatch: Option<ColorRgba>,
}

impl ToastData {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, duration_sec: f32) -> Self {
        Self::with_kind(title, subtitle, duration_sec, ToastKind::Info, None, None)
    }

    pub fn with_kind(
        title: impl Into<String>,
        subtitle: impl Into<String>,
        duration_sec: f32,
        kind: ToastKind,
        accent: Option<ColorRgba>,
        action_path: Option<String>,
    ) -> Self {
        let dur = duration_sec.max(0.5);
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            total_sec: dur,
            remaining_sec: dur,
            kind,
            accent,
            action_path,
            action_label: None,
            secondary_action_label: None,
            swatch: None,
        }
    }

    pub fn with_action_label(mut self, label: impl Into<String>) -> Self {
        self.action_label = Some(label.into());
        self
    }

    pub fn with_secondary_action_label(mut self, label: impl Into<String>) -> Self {
        self.secondary_action_label = Some(label.into());
        self
    }

    pub fn with_swatch(mut self, swatch: Option<ColorRgba>) -> Self {
        self.swatch = swatch;
        self
    }

    pub fn progress(&self) -> f32 {
        (self.remaining_sec / self.total_sec).clamp(0.0, 1.0)
    }
}

/// Local search entry displayed inside `IslandState::QuickAsk`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickAskHit {
    pub name: String,
    pub subtitle: String,
    pub path: String,
}

/// State of the integrated Quick Ask mode (zero allocated memory when closed).
#[derive(Debug, Clone, Default)]
pub struct QuickAskModel {
    pub query: String,
    pub calc: Option<QuickCalcResult>,
    pub local_hits: Vec<QuickAskHit>,
    pub selected_hit: usize,
    pub ai_text: String,
    pub ai_scroll: f32,
    pub ai_loading: bool,
    pub ai_error: String,
    pub status: String,
    pub gemini_configured: bool,
    pub history: Vec<(String, String)>,
    pub pending_prompt: String,
}

impl QuickAskModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all strings and vectors and shrinks allocations back to 0 bytes.
    pub fn reset(&mut self) {
        self.query.clear();
        self.query.shrink_to_fit();
        self.calc = None;
        self.local_hits.clear();
        self.local_hits.shrink_to_fit();
        self.selected_hit = 0;
        self.ai_text.clear();
        self.ai_text.shrink_to_fit();
        self.ai_scroll = 0.0;
        self.ai_loading = false;
        self.ai_error.clear();
        self.ai_error.shrink_to_fit();
        self.status.clear();
        self.status.shrink_to_fit();
        self.gemini_configured = false;
        self.history.clear();
        self.history.shrink_to_fit();
        self.pending_prompt.clear();
        self.pending_prompt.shrink_to_fit();
    }

    pub fn has_copyable_result(&self) -> bool {
        !self.ai_text.is_empty() || self.calc.is_some()
    }
}
