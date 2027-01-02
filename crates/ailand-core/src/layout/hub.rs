//! Minimal Hub tabs, actions, and per-tab layout geometry.

pub use super::hub_tabs::{
    ClipboardLayout, ClipboardRowRects, ShelfLayout, ShelfTileRects, WeatherLayout,
};
use crate::productivity::ClipboardFilter;
use crate::settings::ModuleFlags;

use super::geometry::RectF;

/// Primary navigation tabs inside the minimal expanded hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HubTab {
    #[default]
    Home,
    Clipboard,
    Shelf,
    Weather,
    Vault,
    Discord,
    Timer,
}

impl HubTab {
    pub const ALL: [HubTab; 7] = [
        HubTab::Home,
        HubTab::Clipboard,
        HubTab::Shelf,
        HubTab::Weather,
        HubTab::Vault,
        HubTab::Discord,
        HubTab::Timer,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            HubTab::Home => "Inicio",
            HubTab::Clipboard => "Portapapeles",
            HubTab::Shelf => "Estante",
            HubTab::Weather => "Clima",
            HubTab::Vault => "Vault",
            HubTab::Discord => "Discord",
            HubTab::Timer => "Timer",
        }
    }
}

/// Interactive actions exposed inside the expanded hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedAction {
    SelectTab(HubTab),
    OpenGameBar,
    OpenSettings,
    ToggleMicMute,
    // Home (Boxless Split Canvas)
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaFocusApp,
    MediaNextSession,
    MediaToggleLyricsView,
    MediaLyricOffset(i32),
    MediaSeek(u16), // 0..=1000 ratio
    HomeWeatherClick,
    HomeOpenShelf,
    HomeOpenClipboard,
    HomeCopyRecentClip,
    HomeRecentClipToShelf,
    HomeDismissRecentClip,
    HomeToggleVolMute,
    HomeCycleAudioOut,
    // Express Timer tab
    TimerTogglePause,
    TimerAddMinute,
    TimerStop,
    // Clipboard
    ClipSetFilter(ClipboardFilter),
    ClipToggleSearch,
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
    ShelfExtractZip(usize),
    ShelfTile(usize),
    // Weather
    WeatherToggleUnit,
    WeatherRefresh,
    // Discord (lazy Local RPC tab)
    DiscordToggleMute,
    DiscordToggleDeaf,
    DiscordJoinOrLeave,
    DiscordPrevChannel,
    DiscordNextChannel,
    DiscordJoinChannel(usize),
    DiscordAuthorize,
    DiscordLaunchOrFocus,
    DiscordCloseApp,
    DiscordRefresh,
    // Vault (lazy Bitwarden / Vaultwarden + Windows Hello TPM)
    VaultOpenSettings,
    VaultFocusField(u8),
    VaultSubmit,
    VaultHelloUnlock,
    VaultToggleSearch,
    VaultSync,
    VaultLock,
    VaultSignOut,
    VaultNewItem,
    VaultEditItem(usize),
    VaultCopyUser(usize),
    VaultCopyPass(usize),
    VaultCopyTotp(usize),
    VaultAutoType(usize),
    VaultGenPassword,
    VaultCancelEdit,
    VaultSaveEdit,
}

/// Returns the visible Minimal Hub tabs honoring enabled modules in `ModuleFlags`.
pub fn visible_hub_tabs(flags: ModuleFlags) -> Vec<HubTab> {
    visible_hub_tabs_with_timer(flags, false)
}

/// Returns visible hub tabs including the dynamic `HubTab::Timer` only while a timer is active.
pub fn visible_hub_tabs_with_timer(flags: ModuleFlags, show_timer: bool) -> Vec<HubTab> {
    let mut tabs = Vec::with_capacity(7);
    tabs.push(HubTab::Home);
    if flags.clipboard {
        tabs.push(HubTab::Clipboard);
    }
    if flags.shelf {
        tabs.push(HubTab::Shelf);
    }
    if flags.weather {
        tabs.push(HubTab::Weather);
    }
    if flags.vault {
        tabs.push(HubTab::Vault);
    }
    if flags.discord {
        tabs.push(HubTab::Discord);
    }
    if show_timer {
        tabs.push(HubTab::Timer);
    }
    tabs
}

/// Borderless header layout: dynamic text tabs + 2 icon buttons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandedHeaderLayout {
    pub header_band: RectF,
    pub tabs: [(HubTab, RectF); 7],
    pub tab_count: usize,
    pub privacy_btn: RectF,
    pub gamebar_btn: RectF,
    pub settings_btn: RectF,
}

impl ExpandedHeaderLayout {
    pub fn active_tabs(&self) -> &[(HubTab, RectF)] {
        &self.tabs[..self.tab_count]
    }

