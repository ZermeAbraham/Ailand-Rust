//! Layout constants, explicit `StageMode` sizing, boxless Minimal Hub geometry, and hit-testing.

mod geometry;
mod hit_test;
mod hub;
mod hub_tabs;

pub use geometry::{
    compute_compact_media_width, compute_stage_bounds, compute_stage_bounds_for_mode,
    compute_target_pill, compute_target_pill_in_mode, compute_target_pill_with_compact_w,
    hover_pop_delta, rounded_rect_contains, stage_size_dip, stage_size_for_mode, state_pill_size,
    state_pill_size_with_media, PillGeometry, RectF, ScreenRect, StageMode, COMPACT_H,
    COMPACT_MEDIA_H, COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_RADIUS,
    COMPACT_MEDIA_W, COMPACT_RADIUS, COMPACT_W, EXPANDED_H, EXPANDED_RADIUS, EXPANDED_W,
    HOVER_POP_H, HOVER_POP_W, OVERSHOOT_PAD, PEEK_H, PEEK_MEDIA_H, PEEK_MEDIA_W, PEEK_RADIUS,
    PEEK_W, QUICK_ASK_H, QUICK_ASK_RADIUS, QUICK_ASK_W, SHADOW_MARGIN, TOAST_H, TOAST_RADIUS,
    TOAST_W, TOP_MARGIN, TOP_PAD_NORMAL,
};
pub use hit_test::{
    hit_test_expanded, hit_test_expanded_hub, hit_test_expanded_hub_ex,
    hit_test_expanded_hub_full, hit_test_expanded_hub_with_settings,
};
pub use hub::{
    visible_hub_tabs, ClipboardLayout, ClipboardRowRects, ExpandedAction, ExpandedButtons,
    ExpandedHeaderLayout, HubTab, ShelfLayout, ShelfTileRects, WeatherLayout,
};
