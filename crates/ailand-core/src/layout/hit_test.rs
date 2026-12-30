//! Hit-testing across the expanded Minimal Hub tabs.

use crate::productivity::{CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES};
use crate::settings::AppSettings;

use super::geometry::{rounded_rect_contains, RectF};
use super::hub::{
    ClipboardLayout, ExpandedAction, ExpandedButtons, ExpandedHeaderLayout, HubTab, ShelfLayout,
    WeatherLayout,
};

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
    hit_test_expanded_hub_ex(
        pill,
        tab,
        has_media,
        has_recent_clip,
        clip_visible_count,
        shelf_visible_count,
        false,
        0,
        settings,
        px,
        py,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test_expanded_hub_ex(
    pill: RectF,
    tab: HubTab,
    has_media: bool,
    has_recent_clip: bool,
    clip_visible_count: usize,
    shelf_visible_count: usize,
    lyrics_expanded: bool,
    shelf_zip_mask: u8,
    settings: &AppSettings,
    px: f32,
    py: f32,
) -> Option<ExpandedAction> {
    hit_test_expanded_hub_full(
        pill,
        tab,
        has_media,
        has_recent_clip,
        clip_visible_count,
        shelf_visible_count,
        lyrics_expanded,
        shelf_zip_mask,
        false,
        false,
        false,
        settings,
        px,
        py,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test_expanded_hub_full(
    pill: RectF,
    tab: HubTab,
    has_media: bool,
    has_recent_clip: bool,
    clip_visible_count: usize,
    shelf_visible_count: usize,
    lyrics_expanded: bool,
    shelf_zip_mask: u8,
    discord_show_participants: bool,
    discord_has_channels: bool,
    discord_multi_channels: bool,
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
    if settings.mod_gaming && rounded_rect_contains(header.gamebar_btn, 13.0, px, py) {
        return Some(ExpandedAction::OpenGameBar);
    }
    if rounded_rect_contains(header.settings_btn, 13.0, px, py) {
        return Some(ExpandedAction::OpenSettings);
    }

    match tab {
        HubTab::Home => {
            let btns = ExpandedButtons::for_pill(pill);
            if has_media {
                if lyrics_expanded {
                    if rounded_rect_contains(btns.lyrics_back_btn, 7.0, px, py) {
                        return Some(ExpandedAction::MediaToggleLyricsView);
                    }
                    for (delta, r) in btns.lyric_offset_btns {
                        if rounded_rect_contains(r, 6.0, px, py) {
                            return Some(ExpandedAction::MediaLyricOffset(delta));
                        }
                    }
                } else {
                    if rounded_rect_contains(btns.cover_rect, 12.0, px, py) {
                        return Some(ExpandedAction::MediaFocusApp);
                    }
                    if rounded_rect_contains(btns.source_pill, 6.0, px, py) {
                        return Some(ExpandedAction::MediaNextSession);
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
                    if rounded_rect_contains(btns.lyrics_btn, 7.0, px, py) {
                        return Some(ExpandedAction::MediaToggleLyricsView);
                    }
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
                    if settings.mod_shelf
                        && rounded_rect_contains(btns.clip_shelf_btn, 7.0, px, py)
                    {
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
                if settings.mod_gaming && rounded_rect_contains(btns.right_pill_top, 14.0, px, py) {
                    return Some(ExpandedAction::OpenGameBar);
                }
                if settings.mod_clipboard
                    && rounded_rect_contains(btns.right_pill_bottom, 13.0, px, py)
                {
                    return Some(ExpandedAction::HomeOpenClipboard);
                }
                let idle_clip = RectF::new(
                    pill.x + 18.0,
                    pill.bottom() - 48.0,
                    btns.divider_x - 16.0 - (pill.x + 18.0),
                    26.0,
                );
                if has_recent_clip && settings.mod_clipboard && rounded_rect_contains(idle_clip, 13.0, px, py) {
                    let close_r =
                        RectF::new(idle_clip.right() - 22.0, idle_clip.y + 4.0, 18.0, 18.0);
                    let shelf_r = RectF::new(close_r.x - 36.0, idle_clip.y + 4.0, 34.0, 18.0);
                    if rounded_rect_contains(close_r, 9.0, px, py) {
                        return Some(ExpandedAction::HomeDismissRecentClip);
                    }
                    if settings.mod_shelf && rounded_rect_contains(shelf_r, 7.0, px, py) {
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
            if rounded_rect_contains(layout.search_btn, 10.0, px, py) {
                return Some(ExpandedAction::ClipToggleSearch);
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
                if (shelf_zip_mask & (1u8 << i)) != 0
                    && rounded_rect_contains(tr.extract_btn, 6.0, px, py)
                {
                    return Some(ExpandedAction::ShelfExtractZip(i));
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
        HubTab::Discord => {
            let layout = crate::discord::DiscordTabLayout::for_pill(pill);
            if rounded_rect_contains(layout.refresh_btn, 8.0, px, py) {
                return Some(ExpandedAction::DiscordRefresh);
            }
            if rounded_rect_contains(layout.focus_btn, 8.0, px, py) {
                return Some(ExpandedAction::DiscordLaunchOrFocus);
            }
            if rounded_rect_contains(layout.join_leave_btn, 9.0, px, py) {
                return Some(ExpandedAction::DiscordJoinOrLeave);
            }
            if rounded_rect_contains(layout.mute_btn, 9.0, px, py) {
                return Some(ExpandedAction::DiscordToggleMute);
            }
            if rounded_rect_contains(layout.deaf_btn, 9.0, px, py) {
                return Some(ExpandedAction::DiscordToggleDeaf);
            }
            if rounded_rect_contains(layout.open_btn, 9.0, px, py) {
                return Some(ExpandedAction::DiscordCloseApp);
            }
            if discord_show_participants {
                // Participants view occupies the center zone; neither channel card nor CTA is shown.
            } else if discord_has_channels {
                if discord_multi_channels {
                    if rounded_rect_contains(layout.prev_chan_btn, 8.0, px, py) {
                        return Some(ExpandedAction::DiscordPrevChannel);
                    }
                    if rounded_rect_contains(layout.next_chan_btn, 8.0, px, py) {
                        return Some(ExpandedAction::DiscordNextChannel);
                    }
                }
                if rounded_rect_contains(layout.channel_card, 10.0, px, py) {
                    return Some(ExpandedAction::DiscordJoinChannel(0));
                }
            } else if rounded_rect_contains(layout.center_cta_btn, 10.0, px, py) {
                return Some(ExpandedAction::DiscordAuthorize);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::geometry::{EXPANDED_H, EXPANDED_W};
    use crate::layout::hub::visible_hub_tabs;

    #[test]
    fn visible_tabs_and_header_hide_disabled_modules() {
        let mut settings = AppSettings::default();
        assert_eq!(
            visible_hub_tabs(&settings),
            vec![HubTab::Home, HubTab::Clipboard, HubTab::Shelf, HubTab::Weather]
        );
        settings.mod_discord = true;
        assert_eq!(
            visible_hub_tabs(&settings),
            vec![
                HubTab::Home,
                HubTab::Clipboard,
                HubTab::Shelf,
                HubTab::Weather,
                HubTab::Discord,
            ]
        );
        settings.mod_weather = false;
        settings.mod_clipboard = false;
        settings.mod_discord = false;
        assert_eq!(visible_hub_tabs(&settings), vec![HubTab::Home, HubTab::Shelf]);

        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let hdr = ExpandedHeaderLayout::for_pill_with_settings(pill, &settings);
        assert_eq!(hdr.active_tabs().len(), 2);
        assert_eq!(hdr.active_tabs()[0].0, HubTab::Home);
        assert_eq!(hdr.active_tabs()[1].0, HubTab::Shelf);
    }

    #[test]
    fn discord_center_cta_reachable_when_no_channels_and_card_when_connected() {
        let settings = AppSettings {
            mod_discord: true,
            ..Default::default()
        };
        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let lay = crate::discord::DiscordTabLayout::for_pill(pill);
        let (cx, cy) = (lay.center_cta_btn.center_x(), lay.center_cta_btn.center_y());

        // No channels / NeedsAuth: center CTA must trigger DiscordAuthorize.
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Discord, false, false, 0, 0, false, 0,
                false, false, false, &settings, cx, cy,
            ),
            Some(ExpandedAction::DiscordAuthorize)
        );
        // Prev/Next arrows must be inert when no channels are displayed.
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Discord, false, false, 0, 0, false, 0,
                false, false, false, &settings,
                lay.prev_chan_btn.center_x(), lay.prev_chan_btn.center_y(),
            ),
            None
        );

        // Connected with multiple channels: center area triggers join, arrows navigate.
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Discord, false, false, 0, 0, false, 0,
                false, true, true, &settings, cx, cy,
            ),
            Some(ExpandedAction::DiscordJoinChannel(0))
        );
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Discord, false, false, 0, 0, false, 0,
                false, true, true, &settings,
                lay.prev_chan_btn.center_x(), lay.prev_chan_btn.center_y(),
            ),
            Some(ExpandedAction::DiscordPrevChannel)
        );

        // In-call with participants: neither CTA nor channel card steals clicks.
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Discord, false, false, 0, 0, false, 0,
                true, true, true, &settings, cx, cy,
            ),
            None
        );
    }

    #[test]
    fn disabled_gaming_clipboard_and_shelf_gate_home_hit_tests() {
        let settings = AppSettings {
            mod_gaming: false,
            mod_clipboard: false,
            mod_shelf: false,
            ..Default::default()
        };
        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let hdr = ExpandedHeaderLayout::for_pill_with_settings(pill, &settings);
        let btns = ExpandedButtons::for_pill(pill);
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Home, false, true, 0, 0, false, 0,
                false, false, false, &settings,
                hdr.gamebar_btn.center_x(), hdr.gamebar_btn.center_y(),
            ),
            None
        );
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Home, false, true, 0, 0, false, 0,
                false, false, false, &settings,
                btns.right_pill_top.center_x(), btns.right_pill_top.center_y(),
            ),
            None
        );
        let idle_clip = RectF::new(
            pill.x + 18.0,
            pill.bottom() - 48.0,
            btns.divider_x - 16.0 - (pill.x + 18.0),
            26.0,
        );
        assert_eq!(
            hit_test_expanded_hub_full(
                pill, HubTab::Home, false, true, 0, 0, false, 0,
                false, false, false, &settings,
                idle_clip.center_x(), idle_clip.center_y(),
            ),
            None
        );
    }
}
