//! Layout constants, explicit StageMode sizing, and rounded-rect hit-testing.

use crate::productivity::{ClipboardFilter, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES};
use crate::state::IslandState;
use crate::theme::ThemeId;

pub const COMPACT_W: f32 = 216.0;
pub const COMPACT_H: f32 = 36.0;
pub const COMPACT_RADIUS: f32 = 18.0;

pub const COMPACT_MEDIA_MIN_W: f32 = 248.0;
pub const COMPACT_MEDIA_W: f32 = 296.0;
pub const COMPACT_MEDIA_MAX_W: f32 = 468.0;
pub const COMPACT_MEDIA_H: f32 = 42.0;
pub const COMPACT_MEDIA_RADIUS: f32 = 21.0;

/// Computes the quantized compact media pill width for a measured label width in DIPs.
pub fn compute_compact_media_width(text_w_dip: f32) -> f32 {
    // Chrome overhead: left pad 8 + artwork 26 + art-text gap 9 + text-bars gap 12
    // + 5 bars 24 + right pad 12 + safety slack 9 = 100.0 DIP.
    let raw = (text_w_dip.max(0.0) + 100.0).clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W);
    ((raw / 4.0).ceil() * 4.0).clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W)
}

pub const EXPANDED_W: f32 = 496.0;
pub const EXPANDED_H: f32 = 250.0;
pub const EXPANDED_RADIUS: f32 = 26.0;

pub const ORB_SIZE: f32 = 46.0;
pub const ORB_RADIUS: f32 = 23.0;

pub const TOAST_W: f32 = 360.0;
pub const TOAST_H: f32 = 52.0;
pub const TOAST_RADIUS: f32 = 26.0;

pub const SHADOW_MARGIN: f32 = 16.0;
pub const HOVER_POP_W: f32 = 18.0;
pub const HOVER_POP_H: f32 = 6.0;
pub const OVERSHOOT_PAD: f32 = 34.0;
pub const TOP_MARGIN: f32 = 8.0;

/// Explicit HWND stage size category to guarantee morphs are never clipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageMode {
    TightCompact,
    TightCompactMedia,
    TightOrb,
    FullStage,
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

/// Logical size of the pill for a given state and whether media is active.
pub const fn state_pill_size_with_media(state: IslandState, has_media: bool) -> (f32, f32, f32) {
    match state {
        IslandState::Compact if has_media => {
            (COMPACT_MEDIA_W, COMPACT_MEDIA_H, COMPACT_MEDIA_RADIUS)
        }
        IslandState::Compact => (COMPACT_W, COMPACT_H, COMPACT_RADIUS),
        IslandState::Expanded => (EXPANDED_W, EXPANDED_H, EXPANDED_RADIUS),
        IslandState::Orb => (ORB_SIZE, ORB_SIZE, ORB_RADIUS),
        IslandState::Toast => (TOAST_W, TOAST_H, TOAST_RADIUS),
    }
}

pub const fn state_pill_size(state: IslandState) -> (f32, f32, f32) {
    state_pill_size_with_media(state, false)
}

/// Logical stage dimensions for each explicit `StageMode`.
pub const fn stage_size_for_mode(mode: StageMode) -> (f32, f32) {
    match mode {
        StageMode::TightCompact => (
            COMPACT_W + HOVER_POP_W + SHADOW_MARGIN * 2.0,
            COMPACT_H + HOVER_POP_H + SHADOW_MARGIN * 2.0,
        ),
        StageMode::TightCompactMedia => (
            COMPACT_MEDIA_MAX_W + HOVER_POP_W + SHADOW_MARGIN * 2.0,
            COMPACT_MEDIA_H + HOVER_POP_H + SHADOW_MARGIN * 2.0,
        ),
        StageMode::TightOrb => (
            ORB_SIZE + 14.0 + SHADOW_MARGIN * 2.0,
            ORB_SIZE + 14.0 + SHADOW_MARGIN * 2.0,
        ),
        StageMode::FullStage => (
            EXPANDED_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0,
            EXPANDED_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0,
        ),
    }
}

