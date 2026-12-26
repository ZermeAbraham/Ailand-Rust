//! Pure Rust core for Ailand Native: themes, spring physics, layout, hit-testing, and state.

pub mod layout;
pub mod motion;
pub mod state;
pub mod theme;

pub use layout::{
    compute_stage_bounds, compute_target_pill, hit_test_expanded, rounded_rect_contains,
    stage_size_dip, ExpandedAction, ExpandedButtons, PillGeometry, RectF, ScreenRect, COMPACT_H,
    COMPACT_RADIUS, COMPACT_W, EXPANDED_H, EXPANDED_RADIUS, EXPANDED_W, ORB_SIZE, SHADOW_MARGIN,
    TOAST_H, TOAST_RADIUS, TOAST_W, TOP_MARGIN,
};
pub use motion::{
    Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER, SPRING_ORB,
    SPRING_TOAST,
};
pub use state::{IslandModel, IslandState, ToastData};
pub use theme::{theme_spec, ColorRgba, ThemeId, ThemeSpec};
