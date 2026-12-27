//! Layout constants, explicit StageMode sizing, boxless Minimal Hub geometry, and hit-testing.

use crate::app_launch::{
    APP_LAUNCH_FULL_H, APP_LAUNCH_FULL_RADIUS, APP_LAUNCH_FULL_W,
};
use crate::gaming::{GAMEBAR_H, GAMEBAR_RADIUS, GAMEBAR_W};
use crate::productivity::{ClipboardFilter, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES};
use crate::settings::AppSettings;
use crate::state::IslandState;

pub const COMPACT_W: f32 = 152.0;
pub const COMPACT_H: f32 = 34.0;
pub const COMPACT_RADIUS: f32 = 17.0;

pub const COMPACT_MEDIA_MIN_W: f32 = 208.0;
pub const COMPACT_MEDIA_W: f32 = 280.0;
pub const COMPACT_MEDIA_MAX_W: f32 = 540.0;
pub const COMPACT_MEDIA_H: f32 = 40.0;
pub const COMPACT_MEDIA_RADIUS: f32 = 20.0;

/// Computes the quantized compact media pill width for a single-line Nusa lyric label in DIPs.
pub fn compute_compact_media_width(text_w_dip: f32) -> f32 {
    // Chrome overhead: left pad 8 + circular art 26 + art-text gap 10 + right pad 18 = 62.0 DIP.
    let raw = (text_w_dip.max(0.0) + 62.0).clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W);
    ((raw / 4.0).ceil() * 4.0).clamp(COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_MAX_W)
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
            IslandState::Expanded | IslandState::Onboarding | IslandState::Toast | IslandState::AppLaunch
        )
    {
        return stage_size_for_mode(StageMode::FullStage);
    }
    match state {
        IslandState::Peek => stage_size_for_mode(StageMode::TightPeek),
        IslandState::Compact => stage_size_for_mode(StageMode::TightCompact),
        IslandState::Expanded | IslandState::Onboarding | IslandState::Toast | IslandState::AppLaunch => {
            stage_size_for_mode(StageMode::FullStage)
        }
        IslandState::QuickAsk => stage_size_for_mode(StageMode::QuickAskStage),
        IslandState::GameBar => stage_size_for_mode(StageMode::GameBarStage),
    }
}

pub fn compute_target_pill(state: IslandState, stage_w: f32, top_pad: f32) -> PillGeometry {
    compute_target_pill_in_mode(state, false, stage_w, top_pad, 0.0)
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
        let pw = base_w + 8.0 * hover_pop;
        let ph = base_h + 1.5 * hover_pop;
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
    let (dw, dh, dy) = match state {
        IslandState::Compact => (14.0 * hover_pop, 4.0 * hover_pop, 1.5 * hover_pop),
        IslandState::Peek
        | IslandState::Expanded
        | IslandState::Onboarding
        | IslandState::QuickAsk
        | IslandState::GameBar
        | IslandState::Toast
        | IslandState::AppLaunch => (0.0, 0.0, 0.0),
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
    // Always anchor stage HWND at screen.top so Compact <-> Peek NEVER teleports vertically.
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
    } else if !settled
        || matches!(
            state,
            IslandState::Expanded | IslandState::Toast | IslandState::AppLaunch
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

/// Primary navigation tabs inside the minimal expanded hub.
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

    pub const fn step(self, delta: i32) -> Self {
        let idx = match self {
            HubTab::Home => 0i32,
            HubTab::Clipboard => 1i32,
            HubTab::Shelf => 2i32,
            HubTab::Weather => 3i32,
        };
        match (idx + delta).rem_euclid(4) {
            0 => HubTab::Home,
            1 => HubTab::Clipboard,
            2 => HubTab::Shelf,
            _ => HubTab::Weather,
        }
    }
}

/// Interactive actions exposed inside the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedAction {
    SelectTab(HubTab),
    OpenGameBar,
    OpenSettings,
    // Home (Boxless Split Canvas)
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaFocusApp,
    MediaSeek(u16), // 0..=1000 ratio
    HomeWeatherClick,
    HomeOpenShelf,
    HomeOpenClipboard,
    HomeCopyRecentClip,
    HomeRecentClipToShelf,
    HomeDismissRecentClip,
    // Clipboard
    ClipSetFilter(ClipboardFilter),
    ClipToggleIncognito,
    ClipClearUnpinned,
    ClipCopy(usize),
    ClipTogglePin(usize),
    ClipSendToShelf(usize),
    ClipDelete(usize),
    // Shelf
    ShelfDragAll,
    ShelfCompressZip,
    ShelfPaste,
    ShelfClearAll,
    ShelfRemove(usize),
    ShelfTile(usize),
    // Weather
    WeatherToggleUnit,
    WeatherRefresh,
}