pub const fn stage_size_dip(state: IslandState, settled: bool) -> (f32, f32) {
    if !settled || matches!(state, IslandState::Expanded | IslandState::Toast) {
        return stage_size_for_mode(StageMode::FullStage);
    }
    match state {
        IslandState::Compact => stage_size_for_mode(StageMode::TightCompact),
        IslandState::Orb => stage_size_for_mode(StageMode::TightOrb),
        IslandState::Expanded | IslandState::Toast => stage_size_for_mode(StageMode::FullStage),
    }
}

pub fn compute_target_pill(state: IslandState, stage_w: f32, top_pad: f32) -> PillGeometry {
    compute_target_pill_in_mode(state, false, stage_w, top_pad, 0.0)
}

/// Computes the target pill rectangle including media state, dynamic compact width, and hover pop.
pub fn compute_target_pill_with_compact_w(
    state: IslandState,
    has_media: bool,
    compact_media_w: f32,
    stage_w: f32,
    top_pad: f32,
    hover_pop: f32,
) -> PillGeometry {
    let (base_w, base_h, base_r) = match state {
        IslandState::Compact if has_media => (
            compact_media_w.clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W),
            COMPACT_MEDIA_H,
            COMPACT_MEDIA_RADIUS,
        ),
        _ => state_pill_size_with_media(state, has_media),
    };
    let (dw, dh, dy) = match state {
        IslandState::Compact => (16.0 * hover_pop, 5.0 * hover_pop, 1.5 * hover_pop),
        IslandState::Orb => (7.0 * hover_pop, 7.0 * hover_pop, 1.0 * hover_pop),
        IslandState::Expanded | IslandState::Toast => (0.0, 0.0, 0.0),
    };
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

/// Computes the target pill rectangle including media state and elastic hover pop-up scale.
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
    let y = screen.top + (TOP_MARGIN * scale).round() as i32;
    (x, y, phys_w.max(1), phys_h.max(1))
}

pub fn compute_stage_bounds(
    state: IslandState,
    settled: bool,
    screen: ScreenRect,
    dpi_scale: f32,
    x_offset_dip: f32,
) -> (i32, i32, i32, i32) {
    let mode = if !settled || matches!(state, IslandState::Expanded | IslandState::Toast) {
        StageMode::FullStage
    } else if state == IslandState::Orb {
        StageMode::TightOrb
    } else {
        StageMode::TightCompact
    };
    compute_stage_bounds_for_mode(mode, screen, dpi_scale, x_offset_dip)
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

/// Primary navigation tabs inside the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HubTab {
    #[default]
    Home,
    Clipboard,
    Shelf,
    Weather,
}

impl HubTab {
    pub const ALL: [HubTab; 4] = [
        HubTab::Home,
        HubTab::Clipboard,
        HubTab::Shelf,
        HubTab::Weather,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            HubTab::Home => "Inicio",
            HubTab::Clipboard => "Portapapeles",
            HubTab::Shelf => "Estante",
            HubTab::Weather => "Clima",
        }
    }
}

/// Interactive actions exposed inside the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedAction {
    SelectTab(HubTab),
    // Home
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    SetTheme(ThemeId),
    EnterOrb,
    DemoToast,
    Collapse,
    // Clipboard (usize = visible row index 0..CLIPBOARD_VISIBLE_ROWS)
    ClipSetFilter(ClipboardFilter),
    ClipToggleIncognito,
    ClipClearUnpinned,
    ClipCopy(usize),
    ClipTogglePin(usize),
    ClipSendToShelf(usize),
    ClipDelete(usize),
    // Shelf (usize = visible tile index 0..SHELF_VISIBLE_TILES)
    ShelfPaste,
    ShelfClearAll,
    ShelfRemove(usize),
    ShelfTile(usize),
    // Weather
    WeatherToggleUnit,
    WeatherRefresh,
}

/// Shared header layout (tab capsule + right status badge).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedHeaderLayout {
    pub capsule: RectF,
    pub tabs: [(HubTab, RectF); 4],
    pub badge: RectF,
}

