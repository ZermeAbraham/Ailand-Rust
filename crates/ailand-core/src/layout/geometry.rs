//! Pill dimensions, explicit `StageMode` bounds, and rounded-rect containment helpers.

use crate::app_launch::{APP_LAUNCH_FULL_H, APP_LAUNCH_FULL_RADIUS, APP_LAUNCH_FULL_W};
use crate::gaming::{GAMEBAR_H, GAMEBAR_RADIUS, GAMEBAR_W};
use crate::state::IslandState;

pub const COMPACT_W: f32 = 152.0;
pub const COMPACT_H: f32 = 34.0;
pub const COMPACT_RADIUS: f32 = 17.0;

pub const COMPACT_MEDIA_MIN_W: f32 = 208.0;
pub const COMPACT_MEDIA_W: f32 = 280.0;
pub const COMPACT_MEDIA_MAX_W: f32 = 540.0;
pub const COMPACT_MEDIA_H: f32 = 40.0;
pub const COMPACT_MEDIA_RADIUS: f32 = 20.0;

/// Computes the continuous compact media pill width for a single-line Nusa lyric label in DIPs.
pub fn compute_compact_media_width(text_w_dip: f32) -> f32 {
    // Chrome overhead: left pad 8 + circular art 26 + art-text gap 10 + right pad 20 = 64.0 DIP.
    (text_w_dip.max(0.0) + 64.0).clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W)
}

pub const EXPANDED_W: f32 = 524.0;
pub const EXPANDED_H: f32 = 198.0;
pub const EXPANDED_RADIUS: f32 = 24.0;

pub const PEEK_W: f32 = 96.0;
pub const PEEK_MEDIA_W: f32 = 132.0;
pub const PEEK_H: f32 = 7.0;
pub const PEEK_MEDIA_H: f32 = 8.0;
pub const PEEK_RADIUS: f32 = 3.5;

pub const TOAST_W: f32 = 396.0;
pub const TOAST_H: f32 = 52.0;
pub const TOAST_RADIUS: f32 = 26.0;

pub const QUICK_ASK_W: f32 = 540.0;
pub const QUICK_ASK_H: f32 = 316.0;
pub const QUICK_ASK_RADIUS: f32 = 24.0;

pub const SHADOW_MARGIN: f32 = 16.0;
pub const HOVER_POP_W: f32 = 18.0;
pub const HOVER_POP_H: f32 = 6.0;
pub const OVERSHOOT_PAD: f32 = 34.0;
pub const TOP_MARGIN: f32 = 8.0;
/// Unified top padding inside the stage HWND so `hwnd.y == screen.top` for ALL `StageMode`s.
pub const TOP_PAD_NORMAL: f32 = TOP_MARGIN + SHADOW_MARGIN;

/// Explicit HWND stage size category to guarantee morphs are never clipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageMode {
    TightPeek,
    TightCompact,
    TightCompactMedia,
    FullStage,
    QuickAskStage,
    GameBarStage,
}

/// Logical DIP rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn empty() -> Self {
        Self::new(0.0, 0.0, 0.0, 0.0)
    }

    pub const fn right(self) -> f32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub const fn center_x(self) -> f32 {
        self.x + self.w * 0.5
    }

    pub const fn center_y(self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

/// Pill geometry in logical DIP coordinates inside the stage HWND.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillGeometry {
    pub rect: RectF,
    pub radius: f32,
}

/// Monitor work/screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

pub const fn state_pill_size_with_media(state: IslandState, has_media: bool) -> (f32, f32, f32) {
    match state {
        IslandState::Peek if has_media => (PEEK_MEDIA_W, PEEK_MEDIA_H, PEEK_MEDIA_H * 0.5),
        IslandState::Peek => (PEEK_W, PEEK_H, PEEK_RADIUS),
        IslandState::Compact if has_media => {
            (COMPACT_MEDIA_W, COMPACT_MEDIA_H, COMPACT_MEDIA_RADIUS)
        }
        IslandState::Compact => (COMPACT_W, COMPACT_H, COMPACT_RADIUS),
        IslandState::Expanded => (EXPANDED_W, EXPANDED_H, EXPANDED_RADIUS),
        IslandState::Onboarding => (EXPANDED_W, 216.0, EXPANDED_RADIUS),
        IslandState::QuickAsk => (QUICK_ASK_W, QUICK_ASK_H, QUICK_ASK_RADIUS),
        IslandState::GameBar => (GAMEBAR_W, GAMEBAR_H, GAMEBAR_RADIUS),
        IslandState::Toast => (TOAST_W, TOAST_H, TOAST_RADIUS),
        IslandState::AppLaunch => (APP_LAUNCH_FULL_W, APP_LAUNCH_FULL_H, APP_LAUNCH_FULL_RADIUS),
    }
}