/// Returns the visible Minimal Hub tabs honoring enabled modules in `AppSettings`.
pub fn visible_hub_tabs(settings: &AppSettings) -> Vec<HubTab> {
    let mut tabs = Vec::with_capacity(4);
    tabs.push(HubTab::Home);
    if settings.mod_clipboard {
        tabs.push(HubTab::Clipboard);
    }
    if settings.mod_shelf {
        tabs.push(HubTab::Shelf);
    }
    if settings.mod_weather {
        tabs.push(HubTab::Weather);
    }
    tabs
}

/// Borderless header layout matching Python `MinimalHubWidget`: dynamic text tabs + 2 icon buttons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedHeaderLayout {
    pub header_band: RectF,
    pub tabs: [(HubTab, RectF); 4],
    pub tab_count: usize,
    pub gamebar_btn: RectF,
    pub settings_btn: RectF,
}

impl ExpandedHeaderLayout {
    pub fn active_tabs(&self) -> &[(HubTab, RectF)] {
        &self.tabs[..self.tab_count]
    }

    pub fn for_pill(pill: RectF) -> Self {
        Self::for_pill_with_settings(pill, &AppSettings::default())
    }

    pub fn for_pill_with_settings(pill: RectF, settings: &AppSettings) -> Self {
        let pad_x = 18.0;
        let y = pill.y + 10.0;
        let h = 26.0;
        let mut cx = pill.x + pad_x;
        let mut tabs = [(HubTab::Home, RectF::empty()); 4];
        let mut count = 0usize;
        for tab in HubTab::ALL {
            let show = match tab {
                HubTab::Home => true,
                HubTab::Clipboard => settings.mod_clipboard,
                HubTab::Shelf => settings.mod_shelf,
                HubTab::Weather => settings.mod_weather,
            };
            if !show {
                continue;
            }
            let w = match tab {
                HubTab::Home => 46.0,
                HubTab::Clipboard => 88.0,
                HubTab::Shelf => 56.0,
                HubTab::Weather => 44.0,
            };
            tabs[count] = (tab, RectF::new(cx, y, w, h));
            cx += w + 10.0;
            count += 1;
        }
        let icon_s = 26.0;
        let icon_gap = 6.0;
        let settings_btn = RectF::new(pill.right() - pad_x - icon_s, y, icon_s, icon_s);
        let gamebar_btn = RectF::new(settings_btn.x - icon_gap - icon_s, y, icon_s, icon_s);
        let header_band = RectF::new(pill.x, pill.y, pill.w, 42.0);
        Self {
            header_band,
            tabs,
            tab_count: count,
            gamebar_btn,
            settings_btn,
        }
    }
}

/// Boxless split-canvas Home layout (`Left: Media or Clock | Hairline | Right: Weather & Quick Pills`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedButtons {
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    pub cover_rect: RectF,
    pub seek_bar: RectF,
    pub media_prev: RectF,
    pub media_play: RectF,
    pub media_next: RectF,
    pub weather_box: RectF,
    pub right_pill_top: RectF,
    pub right_pill_bottom: RectF,
    pub clip_shelf_btn: RectF,
    pub clip_close_btn: RectF,
}

impl ExpandedButtons {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let divider_x = (pill.x + pill.w * 0.61).round();
        let divider_top = pill.y + 54.0;
        let divider_bottom = pill.bottom() - 20.0;

        let cover_s = 78.0;
        let cover_rect = RectF::new(
            pill.x + pad_x,
            pill.y + 44.0 + (pill.h - 58.0 - cover_s) * 0.5,
            cover_s,
            cover_s,
        );
        let info_x = cover_rect.right() + 13.0;
        let info_w = (divider_x - 16.0 - info_x).max(80.0);
        let seek_bar = RectF::new(info_x, cover_rect.y + 40.0, info_w, 14.0);

        let ctrl_y = cover_rect.bottom() - 29.0;
        let media_prev = RectF::new(info_x - 2.0, ctrl_y + 3.0, 26.0, 26.0);
        let media_play = RectF::new(media_prev.right() + 6.0, ctrl_y, 32.0, 32.0);
        let media_next = RectF::new(media_play.right() + 6.0, ctrl_y + 3.0, 26.0, 26.0);