impl ExpandedHeaderLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 16.0;
        let y = pill.y + 11.0;
        let h = 28.0;
        let cap_pad = 3.0;
        let gap = 3.0;
        let widths = [56.0, 96.0, 66.0, 58.0];
        let mut cx = pill.x + pad_x + cap_pad;
        let mut tabs = [(HubTab::Home, RectF::new(0.0, 0.0, 0.0, 0.0)); 4];
        for (i, tab) in HubTab::ALL.into_iter().enumerate() {
            let w = widths[i];
            tabs[i] = (tab, RectF::new(cx, y + cap_pad, w, h - cap_pad * 2.0));
            cx += w + gap;
        }
        let cap_w = cx - gap + cap_pad - (pill.x + pad_x);
        let capsule = RectF::new(pill.x + pad_x, y, cap_w, h);
        let badge_w = 134.0;
        let badge = RectF::new(pill.right() - pad_x - badge_w, y + 2.0, badge_w, 24.0);
        Self {
            capsule,
            tabs,
            badge,
        }
    }
}

/// Precomputed button rectangles inside the Home tab of the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedButtons {
    pub media_card: RectF,
    pub media_prev: RectF,
    pub media_play: RectF,
    pub media_next: RectF,
    pub theme_chips: [(ThemeId, RectF); 3],
    pub orb_btn: RectF,
    pub toast_btn: RectF,
    pub collapse_btn: RectF,
}

impl ExpandedButtons {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 16.0;
        let inner_w = pill.w - pad_x * 2.0;

        let media_card = RectF::new(pill.x + pad_x, pill.y + 48.0, inner_w, 90.0);
        let btn_s = 30.0;
        let btn_gap = 6.0;
        let btn_y = media_card.y + 22.0;
        let btn_right = media_card.right() - 12.0;
        let media_next = RectF::new(btn_right - btn_s, btn_y, btn_s, btn_s);
        let media_play = RectF::new(media_next.x - btn_gap - btn_s, btn_y, btn_s, btn_s);
        let media_prev = RectF::new(media_play.x - btn_gap - btn_s, btn_y, btn_s, btn_s);

        let gap = 8.0;
        let theme_y = pill.y + 150.0;
        let theme_h = 34.0;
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

        let act_y = pill.y + 194.0;
        let act_h = 38.0;
        let act_w = (inner_w - gap * 2.0) / 3.0;
        let orb_btn = RectF::new(pill.x + pad_x, act_y, act_w, act_h);
        let toast_btn = RectF::new(pill.x + pad_x + act_w + gap, act_y, act_w, act_h);
        let collapse_btn = RectF::new(pill.x + pad_x + (act_w + gap) * 2.0, act_y, act_w, act_h);