    pub fn for_pill(pill: RectF) -> Self {
        Self::for_pill_with_modules_and_timer(pill, ModuleFlags::default_hub(), false)
    }

    pub fn for_pill_with_modules(pill: RectF, modules: ModuleFlags) -> Self {
        Self::for_pill_with_modules_and_timer(pill, modules, false)
    }

    pub fn for_pill_with_modules_and_timer(
        pill: RectF,
        modules: ModuleFlags,
        show_timer: bool,
    ) -> Self {
        let pad_x = 18.0;
        let y = pill.y + 10.0;
        let h = 26.0;
        let enabled_count = 1
            + usize::from(modules.clipboard)
            + usize::from(modules.shelf)
            + usize::from(modules.weather)
            + usize::from(modules.vault)
            + usize::from(modules.discord)
            + usize::from(show_timer);
        let compact_tabs = enabled_count >= 6;
        let gap = if compact_tabs { 6.0 } else { 8.0 };
        let mut cx = pill.x + pad_x;
        let mut tabs = [(HubTab::Home, RectF::empty()); 7];
        let mut count = 0usize;
        for tab in HubTab::ALL {
            let show = match tab {
                HubTab::Home => true,
                HubTab::Clipboard => modules.clipboard,
                HubTab::Shelf => modules.shelf,
                HubTab::Weather => modules.weather,
                HubTab::Vault => modules.vault,
                HubTab::Discord => modules.discord,
                HubTab::Timer => show_timer,
            };
            if !show {
                continue;
            }
            let w = if compact_tabs {
                match tab {
                    HubTab::Home => 38.0,
                    HubTab::Clipboard => 74.0,
                    HubTab::Shelf => 46.0,
                    HubTab::Weather => 34.0,
                    HubTab::Vault => 34.0,
                    HubTab::Discord => 46.0,
                    HubTab::Timer => 36.0,
                }
            } else {
                match tab {
                    HubTab::Home => 44.0,
                    HubTab::Clipboard => 82.0,
                    HubTab::Shelf => 52.0,
                    HubTab::Weather => 40.0,
                    HubTab::Vault => 40.0,
                    HubTab::Discord => 52.0,
                    HubTab::Timer => 40.0,
                }
            };
            tabs[count] = (tab, RectF::new(cx, y, w, h));
            cx += w + gap;
            count += 1;
        }
        let icon_s = 26.0;
        let icon_gap = 6.0;
        let settings_btn = RectF::new(pill.right() - pad_x - icon_s, y, icon_s, icon_s);
        let gamebar_btn = RectF::new(settings_btn.x - icon_gap - icon_s, y, icon_s, icon_s);
        let right_anchor = if modules.gaming { gamebar_btn.x } else { settings_btn.x };
        let last_tab_right = if count > 0 { tabs[count - 1].1.right() } else { pill.x + pad_x };
        let avail = (right_anchor - 6.0 - (last_tab_right + 8.0)).max(0.0);
        let priv_w = avail.min(96.0);
        let privacy_btn = RectF::new(right_anchor - 6.0 - priv_w, y + 1.0, priv_w, 24.0);
        let header_band = RectF::new(pill.x, pill.y, pill.w, 42.0);
        Self {
            header_band,
            tabs,
            tab_count: count,
            privacy_btn,
            gamebar_btn,
            settings_btn,
        }
    }
}

/// Interactive controls inside the dynamic `HubTab::Timer` tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimerTabLayout {
    pub pause_btn: RectF,
    pub add_min_btn: RectF,
    pub stop_btn: RectF,
}

impl TimerTabLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let gap = 10.0;
        let total_w = 344.0f32.min((pill.w - 60.0).max(220.0));
        let start_x = pill.center_x() - total_w * 0.5;
        let btn_w = (total_w - gap * 2.0) / 3.0;
        let btn_y = pill.bottom() - 48.0;
        let btn_h = 30.0;
        Self {
            pause_btn: RectF::new(start_x, btn_y, btn_w, btn_h),
            add_min_btn: RectF::new(start_x + btn_w + gap, btn_y, btn_w, btn_h),
            stop_btn: RectF::new(start_x + (btn_w + gap) * 2.0, btn_y, btn_w, btn_h),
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
    pub source_pill: RectF,
    pub seek_bar: RectF,
    pub media_prev: RectF,
    pub media_play: RectF,
    pub media_next: RectF,
    pub lyrics_btn: RectF,
    pub lyrics_back_btn: RectF,
    pub lyric_offset_btns: [(i32, RectF); 5], // -1000, -200, 0, +200, +1000
    pub weather_box: RectF,
    pub right_pill_top: RectF,
    pub right_pill_bottom: RectF,
    pub clip_shelf_btn: RectF,
    pub clip_close_btn: RectF,
    pub audio_strip: RectF,
}