        let rx = divider_x + 16.0;
        let rw = (pill.right() - pad_x - rx).max(96.0);
        let weather_box = RectF::new(rx, pill.y + 54.0, rw, 34.0);
        let right_pill_top = RectF::new(rx, pill.y + 98.0, rw, 30.0);
        let right_pill_bottom = RectF::new(rx, pill.y + 136.0, rw, 28.0);
        let clip_close_btn = RectF::new(right_pill_bottom.right() - 22.0, right_pill_bottom.y + 5.0, 18.0, 18.0);
        let clip_shelf_btn = RectF::new(clip_close_btn.x - 36.0, right_pill_bottom.y + 5.0, 34.0, 18.0);

        Self {
            divider_x,
            divider_top,
            divider_bottom,
            cover_rect,
            seek_bar,
            media_prev,
            media_play,
            media_next,
            weather_box,
            right_pill_top,
            right_pill_bottom,
            clip_shelf_btn,
            clip_close_btn,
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
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 44.0;
        let bar_h = 22.0;
        let widths = [38.0, 44.0, 52.0, 52.0];
        let mut fx = pill.x + pad_x;
        let mut filters = [(ClipboardFilter::All, RectF::empty()); 4];
        for (i, f) in ClipboardFilter::ALL.into_iter().enumerate() {
            filters[i] = (f, RectF::new(fx, bar_y, widths[i], bar_h));
            fx += widths[i] + 6.0;
        }
        let clear_w = 56.0;
        let incog_w = 68.0;
        let clear_btn = RectF::new(pill.right() - pad_x - clear_w, bar_y, clear_w, bar_h);
        let incognito_btn = RectF::new(clear_btn.x - 6.0 - incog_w, bar_y, incog_w, bar_h);

        let mut rows = [ClipboardRowRects {
            row_rect: RectF::empty(),
            pin_btn: RectF::empty(),
            shelf_btn: RectF::empty(),
            del_btn: RectF::empty(),
        }; CLIPBOARD_VISIBLE_ROWS];
        let row_h = 34.0;
        let row_gap = 4.0;
        let btn_s = 22.0;
        let btn_gap = 4.0;
        for (i, slot) in rows.iter_mut().enumerate() {
            let ry = pill.y + 72.0 + i as f32 * (row_h + row_gap);
            let row_rect = RectF::new(pill.x + pad_x, ry, inner_w, row_h);
            let by = ry + (row_h - btn_s) * 0.5;
            let del_btn = RectF::new(row_rect.right() - 4.0 - btn_s, by, btn_s, btn_s);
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
    pub drag_all_btn: RectF,
    pub zip_btn: RectF,
    pub paste_btn: RectF,
    pub clear_btn: RectF,
    pub grid_rect: RectF,
    pub tiles: [ShelfTileRects; SHELF_VISIBLE_TILES],
}

impl ShelfLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 44.0;
        let bar_h = 22.0;
        let gap_btn = 5.0;
        let clear_btn = RectF::new(pill.right() - pad_x - 50.0, bar_y, 50.0, bar_h);
        let paste_btn = RectF::new(clear_btn.x - gap_btn - 48.0, bar_y, 48.0, bar_h);
        let zip_btn = RectF::new(paste_btn.x - gap_btn - 40.0, bar_y, 40.0, bar_h);
        let drag_all_btn = RectF::new(zip_btn.x - gap_btn - 54.0, bar_y, 54.0, bar_h);
        let subtitle_rect = RectF::new(
            pill.x + pad_x,
            bar_y,
            (drag_all_btn.x - 8.0 - (pill.x + pad_x)).max(60.0),
            bar_h,
        );

        let grid_y = pill.y + 74.0;
        let grid_h = 108.0;
        let grid_rect = RectF::new(pill.x + pad_x, grid_y, inner_w, grid_h);
        let cols = SHELF_VISIBLE_TILES;
        let gap = 8.0;
        let tile_w = (inner_w - gap * (cols - 1) as f32) / cols as f32;
        let mut tiles = [ShelfTileRects {
            tile_rect: RectF::empty(),
            remove_btn: RectF::empty(),
        }; SHELF_VISIBLE_TILES];
        for (i, slot) in tiles.iter_mut().enumerate() {
            let tx = grid_rect.x + i as f32 * (tile_w + gap);
            let tile_rect = RectF::new(tx, grid_y, tile_w, grid_h);
            let remove_btn = RectF::new(tile_rect.right() - 20.0, tile_rect.y + 4.0, 16.0, 16.0);
            *slot = ShelfTileRects {
                tile_rect,
                remove_btn,
            };
        }
        Self {
            subtitle_rect,
            drag_all_btn,
            zip_btn,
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
    pub sep1_y: f32,
    pub hourly: [RectF; 6],
    pub sep2_y: f32,
    pub daily: [RectF; 5],
}

impl WeatherLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let hero_rect = RectF::new(pill.x + pad_x, pill.y + 44.0, inner_w, 52.0);
        let refresh_btn = RectF::new(hero_rect.right() - 26.0, hero_rect.y + 12.0, 26.0, 24.0);
        let unit_btn = RectF::new(refresh_btn.x - 6.0 - 38.0, hero_rect.y + 12.0, 38.0, 24.0);

        let sep1_y = pill.y + 99.0;
        let h_gap = 4.0;
        let h_w = (inner_w - h_gap * 5.0) / 6.0;
        let h_y = pill.y + 104.0;
        let h_h = 40.0;
        let mut hourly = [RectF::empty(); 6];
        for (i, slot) in hourly.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (h_w + h_gap), h_y, h_w, h_h);
        }

        let sep2_y = pill.y + 148.0;
        let d_gap = 4.0;
        let d_w = (inner_w - d_gap * 4.0) / 5.0;
        let d_y = pill.y + 153.0;
        let d_h = 34.0;
        let mut daily = [RectF::empty(); 5];
        for (i, slot) in daily.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (d_w + d_gap), d_y, d_w, d_h);
        }

        Self {
            hero_rect,
            unit_btn,
            refresh_btn,
            sep1_y,
            hourly,
            sep2_y,
            daily,
        }
    }
}