        Self {
            media_card,
            media_prev,
            media_play,
            media_next,
            theme_chips,
            orb_btn,
            toast_btn,
            collapse_btn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardRowRects {
    pub row_rect: RectF,
    pub pin_btn: RectF,
    pub shelf_btn: RectF,
    pub del_btn: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardLayout {
    pub filters: [(ClipboardFilter, RectF); 4],
    pub incognito_btn: RectF,
    pub clear_btn: RectF,
    pub rows: [ClipboardRowRects; CLIPBOARD_VISIBLE_ROWS],
}

impl ClipboardLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 16.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 48.0;
        let bar_h = 26.0;
        let widths = [48.0, 52.0, 60.0, 60.0];
        let mut fx = pill.x + pad_x;
        let mut filters = [(ClipboardFilter::All, RectF::new(0.0, 0.0, 0.0, 0.0)); 4];
        for (i, f) in ClipboardFilter::ALL.into_iter().enumerate() {
            filters[i] = (f, RectF::new(fx, bar_y, widths[i], bar_h));
            fx += widths[i] + 5.0;
        }
        let clear_w = 62.0;
        let incog_w = 78.0;
        let clear_btn = RectF::new(pill.right() - pad_x - clear_w, bar_y, clear_w, bar_h);
        let incognito_btn = RectF::new(clear_btn.x - 6.0 - incog_w, bar_y, incog_w, bar_h);

        let mut rows = [ClipboardRowRects {
            row_rect: RectF::new(0.0, 0.0, 0.0, 0.0),
            pin_btn: RectF::new(0.0, 0.0, 0.0, 0.0),
            shelf_btn: RectF::new(0.0, 0.0, 0.0, 0.0),
            del_btn: RectF::new(0.0, 0.0, 0.0, 0.0),
        }; CLIPBOARD_VISIBLE_ROWS];
        let row_h = 34.0;
        let row_gap = 5.0;
        let btn_s = 22.0;
        let btn_gap = 4.0;
        for (i, slot) in rows.iter_mut().enumerate() {
            let ry = pill.y + 82.0 + i as f32 * (row_h + row_gap);
            let row_rect = RectF::new(pill.x + pad_x, ry, inner_w, row_h);
            let by = ry + (row_h - btn_s) * 0.5;
            let del_btn = RectF::new(row_rect.right() - 7.0 - btn_s, by, btn_s, btn_s);
            let shelf_btn = RectF::new(del_btn.x - btn_gap - btn_s, by, btn_s, btn_s);
            let pin_btn = RectF::new(shelf_btn.x - btn_gap - btn_s, by, btn_s, btn_s);
            *slot = ClipboardRowRects {
                row_rect,
                pin_btn,
                shelf_btn,
                del_btn,
            };
        }
        Self {
            filters,
            incognito_btn,
            clear_btn,
            rows,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfTileRects {
    pub tile_rect: RectF,
    pub remove_btn: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfLayout {
    pub subtitle_rect: RectF,
    pub paste_btn: RectF,
    pub clear_btn: RectF,
    pub grid_rect: RectF,
    pub tiles: [ShelfTileRects; SHELF_VISIBLE_TILES],
}

impl ShelfLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 16.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 48.0;
        let bar_h = 26.0;
        let btn_w = 64.0;
        let clear_btn = RectF::new(pill.right() - pad_x - btn_w, bar_y, btn_w, bar_h);
        let paste_btn = RectF::new(clear_btn.x - 6.0 - btn_w, bar_y, btn_w, bar_h);
        let subtitle_rect = RectF::new(
            pill.x + pad_x,
            bar_y,
            (paste_btn.x - 10.0 - (pill.x + pad_x)).max(60.0),
            bar_h,
        );

        let grid_y = pill.y + 82.0;
        let grid_h = 150.0;
        let grid_rect = RectF::new(pill.x + pad_x, grid_y, inner_w, grid_h);
        let cols = 4;
        let gap = 8.0;
        let tile_w = (inner_w - gap * (cols - 1) as f32) / cols as f32;
        let tile_h = (grid_h - gap) / 2.0;
        let mut tiles = [ShelfTileRects {
            tile_rect: RectF::new(0.0, 0.0, 0.0, 0.0),
            remove_btn: RectF::new(0.0, 0.0, 0.0, 0.0),
        }; SHELF_VISIBLE_TILES];
        for (i, slot) in tiles.iter_mut().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let tx = grid_rect.x + c as f32 * (tile_w + gap);
            let ty = grid_rect.y + r as f32 * (tile_h + gap);
            let tile_rect = RectF::new(tx, ty, tile_w, tile_h);
            let remove_btn = RectF::new(tile_rect.right() - 20.0, tile_rect.y + 4.0, 16.0, 16.0);
            *slot = ShelfTileRects {
                tile_rect,
                remove_btn,
            };
        }
        Self {
            subtitle_rect,
            paste_btn,
            clear_btn,
            grid_rect,
            tiles,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherLayout {
    pub hero_rect: RectF,
    pub unit_btn: RectF,
    pub refresh_btn: RectF,
    pub hourly: [RectF; 6],
    pub daily: [RectF; 5],
}

impl WeatherLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 16.0;
        let inner_w = pill.w - pad_x * 2.0;
        let hero_rect = RectF::new(pill.x + pad_x, pill.y + 48.0, inner_w, 68.0);
        let refresh_btn = RectF::new(hero_rect.right() - 10.0 - 28.0, hero_rect.y + 10.0, 28.0, 26.0);
        let unit_btn = RectF::new(refresh_btn.x - 6.0 - 40.0, hero_rect.y + 10.0, 40.0, 26.0);

        let h_gap = 6.0;
        let h_w = (inner_w - h_gap * 5.0) / 6.0;
        let h_y = pill.y + 124.0;
        let h_h = 54.0;
        let mut hourly = [RectF::new(0.0, 0.0, 0.0, 0.0); 6];
        for (i, slot) in hourly.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (h_w + h_gap), h_y, h_w, h_h);
        }

        let d_gap = 6.0;
        let d_w = (inner_w - d_gap * 4.0) / 5.0;
        let d_y = pill.y + 186.0;
        let d_h = 48.0;
        let mut daily = [RectF::new(0.0, 0.0, 0.0, 0.0); 5];
        for (i, slot) in daily.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (d_w + d_gap), d_y, d_w, d_h);
        }