pub const fn state_pill_size(state: IslandState) -> (f32, f32, f32) {
    state_pill_size_with_media(state, false)
}

pub const fn stage_size_for_mode(mode: StageMode) -> (f32, f32) {
    match mode {
        StageMode::TightPeek => (PEEK_MEDIA_W + 44.0, 26.0),
        StageMode::TightCompact => (
            COMPACT_W + 76.0 + HOVER_POP_W + SHADOW_MARGIN * 2.0,
            COMPACT_H + HOVER_POP_H + SHADOW_MARGIN * 2.0 + TOP_MARGIN,
        ),
        StageMode::TightCompactMedia => (
            COMPACT_MEDIA_MAX_W + HOVER_POP_W + SHADOW_MARGIN * 2.0,
            COMPACT_MEDIA_H + HOVER_POP_H + SHADOW_MARGIN * 2.0 + TOP_MARGIN,
        ),
        StageMode::FullStage => (
            EXPANDED_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0,
            EXPANDED_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0 + TOP_MARGIN,
        ),
        StageMode::QuickAskStage => (
            QUICK_ASK_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0,
            QUICK_ASK_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0 + TOP_MARGIN,
        ),
        StageMode::GameBarStage => (
            GAMEBAR_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0,
            GAMEBAR_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0 + TOP_MARGIN,
        ),
    }
}

pub const fn stage_size_dip(state: IslandState, settled: bool) -> (f32, f32) {
    if matches!(state, IslandState::GameBar) {
        return stage_size_for_mode(StageMode::GameBarStage);
    }
    if matches!(state, IslandState::QuickAsk) {
        return stage_size_for_mode(StageMode::QuickAskStage);
    }
    if !settled
        || matches!(
            state,
            IslandState::Expanded
                | IslandState::Onboarding
                | IslandState::Toast
                | IslandState::AppLaunch
        )
    {
        return stage_size_for_mode(StageMode::FullStage);
    }
    match state {
        IslandState::Peek => stage_size_for_mode(StageMode::TightPeek),
        IslandState::Compact => stage_size_for_mode(StageMode::TightCompact),
        IslandState::Expanded
        | IslandState::Onboarding
        | IslandState::Toast
        | IslandState::AppLaunch => stage_size_for_mode(StageMode::FullStage),
        IslandState::QuickAsk => stage_size_for_mode(StageMode::QuickAskStage),
        IslandState::GameBar => stage_size_for_mode(StageMode::GameBarStage),
    }
}

pub fn compute_target_pill(state: IslandState, stage_w: f32, top_pad: f32) -> PillGeometry {
    compute_target_pill_in_mode(state, false, stage_w, top_pad, 0.0)
}

/// Unified elastic hover pop-up delta `(dw, dh, dy)` shared by target and live pill geometry.
pub const fn hover_pop_delta(state: IslandState, hover_pop: f32) -> (f32, f32, f32) {
    match state {
        IslandState::Compact => (16.0 * hover_pop, 5.0 * hover_pop, 1.5 * hover_pop),
        IslandState::Peek => (8.0 * hover_pop, 1.5 * hover_pop, 0.0),
        IslandState::Expanded
        | IslandState::Onboarding
        | IslandState::QuickAsk
        | IslandState::GameBar
        | IslandState::Toast
        | IslandState::AppLaunch => (0.0, 0.0, 0.0),
    }
}