pub fn hit_test_expanded(pill: RectF, has_media: bool, px: f32, py: f32) -> Option<ExpandedAction> {
    hit_test_expanded_hub(pill, HubTab::Home, has_media, false, 0, 0, px, py)
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test_expanded_hub(
    pill: RectF,
    tab: HubTab,
    has_media: bool,
    has_recent_clip: bool,
    clip_visible_count: usize,
    shelf_visible_count: usize,
    px: f32,
    py: f32,
) -> Option<ExpandedAction> {
    hit_test_expanded_hub_with_settings(
        pill,
        tab,
        has_media,
        has_recent_clip,
        clip_visible_count,
        shelf_visible_count,
        &AppSettings::default(),
        px,
        py,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test_expanded_hub_with_settings(
    pill: RectF,
    tab: HubTab,
    has_media: bool,
    has_recent_clip: bool,
    clip_visible_count: usize,
    shelf_visible_count: usize,
    settings: &AppSettings,
    px: f32,
    py: f32,
) -> Option<ExpandedAction> {
    let header = ExpandedHeaderLayout::for_pill_with_settings(pill, settings);
    for &(id, r) in header.active_tabs() {
        if r.contains(px, py) {
            return Some(ExpandedAction::SelectTab(id));
        }
    }
    if rounded_rect_contains(header.gamebar_btn, 13.0, px, py) {
        return Some(ExpandedAction::OpenGameBar);
    }
    if rounded_rect_contains(header.settings_btn, 13.0, px, py) {
        return Some(ExpandedAction::OpenSettings);
    }

    match tab {
        HubTab::Home => {
            let btns = ExpandedButtons::for_pill(pill);
            if has_media {
                if rounded_rect_contains(btns.cover_rect, 12.0, px, py) {
                    return Some(ExpandedAction::MediaFocusApp);
                }
                if btns.seek_bar.contains(px, py) {
                    let ratio = ((px - btns.seek_bar.x) / btns.seek_bar.w.max(1.0)).clamp(0.0, 1.0);
                    return Some(ExpandedAction::MediaSeek((ratio * 1000.0).round() as u16));
                }
                if rounded_rect_contains(btns.media_prev, 13.0, px, py) {
                    return Some(ExpandedAction::MediaPrev);
                }
                if rounded_rect_contains(btns.media_play, 16.0, px, py) {
                    return Some(ExpandedAction::MediaPlayPause);
                }
                if rounded_rect_contains(btns.media_next, 13.0, px, py) {
                    return Some(ExpandedAction::MediaNext);
                }
                if settings.mod_weather && btns.weather_box.contains(px, py) {
                    return Some(ExpandedAction::HomeWeatherClick);
                }
                if settings.mod_shelf && rounded_rect_contains(btns.right_pill_top, 14.0, px, py) {
                    return Some(ExpandedAction::HomeOpenShelf);
                }
                if has_recent_clip && settings.mod_clipboard {
                    if rounded_rect_contains(btns.clip_close_btn, 9.0, px, py) {
                        return Some(ExpandedAction::HomeDismissRecentClip);
                    }
                    if settings.mod_shelf && rounded_rect_contains(btns.clip_shelf_btn, 7.0, px, py) {
                        return Some(ExpandedAction::HomeRecentClipToShelf);
                    }
                    if rounded_rect_contains(btns.right_pill_bottom, 13.0, px, py) {
                        return Some(ExpandedAction::HomeCopyRecentClip);
                    }
                } else if settings.mod_clipboard
                    && rounded_rect_contains(btns.right_pill_bottom, 13.0, px, py)
                {
                    return Some(ExpandedAction::HomeOpenClipboard);
                }
            } else {
                if settings.mod_weather && btns.weather_box.contains(px, py) {
                    return Some(ExpandedAction::HomeWeatherClick);
                }
                if rounded_rect_contains(btns.right_pill_top, 14.0, px, py) {
                    return Some(ExpandedAction::OpenGameBar);
                }
                if settings.mod_clipboard
                    && rounded_rect_contains(btns.right_pill_bottom, 13.0, px, py)
                {
                    return Some(ExpandedAction::HomeOpenClipboard);
                }
                // Idle recent clip bar sits at left bottom under clock
                let idle_clip = RectF::new(
                    pill.x + 18.0,
                    pill.bottom() - 48.0,
                    btns.divider_x - 16.0 - (pill.x + 18.0),
                    26.0,
                );
                if has_recent_clip && rounded_rect_contains(idle_clip, 13.0, px, py) {
                    let close_r = RectF::new(idle_clip.right() - 22.0, idle_clip.y + 4.0, 18.0, 18.0);
                    let shelf_r = RectF::new(close_r.x - 36.0, idle_clip.y + 4.0, 34.0, 18.0);
                    if rounded_rect_contains(close_r, 9.0, px, py) {
                        return Some(ExpandedAction::HomeDismissRecentClip);
                    }
                    if rounded_rect_contains(shelf_r, 7.0, px, py) {
                        return Some(ExpandedAction::HomeRecentClipToShelf);
                    }
                    return Some(ExpandedAction::HomeCopyRecentClip);
                }
            }
        }
        HubTab::Clipboard => {
            let layout = ClipboardLayout::for_pill(pill);
            for (filter, r) in layout.filters {
                if r.contains(px, py) {
                    return Some(ExpandedAction::ClipSetFilter(filter));
                }
            }
            if rounded_rect_contains(layout.incognito_btn, 10.0, px, py) {
                return Some(ExpandedAction::ClipToggleIncognito);
            }
            if rounded_rect_contains(layout.clear_btn, 10.0, px, py) {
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
                if rr.row_rect.contains(px, py) {
                    return Some(ExpandedAction::ClipCopy(i));
                }
            }
        }
        HubTab::Shelf => {
            let layout = ShelfLayout::for_pill(pill);
            if rounded_rect_contains(layout.drag_all_btn, 10.0, px, py) {
                return Some(ExpandedAction::ShelfDragAll);
            }
            if rounded_rect_contains(layout.zip_btn, 10.0, px, py) {
                return Some(ExpandedAction::ShelfCompressZip);
            }
            if rounded_rect_contains(layout.paste_btn, 10.0, px, py) {
                return Some(ExpandedAction::ShelfPaste);
            }
            if rounded_rect_contains(layout.clear_btn, 10.0, px, py) {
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
            if rounded_rect_contains(layout.unit_btn, 10.0, px, py) {
                return Some(ExpandedAction::WeatherToggleUnit);
            }
            if rounded_rect_contains(layout.refresh_btn, 10.0, px, py) {
                return Some(ExpandedAction::WeatherRefresh);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_tabs_and_header_hide_disabled_modules() {
        let mut settings = AppSettings::default();
        assert_eq!(
            visible_hub_tabs(&settings),
            vec![HubTab::Home, HubTab::Clipboard, HubTab::Shelf, HubTab::Weather]
        );
        settings.mod_weather = false;
        settings.mod_clipboard = false;
        assert_eq!(visible_hub_tabs(&settings), vec![HubTab::Home, HubTab::Shelf]);

        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let hdr = ExpandedHeaderLayout::for_pill_with_settings(pill, &settings);
        assert_eq!(hdr.active_tabs().len(), 2);
        assert_eq!(hdr.active_tabs()[0].0, HubTab::Home);
        assert_eq!(hdr.active_tabs()[1].0, HubTab::Shelf);
    }
}