        Self {
            hero_rect,
            unit_btn,
            refresh_btn,
            hourly,
            daily,
        }
    }
}

/// Returns which action was clicked inside the expanded Home tab (legacy helper).
pub fn hit_test_expanded(pill: RectF, has_media: bool, px: f32, py: f32) -> Option<ExpandedAction> {
    hit_test_expanded_hub(pill, HubTab::Home, has_media, 0, 0, px, py)
}

/// Returns which action was clicked anywhere inside the 4-tab expanded hub.
#[allow(clippy::too_many_arguments)]
pub fn hit_test_expanded_hub(
    pill: RectF,
    tab: HubTab,
    has_media: bool,
    clip_visible_count: usize,
    shelf_visible_count: usize,
    px: f32,
    py: f32,
) -> Option<ExpandedAction> {
    let header = ExpandedHeaderLayout::for_pill(pill);
    for (id, r) in header.tabs {
        if rounded_rect_contains(r, 10.0, px, py) {
            return Some(ExpandedAction::SelectTab(id));
        }
    }

    match tab {
        HubTab::Home => {
            let btns = ExpandedButtons::for_pill(pill);
            if has_media {
                if rounded_rect_contains(btns.media_prev, 15.0, px, py) {
                    return Some(ExpandedAction::MediaPrev);
                }
                if rounded_rect_contains(btns.media_play, 15.0, px, py) {
                    return Some(ExpandedAction::MediaPlayPause);
                }
                if rounded_rect_contains(btns.media_next, 15.0, px, py) {
                    return Some(ExpandedAction::MediaNext);
                }
            }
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
        }
        HubTab::Clipboard => {
            let layout = ClipboardLayout::for_pill(pill);
            for (filter, r) in layout.filters {
                if rounded_rect_contains(r, 8.0, px, py) {
                    return Some(ExpandedAction::ClipSetFilter(filter));
                }
            }
            if rounded_rect_contains(layout.incognito_btn, 8.0, px, py) {
                return Some(ExpandedAction::ClipToggleIncognito);
            }
            if rounded_rect_contains(layout.clear_btn, 8.0, px, py) {
                return Some(ExpandedAction::ClipClearUnpinned);
            }
            for (i, rr) in layout
                .rows
                .iter()
                .enumerate()
                .take(clip_visible_count.min(CLIPBOARD_VISIBLE_ROWS))
            {
                if rounded_rect_contains(rr.del_btn, 6.0, px, py) {
                    return Some(ExpandedAction::ClipDelete(i));
                }
                if rounded_rect_contains(rr.shelf_btn, 6.0, px, py) {
                    return Some(ExpandedAction::ClipSendToShelf(i));
                }
                if rounded_rect_contains(rr.pin_btn, 6.0, px, py) {
                    return Some(ExpandedAction::ClipTogglePin(i));
                }
                if rounded_rect_contains(rr.row_rect, 9.0, px, py) {
                    return Some(ExpandedAction::ClipCopy(i));
                }
            }
        }
        HubTab::Shelf => {
            let layout = ShelfLayout::for_pill(pill);
            if rounded_rect_contains(layout.paste_btn, 8.0, px, py) {
                return Some(ExpandedAction::ShelfPaste);
            }
            if rounded_rect_contains(layout.clear_btn, 8.0, px, py) {
                return Some(ExpandedAction::ShelfClearAll);
            }
            for (i, tr) in layout
                .tiles
                .iter()
                .enumerate()
                .take(shelf_visible_count.min(SHELF_VISIBLE_TILES))
            {
                if rounded_rect_contains(tr.remove_btn, 8.0, px, py) {
                    return Some(ExpandedAction::ShelfRemove(i));
                }
                if rounded_rect_contains(tr.tile_rect, 11.0, px, py) {
                    return Some(ExpandedAction::ShelfTile(i));
                }
            }
        }
        HubTab::Weather => {
            let layout = WeatherLayout::for_pill(pill);
            if rounded_rect_contains(layout.unit_btn, 8.0, px, py) {
                return Some(ExpandedAction::WeatherToggleUnit);
            }
            if rounded_rect_contains(layout.refresh_btn, 8.0, px, py) {
                return Some(ExpandedAction::WeatherRefresh);
            }
        }
    }
    None
}