pub fn compute_target_pill_with_compact_w(
    state: IslandState,
    has_media: bool,
    compact_media_w: f32,
    stage_w: f32,
    top_pad: f32,
    hover_pop: f32,
) -> PillGeometry {
    if state == IslandState::Peek {
        let base_w = if has_media { PEEK_MEDIA_W } else { PEEK_W };
        let base_h = if has_media { PEEK_MEDIA_H } else { PEEK_H };
        let (dw, dh, _) = hover_pop_delta(state, hover_pop);
        let pw = base_w + dw;
        let ph = base_h + dh;
        let r = ph * 0.5;
        let x = ((stage_w - pw) * 0.5).max(0.0);
        return PillGeometry {
            rect: RectF::new(x, 2.0, pw, ph),
            radius: r,
        };
    }
    let (base_w, base_h, base_r) = match state {
        IslandState::Compact if has_media => (
            compact_media_w.clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W),
            COMPACT_MEDIA_H,
            COMPACT_MEDIA_RADIUS,
        ),
        _ => state_pill_size_with_media(state, has_media),
    };
    let (dw, dh, dy) = hover_pop_delta(state, hover_pop);
    let pw = (base_w + dw).max(16.0);
    let ph = (base_h + dh).max(16.0);
    let r = (base_r + dh * 0.5).clamp(0.0, pw.min(ph) * 0.5);
    let x = ((stage_w - pw) * 0.5).max(0.0);
    let y = (top_pad + dy).max(0.0);
    PillGeometry {
        rect: RectF::new(x, y, pw, ph),
        radius: r,
    }
}

pub fn compute_target_pill_in_mode(
    state: IslandState,
    has_media: bool,
    stage_w: f32,
    top_pad: f32,
    hover_pop: f32,
) -> PillGeometry {
    compute_target_pill_with_compact_w(
        state,
        has_media,
        COMPACT_MEDIA_W,
        stage_w,
        top_pad,
        hover_pop,
    )
}

pub fn compute_stage_bounds_for_mode(
    mode: StageMode,
    screen: ScreenRect,
    dpi_scale: f32,
    x_offset_dip: f32,
) -> (i32, i32, i32, i32) {
    let scale = dpi_scale.max(0.5);
    let (dip_w, dip_h) = stage_size_for_mode(mode);
    let phys_w = (dip_w * scale).round() as i32;
    let phys_h = (dip_h * scale).round() as i32;
    let center_x = screen.left + screen.width / 2 + (x_offset_dip * scale).round() as i32;
    let raw_x = center_x - phys_w / 2;
    let min_x = screen.left;
    let max_x = (screen.left + screen.width - phys_w).max(min_x);
    let x = raw_x.clamp(min_x, max_x);
    let y = screen.top;
    (x, y, phys_w.max(1), phys_h.max(1))
}

pub fn compute_stage_bounds(
    state: IslandState,
    settled: bool,
    screen: ScreenRect,
    dpi_scale: f32,
    x_offset_dip: f32,
) -> (i32, i32, i32, i32) {
    let mode = if state == IslandState::GameBar {
        StageMode::GameBarStage
    } else if state == IslandState::QuickAsk {
        StageMode::QuickAskStage
    } else if !settled
        || matches!(
            state,
            IslandState::Expanded
                | IslandState::Onboarding
                | IslandState::Toast
                | IslandState::AppLaunch
        )
    {
        StageMode::FullStage
    } else if state == IslandState::Peek {
        StageMode::TightPeek
    } else {
        StageMode::TightCompact
    };
    compute_stage_bounds_for_mode(mode, screen, dpi_scale, x_offset_dip)
}

pub fn rounded_rect_contains(rect: RectF, radius: f32, px: f32, py: f32) -> bool {
    if !rect.contains(px, py) {
        return false;
    }
    let r = radius.clamp(0.0, rect.w.min(rect.h) * 0.5);
    if r <= 0.0 {
        return true;
    }
    let inner_left = rect.x + r;
    let inner_right = rect.right() - r;
    let inner_top = rect.y + r;
    let inner_bottom = rect.bottom() - r;

    let dx = if px < inner_left {
        inner_left - px
    } else if px > inner_right {
        px - inner_right
    } else {
        0.0
    };
    let dy = if py < inner_top {
        inner_top - py
    } else if py > inner_bottom {
        py - inner_bottom
    } else {
        0.0
    };
    dx * dx + dy * dy <= r * r
}
