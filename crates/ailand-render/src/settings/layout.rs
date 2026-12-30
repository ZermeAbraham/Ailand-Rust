//! Layout rectangles and hit-testing for the native 7-section Ailand Settings window.

use ailand_core::{HotkeyAction, RectF, SettingsSection, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_W};

use super::{integrations, SettingsAction, HOTKEY_VISIBLE_ROWS};

pub fn settings_tab_rects() -> [(SettingsSection, RectF); 7] {
    let widths = [52.0, 68.0, 62.0, 58.0, 82.0, 48.0, 56.0];
    let mut x = 24.0;
    let y = 58.0;
    let mut out = [(SettingsSection::General, RectF::empty()); 7];
    for (i, sec) in SettingsSection::ALL.into_iter().enumerate() {
        out[i] = (sec, RectF::new(x, y, widths[i], 28.0));
        x += widths[i] + 10.0;
    }
    out
}

pub fn settings_close_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 44.0, 14.0, 28.0, 28.0)
}

pub fn settings_min_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 76.0, 14.0, 28.0, 28.0)
}

pub(crate) fn row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 106.0 + idx as f32 * 52.0, SETTINGS_WIN_W - 48.0, 48.0)
}

pub(crate) fn general_row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 99.0 + idx as f32 * 47.0, SETTINGS_WIN_W - 48.0, 44.0)
}

pub(crate) fn general_toggle_rect(idx: usize) -> RectF {
    let r = general_row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

pub(crate) fn row_toggle_rect(idx: usize) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

pub(crate) fn row_pill_rect(idx: usize, w: f32) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - w, r.center_y() - 12.0, w, 24.0)
}

pub(crate) fn hotkey_row_rects(vis_idx: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis_idx);
    let clr = RectF::new(r.right() - 26.0, r.center_y() - 12.0, 24.0, 24.0);
    let pill = RectF::new(clr.x - 166.0, r.center_y() - 12.0, 158.0, 24.0);
    (r, pill, clr)
}

pub(crate) fn hotkey_reset_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 24.0 - 188.0, SETTINGS_WIN_H - 76.0, 188.0, 26.0)
}

pub fn hit_test_settings(
    section: SettingsSection,
    profile_count: usize,
    hotkey_scroll: usize,
    integrations_scroll: usize,
    px: f32,
    py: f32,
) -> Option<SettingsAction> {
    if settings_close_rect().contains(px, py) {
        return Some(SettingsAction::Close);
    }
    if settings_min_rect().contains(px, py) {
        return Some(SettingsAction::Minimize);
    }
    for (sec, r) in settings_tab_rects() {
        if r.contains(px, py) {
            return Some(SettingsAction::SelectSection(sec));
        }
    }
    match section {
        SettingsSection::General => {
            if general_row_rect(0).contains(px, py) { return Some(SettingsAction::ToggleHoverOpen); }
            if general_row_rect(1).contains(px, py) { return Some(SettingsAction::ToggleAutoClose); }
            if general_row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleSmartBrowserPeek); }
            if general_row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleOledCare); }
            if general_row_rect(4).contains(px, py) { return Some(SettingsAction::ToggleGameHide); }
            if general_row_rect(5).contains(px, py) { return Some(SettingsAction::ToggleAppLaunchAnimations); }
            if general_row_rect(6).contains(px, py) { return Some(SettingsAction::ToggleHaptics); }
        }
        SettingsSection::Appearance => {
            let tw = (SETTINGS_WIN_W - 48.0 - 24.0) / 3.0;
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                if RectF::new(24.0 + i as f32 * (tw + 12.0), 116.0, tw, 86.0).contains(px, py) {
                    return Some(SettingsAction::SetTheme(id));
                }
            }
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleShowLyrics); }
            if row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleAudioWaves); }
            if row_rect(4).contains(px, py) { return Some(SettingsAction::CycleAuraIntensity); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::CycleClipImages); }
        }
        SettingsSection::Displays => {
            if RectF::new(24.0, 104.0, 148.0, 28.0).contains(px, py) {
                return Some(SettingsAction::ToggleHdrAll);
            }
            if RectF::new(182.0, 104.0, 184.0, 28.0).contains(px, py) {
                return Some(SettingsAction::CaptureProfile);
            }
            if RectF::new(24.0, 138.0, 210.0, 26.0).contains(px, py) {
                return Some(SettingsAction::CycleIslandMonitor);
            }
            if RectF::new(244.0, 138.0, 122.0, 26.0).contains(px, py) {
                return Some(SettingsAction::RecenterIsland);
            }
            for i in 0..profile_count.min(4) {
                let pr = RectF::new(24.0, 176.0 + i as f32 * 50.0, SETTINGS_WIN_W - 48.0, 44.0);
                let del_r = RectF::new(pr.right() - 26.0, pr.center_y() - 12.0, 24.0, 24.0);
                let desk_r = RectF::new(del_r.x - 74.0, pr.center_y() - 12.0, 68.0, 24.0);
                let tv_r = RectF::new(desk_r.x - 48.0, pr.center_y() - 12.0, 42.0, 24.0);
                let app_r = RectF::new(tv_r.x - 66.0, pr.center_y() - 12.0, 60.0, 24.0);
                if del_r.contains(px, py) { return Some(SettingsAction::DeleteProfile(i)); }
                if desk_r.contains(px, py) { return Some(SettingsAction::SetDesktopProfile(i)); }
                if tv_r.contains(px, py) { return Some(SettingsAction::SetTvProfile(i)); }
                if app_r.contains(px, py) { return Some(SettingsAction::ApplyProfile(i)); }
            }
        }
        SettingsSection::Modules => {
            if row_rect(0).contains(px, py) { return Some(SettingsAction::ToggleModClipboard); }
            if row_rect(1).contains(px, py) { return Some(SettingsAction::ToggleModShelf); }
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleModWeather); }
            if row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleModGaming); }
            if row_rect(4).contains(px, py) { return Some(SettingsAction::CycleClipTexts); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::ToggleModDiscord); }
        }
        SettingsSection::Integrations => {
            return integrations::hit_test_integrations(integrations_scroll, px, py);
        }
        SettingsSection::Hotkeys => {
            if hotkey_reset_rect().contains(px, py) {
                return Some(SettingsAction::ResetHotkeys);
            }
            for i in 0..HOTKEY_VISIBLE_ROWS {
                let Some(&act) = HotkeyAction::ALL.get(hotkey_scroll + i) else { break; };
                let (_r, pill, clr) = hotkey_row_rects(i);
                if clr.contains(px, py) {
                    return Some(SettingsAction::ClearHotkey(act));
                }
                if pill.contains(px, py) {
                    return Some(SettingsAction::StartCaptureHotkey(act));
                }
            }
        }
        SettingsSection::System => {
            if general_row_rect(0).contains(px, py) {
                return Some(SettingsAction::ToggleStartWithWindows);
            }
            let upd_btn = RectF::new(24.0, SETTINGS_WIN_H - 78.0, 174.0, 26.0);
            if upd_btn.contains(px, py) {
                return Some(SettingsAction::CheckUpdates);
            }
        }
    }
    None
}