impl ExpandedButtons {
    /// Interactive hover+wheel chips along the bottom of the Home right pane:
    /// returns `(volume_chip, optional_brightness_chip, audio_output_chip)`.
    pub fn audio_chips(&self, has_brightness: bool) -> (RectF, Option<RectF>, RectF) {
        let s = self.audio_strip;
        if has_brightness {
            let gap = 5.0;
            let vol_w = ((s.w - gap * 2.0) * 0.31).round();
            let br_w = ((s.w - gap * 2.0) * 0.30).round();
            let out_w = (s.w - gap * 2.0 - vol_w - br_w).max(40.0);
            let vol = RectF::new(s.x, s.y, vol_w, s.h);
            let br = RectF::new(vol.right() + gap, s.y, br_w, s.h);
            let out = RectF::new(br.right() + gap, s.y, out_w, s.h);
            (vol, Some(br), out)
        } else {
            let gap = 5.0;
            let vol_w = ((s.w - gap) * 0.43).round();
            let out_w = (s.w - gap - vol_w).max(50.0);
            let vol = RectF::new(s.x, s.y, vol_w, s.h);
            let out = RectF::new(vol.right() + gap, s.y, out_w, s.h);
            (vol, None, out)
        }
    }

    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let divider_x = (pill.x + pill.w * 0.61).round();
        let divider_top = pill.y + 54.0;
        let divider_bottom = pill.bottom() - 20.0;

        let cover_s = 78.0;
        let cover_rect = RectF::new(pill.x + pad_x, pill.y + 58.0, cover_s, cover_s);
        let info_x = cover_rect.right() + 13.0;
        let info_w = (divider_x - 16.0 - info_x).max(80.0);
        let source_pill = RectF::new(divider_x - 16.0 - 44.0, cover_rect.y + 1.0, 44.0, 16.0);
        let seek_bar = RectF::new(info_x, cover_rect.y + 42.0, info_w, 16.0);

        let ctrl_y = pill.y + 132.0;
        let media_prev = RectF::new(info_x - 2.0, ctrl_y + 3.0, 26.0, 26.0);
        let media_play = RectF::new(media_prev.right() + 6.0, ctrl_y, 32.0, 32.0);
        let media_next = RectF::new(media_play.right() + 6.0, ctrl_y + 3.0, 26.0, 26.0);
        let lyrics_btn = RectF::new(divider_x - 16.0 - 56.0, ctrl_y + 5.0, 56.0, 22.0);
        let lyrics_back_btn = RectF::new(divider_x - 16.0 - 52.0, pill.y + 46.0, 52.0, 20.0);

        let off_y = pill.bottom() - 34.0;
        let left_w = divider_x - 16.0 - (pill.x + pad_x);
        let gap_o = 5.0;
        let ob_w = ((left_w - gap_o * 4.0) / 5.0).max(40.0);
        let deltas = [-1000, -200, 0, 200, 1000];
        let mut lyric_offset_btns = [(0i32, RectF::empty()); 5];
        for (i, d) in deltas.into_iter().enumerate() {
            lyric_offset_btns[i] = (
                d,
                RectF::new(pill.x + pad_x + i as f32 * (ob_w + gap_o), off_y, ob_w, 22.0),
            );
        }

        let rx = divider_x + 16.0;
        let rw = (pill.right() - pad_x - rx).max(96.0);
        let weather_box = RectF::new(rx, pill.y + 48.0, rw, 30.0);
        let right_pill_top = RectF::new(rx, pill.y + 84.0, rw, 28.0);
        let right_pill_bottom = RectF::new(rx, pill.y + 118.0, rw, 28.0);
        let audio_strip = RectF::new(rx, pill.y + 156.0, rw, 28.0);
        let clip_close_btn =
            RectF::new(right_pill_bottom.right() - 22.0, right_pill_bottom.y + 5.0, 18.0, 18.0);
        let clip_shelf_btn =
            RectF::new(clip_close_btn.x - 36.0, right_pill_bottom.y + 5.0, 34.0, 18.0);

