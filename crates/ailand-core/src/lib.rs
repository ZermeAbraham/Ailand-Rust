//! Pure Rust core for Ailand Native: themes, media, spring physics, layout, and state.

pub mod layout;
pub mod media;
pub mod motion;
pub mod state;
pub mod theme;

pub use layout::{
    compute_compact_media_width, compute_stage_bounds, compute_stage_bounds_for_mode,
    compute_target_pill, compute_target_pill_in_mode, compute_target_pill_with_compact_w,
    hit_test_expanded, rounded_rect_contains, stage_size_dip, stage_size_for_mode, ExpandedAction,
    ExpandedButtons, PillGeometry, RectF, ScreenRect, StageMode, COMPACT_H, COMPACT_MEDIA_H,
    COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_RADIUS, COMPACT_MEDIA_W,
    COMPACT_RADIUS, COMPACT_W, EXPANDED_H, EXPANDED_RADIUS, EXPANDED_W, HOVER_POP_H, HOVER_POP_W,
    ORB_SIZE, OVERSHOOT_PAD, SHADOW_MARGIN, TOAST_H, TOAST_RADIUS, TOAST_W, TOP_MARGIN,
};
pub use media::{
    active_lyric_at, build_aura_wash, extract_aura_palette, extract_dominant_color,
    extract_json_string_field, format_duration_ms, parse_lrc, LyricLine, MediaArtwork,
    MediaCommand, MediaSnapshot,
};
pub use motion::{
    Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_HOVER,
    SPRING_HOVER_POP, SPRING_LYRIC_GLIDE, SPRING_ORB, SPRING_TOAST,
};
pub use state::{IslandModel, IslandState, ToastData};
pub use theme::{theme_spec, ColorRgba, ThemeId, ThemeSpec};
