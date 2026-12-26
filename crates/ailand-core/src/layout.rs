//! Layout constants, dynamic stage sizing, and rounded-rect hit-testing.

use crate::state::IslandState;
use crate::theme::ThemeId;

pub const COMPACT_W: f32 = 216.0;
pub const COMPACT_H: f32 = 38.0;
pub const COMPACT_RADIUS: f32 = 19.0;

pub const EXPANDED_W: f32 = 480.0;
pub const EXPANDED_H: f32 = 216.0;
pub const EXPANDED_RADIUS: f32 = 26.0;

pub const ORB_SIZE: f32 = 46.0;
pub const ORB_RADIUS: f32 = 23.0;

pub const TOAST_W: f32 = 360.0;
pub const TOAST_H: f32 = 52.0;
pub const TOAST_RADIUS: f32 = 26.0;

pub const SHADOW_MARGIN: f32 = 14.0;
pub const TOP_MARGIN: f32 = 8.0;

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

/// Logical size of the pill for a given state.
pub const fn state_pill_size(state: IslandState) -> (f32, f32, f32) {
    match state {
        IslandState::Compact => (COMPACT_W, COMPACT_H, COMPACT_RADIUS),
        IslandState::Expanded => (EXPANDED_W, EXPANDED_H, EXPANDED_RADIUS),
        IslandState::Orb => (ORB_SIZE, ORB_SIZE, ORB_RADIUS),
        IslandState::Toast => (TOAST_W, TOAST_H, TOAST_RADIUS),
    }
}

/// Maximum stage dimensions in logical DIPs (used while expanded, showing toast, or morphing).
pub const fn max_stage_size_dip() -> (f32, f32) {
    (
        EXPANDED_W + SHADOW_MARGIN * 2.0,
        EXPANDED_H + SHADOW_MARGIN * 2.0,
    )
}

/// Tight stage dimensions in logical DIPs for a settled compact or orb state.
pub const fn stage_size_dip(state: IslandState, settled: bool) -> (f32, f32) {
    if !settled || matches!(state, IslandState::Expanded | IslandState::Toast) {
        return max_stage_size_dip();
    }
    let (pw, ph, _) = state_pill_size(state);
    (pw + SHADOW_MARGIN * 2.0, ph + SHADOW_MARGIN * 2.0)
}

/// Computes the target pill rectangle centered horizontally within `stage_w`.
pub fn compute_target_pill(state: IslandState, stage_w: f32, top_pad: f32) -> PillGeometry {
    let (pw, ph, r) = state_pill_size(state);
    let x = ((stage_w - pw) * 0.5).max(0.0);
    PillGeometry {
        rect: RectF::new(x, top_pad, pw, ph),
        radius: r,
    }
}

/// Computes physical window bounds `(x, y, width, height)` for the stage HWND.
pub fn compute_stage_bounds(
    state: IslandState,
    settled: bool,
    screen: ScreenRect,
    dpi_scale: f32,
    x_offset_dip: f32,
) -> (i32, i32, i32, i32) {
    let scale = dpi_scale.max(0.5);
    let (dip_w, dip_h) = stage_size_dip(state, settled);
    let phys_w = (dip_w * scale).round() as i32;
    let phys_h = (dip_h * scale).round() as i32;
    let center_x = screen.left + screen.width / 2 + (x_offset_dip * scale).round() as i32;
    let raw_x = center_x - phys_w / 2;
    let min_x = screen.left;
    let max_x = (screen.left + screen.width - phys_w).max(min_x);
    let x = raw_x.clamp(min_x, max_x);
    let y = screen.top + (TOP_MARGIN * scale).round() as i32;
    (x, y, phys_w.max(1), phys_h.max(1))
}

/// Exact hit-test against a rounded rectangle.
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

/// Interactive actions exposed inside the expanded Milestone 0 panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedAction {
    SetTheme(ThemeId),
    EnterOrb,
    DemoToast,
    Collapse,
}

/// Precomputed button rectangles inside the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedButtons {
    pub theme_chips: [(ThemeId, RectF); 3],
    pub orb_btn: RectF,
    pub toast_btn: RectF,
    pub collapse_btn: RectF,
}

impl ExpandedButtons {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;

        // Theme chips row
        let theme_y = pill.y + 124.0;
        let theme_h = 30.0;
        let gap = 8.0;
        let chip_w = (inner_w - gap * 2.0) / 3.0;
        let theme_chips = [
            (
                ThemeId::LiquidGlass,
                RectF::new(pill.x + pad_x, theme_y, chip_w, theme_h),
            ),
            (
                ThemeId::AlbumAura,
                RectF::new(pill.x + pad_x + chip_w + gap, theme_y, chip_w, theme_h),
            ),
            (
                ThemeId::OledPure,
                RectF::new(
                    pill.x + pad_x + (chip_w + gap) * 2.0,
                    theme_y,
                    chip_w,
                    theme_h,
                ),
            ),
        ];

        // Action chips row
        let act_y = pill.y + 166.0;
        let act_h = 32.0;
        let act_w = (inner_w - gap * 2.0) / 3.0;
        let orb_btn = RectF::new(pill.x + pad_x, act_y, act_w, act_h);
        let toast_btn = RectF::new(pill.x + pad_x + act_w + gap, act_y, act_w, act_h);
        let collapse_btn = RectF::new(pill.x + pad_x + (act_w + gap) * 2.0, act_y, act_w, act_h);

        Self {
            theme_chips,
            orb_btn,
            toast_btn,
            collapse_btn,
        }
    }
}

/// Returns which action was clicked inside the expanded hub, if any.
pub fn hit_test_expanded(pill: RectF, px: f32, py: f32) -> Option<ExpandedAction> {
    let btns = ExpandedButtons::for_pill(pill);
    for (id, r) in btns.theme_chips {
        if rounded_rect_contains(r, 10.0, px, py) {
            return Some(ExpandedAction::SetTheme(id));
        }
    }
    if rounded_rect_contains(btns.orb_btn, 10.0, px, py) {
        return Some(ExpandedAction::EnterOrb);
    }
    if rounded_rect_contains(btns.toast_btn, 10.0, px, py) {
        return Some(ExpandedAction::DemoToast);
    }
    if rounded_rect_contains(btns.collapse_btn, 10.0, px, py) {
        return Some(ExpandedAction::Collapse);
    }
    None
}