        Self {
            divider_x,
            divider_top,
            divider_bottom,
            cover_rect,
            source_pill,
            seek_bar,
            media_prev,
            media_play,
            media_next,
            lyrics_btn,
            lyrics_back_btn,
            lyric_offset_btns,
            weather_box,
            right_pill_top,
            right_pill_bottom,
            clip_shelf_btn,
            clip_close_btn,
            audio_strip,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::geometry::{EXPANDED_H, EXPANDED_W};

    fn rects_overlap(a: RectF, b: RectF) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    fn inside_pill(pill: RectF, r: RectF) -> bool {
        r.x >= pill.x && r.y >= pill.y && r.right() <= pill.right() && r.bottom() <= pill.bottom()
    }

    #[test]
    fn expanded_media_and_lyrics_layouts_have_zero_overlaps() {
        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let hdr_all = ExpandedHeaderLayout::for_pill_with_modules_and_timer(pill, ModuleFlags::ALL_ON, true);
        assert_eq!(hdr_all.active_tabs().len(), 7);
        for &(_, tab_r) in hdr_all.active_tabs() {
            assert!(!rects_overlap(hdr_all.privacy_btn, tab_r), "privacy_btn overlaps tab {tab_r:?}");
        }
        assert!(!rects_overlap(hdr_all.privacy_btn, hdr_all.gamebar_btn));
        assert!(!rects_overlap(hdr_all.privacy_btn, hdr_all.settings_btn));

        let hdr = ExpandedHeaderLayout::for_pill(pill);
        let btns = ExpandedButtons::for_pill(pill);
        let (vol_r, br_opt, out_r) = btns.audio_chips(true);
        let br_r = br_opt.expect("brightness chip");
        let right_stack = [
            hdr.header_band,
            btns.weather_box,
            btns.right_pill_top,
            btns.right_pill_bottom,
            vol_r,
            br_r,
            out_r,
        ];
        for r in right_stack {
            assert!(inside_pill(pill, r), "right rect out of pill: {r:?}");
        }
        for i in 0..right_stack.len() {
            for j in (i + 1)..right_stack.len() {
                assert!(
                    !rects_overlap(right_stack[i], right_stack[j]),
                    "right overlap ({i},{j}): {:?} vs {:?}",
                    right_stack[i],
                    right_stack[j]
                );
            }
        }
        let divider = RectF::new(btns.divider_x, btns.divider_top, 1.0, btns.divider_bottom - btns.divider_top);

        // Normal media mode rects
        let title_r = RectF::new(btns.seek_bar.x, btns.cover_rect.y, (btns.source_pill.x - 6.0 - btns.seek_bar.x).max(40.0), 20.0);
        let artist_r = RectF::new(btns.seek_bar.x, btns.cover_rect.y + 20.0, btns.seek_bar.w, 17.0);
        let ts_r = RectF::new(btns.seek_bar.x, btns.seek_bar.y + 7.0, btns.seek_bar.w, 12.0);
        let normal = [
            hdr.header_band,
            btns.cover_rect,
            title_r,
            artist_r,
            btns.source_pill,
            btns.seek_bar,
            ts_r,
            btns.media_prev,
            btns.media_play,
            btns.media_next,
            btns.lyrics_btn,
            divider,
        ];
        for r in normal {
            assert!(inside_pill(pill, r), "rect out of pill: {r:?}");
        }
        // Check pairs (skip seek_bar vs ts_r which share the slider row intentionally)
        for i in 0..normal.len() {
            for j in (i + 1)..normal.len() {
                if (i == 5 && j == 6) || (i == 6 && j == 5) {
                    continue;
                }
                assert!(!rects_overlap(normal[i], normal[j]), "normal overlap ({i},{j}): {:?} vs {:?}", normal[i], normal[j]);
            }
        }

        // Expanded lyrics mode rects
        let lx = pill.x + 18.0;
        let lw = btns.divider_x - 16.0 - lx;
        let mini_art = RectF::new(lx, pill.y + 47.0, 18.0, 18.0);
        let lyr_title = RectF::new(lx + 24.0, btns.lyrics_back_btn.y, btns.lyrics_back_btn.x - 8.0 - (lx + 24.0), btns.lyrics_back_btn.h);
        let prev_r = RectF::new(lx + 4.0, pill.y + 77.0, lw - 8.0, 18.0);
        let cur_r = RectF::new(lx, pill.y + 99.0, lw, 26.0);
        let next_r = RectF::new(lx + 4.0, pill.y + 130.0, lw - 8.0, 18.0);
        let mut lyrics_rects = vec![
            hdr.header_band,
            mini_art,
            lyr_title,
            btns.lyrics_back_btn,
            prev_r,
            cur_r,
            next_r,
            divider,
        ];
        for &(_, ob) in &btns.lyric_offset_btns {
            lyrics_rects.push(ob);
        }
        for &r in &lyrics_rects {
            assert!(inside_pill(pill, r), "lyrics rect out of pill: {r:?}");
        }
        for i in 0..lyrics_rects.len() {
            for j in (i + 1)..lyrics_rects.len() {
                assert!(!rects_overlap(lyrics_rects[i], lyrics_rects[j]), "lyrics overlap ({i},{j}): {:?} vs {:?}", lyrics_rects[i], lyrics_rects[j]);
            }
        }
    }
}
