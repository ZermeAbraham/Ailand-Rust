//! Shared layout rectangles and strict hit-testing for the native 7-section Settings window.
//! All interactive rects are defined once here so painter and hit-tester cannot drift.

use ailand_core::{HotkeyAction, RectF, SettingsSection, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_W};

use super::{integrations_layout, SettingsAction, DISPLAYS_VISIBLE_PROFILES, HOTKEY_VISIBLE_ROWS};

pub(crate) struct DisplayProfileRects {
    pub row: RectF,
    pub apply: RectF,
    pub tv: RectF,
    pub desktop: RectF,
    pub delete: RectF,
}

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

#[inline]
pub(crate) fn row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 106.0 + idx as f32 * 52.0, SETTINGS_WIN_W - 48.0, 48.0)
}

#[inline]
pub(crate) fn general_row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 99.0 + idx as f32 * 47.0, SETTINGS_WIN_W - 48.0, 44.0)
}

#[inline]
pub(crate) fn general_toggle_rect(idx: usize) -> RectF {
    let r = general_row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

#[inline]
pub(crate) fn row_toggle_rect(idx: usize) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

#[inline]
pub(crate) fn toggle_hit_rect(r: RectF) -> RectF {
    RectF::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0)
}

#[inline]
pub(crate) fn row_pill_rect(idx: usize, w: f32) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - w, r.center_y() - 12.0, w, 24.0)
}

#[inline]
pub(crate) fn appearance_theme_rect(idx: usize) -> RectF {
    let tw = (SETTINGS_WIN_W - 48.0 - 24.0) / 3.0;
    RectF::new(24.0 + idx as f32 * (tw + 12.0), 116.0, tw, 86.0)
}

#[inline]
pub(crate) fn displays_header_rects() -> (RectF, RectF, RectF, RectF) {
    (
        RectF::new(24.0, 104.0, 148.0, 28.0),
        RectF::new(182.0, 104.0, 184.0, 28.0),
        RectF::new(24.0, 138.0, 210.0, 26.0),
        RectF::new(244.0, 138.0, 122.0, 26.0),
    )
}

#[inline]
pub(crate) fn display_profile_rects(vis_idx: usize) -> DisplayProfileRects {
    let row = RectF::new(24.0, 176.0 + vis_idx as f32 * 50.0, SETTINGS_WIN_W - 48.0, 44.0);
    let delete = RectF::new(row.right() - 26.0, row.center_y() - 12.0, 24.0, 24.0);
    let desktop = RectF::new(delete.x - 74.0, row.center_y() - 12.0, 68.0, 24.0);
    let tv = RectF::new(desktop.x - 48.0, row.center_y() - 12.0, 42.0, 24.0);
    let apply = RectF::new(tv.x - 66.0, row.center_y() - 12.0, 60.0, 24.0);
    DisplayProfileRects { row, apply, tv, desktop, delete }
}

#[inline]
pub(crate) fn hotkey_row_rects(vis_idx: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis_idx);
    let clr = RectF::new(r.right() - 26.0, r.center_y() - 12.0, 24.0, 24.0);
    let pill = RectF::new(clr.x - 166.0, r.center_y() - 12.0, 158.0, 24.0);
    (r, pill, clr)
}

#[inline]
pub(crate) fn hotkey_reset_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 24.0 - 188.0, SETTINGS_WIN_H - 76.0, 188.0, 26.0)
}

#[inline]
pub(crate) fn system_row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 98.0 + idx as f32 * 44.0, SETTINGS_WIN_W - 48.0, 42.0)
}

#[inline]
pub(crate) fn system_toggle_rect(idx: usize) -> RectF {
    let r = system_row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

#[inline]
pub(crate) fn system_info_row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 190.0 + idx as f32 * 38.0, SETTINGS_WIN_W - 48.0, 36.0)
}

#[inline]
pub(crate) fn system_update_btn_rect() -> RectF {
    RectF::new(24.0, SETTINGS_WIN_H - 78.0, 174.0, 26.0)
}

#[inline]
pub(crate) fn system_install_update_btn_rect() -> RectF {
    RectF::new(208.0, SETTINGS_WIN_H - 78.0, 206.0, 26.0)
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test_settings(
    section: SettingsSection,
    profile_count: usize,
    displays_scroll: usize,
    hotkey_scroll: usize,
    integrations_scroll: usize,
    update_available: bool,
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
            let acts = [
                SettingsAction::ToggleHoverOpen,
                SettingsAction::ToggleAutoClose,
                SettingsAction::ToggleSmartBrowserPeek,
                SettingsAction::ToggleOledCare,
                SettingsAction::ToggleGameHide,
                SettingsAction::ToggleAppLaunchAnimations,
                SettingsAction::ToggleHaptics,
            ];
            for (i, act) in acts.into_iter().enumerate() {
                if toggle_hit_rect(general_toggle_rect(i)).contains(px, py) {
                    return Some(act);
                }
            }
        }
        SettingsSection::Appearance => {
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                if appearance_theme_rect(i).contains(px, py) {
                    return Some(SettingsAction::SetTheme(id));
                }
            }
            if toggle_hit_rect(row_toggle_rect(2)).contains(px, py) {
                return Some(SettingsAction::ToggleShowLyrics);
            }
            if toggle_hit_rect(row_toggle_rect(3)).contains(px, py) {
                return Some(SettingsAction::ToggleAudioWaves);
            }
            if row_pill_rect(4, 62.0).contains(px, py) {
                return Some(SettingsAction::CycleAuraIntensity);
            }
            if row_pill_rect(5, 62.0).contains(px, py) {
                return Some(SettingsAction::CycleClipImages);
            }
        }
        SettingsSection::Displays => {
            let (hdr_r, cap_r, mon_r, rec_r) = displays_header_rects();
            if hdr_r.contains(px, py) { return Some(SettingsAction::ToggleHdrAll); }
            if cap_r.contains(px, py) { return Some(SettingsAction::CaptureProfile); }
            if mon_r.contains(px, py) { return Some(SettingsAction::CycleIslandMonitor); }
            if rec_r.contains(px, py) { return Some(SettingsAction::RecenterIsland); }
            let sc = displays_scroll.min(profile_count.saturating_sub(DISPLAYS_VISIBLE_PROFILES));
            let vis_n = profile_count.saturating_sub(sc).min(DISPLAYS_VISIBLE_PROFILES);
            for vis in 0..vis_n {
                let real_idx = sc + vis;
                let pr = display_profile_rects(vis);
                if pr.delete.contains(px, py) { return Some(SettingsAction::DeleteProfile(real_idx)); }
                if pr.desktop.contains(px, py) { return Some(SettingsAction::SetDesktopProfile(real_idx)); }
                if pr.tv.contains(px, py) { return Some(SettingsAction::SetTvProfile(real_idx)); }
                if pr.apply.contains(px, py) { return Some(SettingsAction::ApplyProfile(real_idx)); }
            }
        }
        SettingsSection::Modules => {
            let acts = [
                SettingsAction::ToggleModClipboard,
                SettingsAction::ToggleModShelf,
                SettingsAction::ToggleModWeather,
                SettingsAction::ToggleModGaming,
            ];
            for (i, act) in acts.into_iter().enumerate() {
                if toggle_hit_rect(row_toggle_rect(i)).contains(px, py) {
                    return Some(act);
                }
            }
            if row_pill_rect(4, 62.0).contains(px, py) {
                return Some(SettingsAction::CycleClipTexts);
            }
        }
        SettingsSection::Integrations => {
            return integrations_layout::hit_test_integrations(integrations_scroll, px, py);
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
            if toggle_hit_rect(system_toggle_rect(0)).contains(px, py) {
                return Some(SettingsAction::ToggleStartWithWindows);
            }
            if toggle_hit_rect(system_toggle_rect(1)).contains(px, py) {
                return Some(SettingsAction::ToggleEcoMode);
            }
            if system_update_btn_rect().contains(px, py) {
                return Some(SettingsAction::CheckUpdates);
            }
            if update_available && system_install_update_btn_rect().contains(px, py) {
                return Some(SettingsAction::InstallUpdate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_companion_button_by_1px_never_toggles_module() {
        for (row, btn) in [
            (0, integrations_layout::integ_notif_recheck_rect(0)),
            (1, integrations_layout::integ_otp_test_rect(1)),
            (4, integrations_layout::integ_imap_prov_rect(4)),
        ] {
            let hit = hit_test_settings(
                SettingsSection::Integrations,
                0,
                0,
                0,
                0,
                false,
                btn.x - 1.0,
                btn.center_y(),
            );
            assert_eq!(hit, None, "row {row} toggled on 1px miss");
            let tog = toggle_hit_rect(row_toggle_rect(row));
            assert!(hit_test_settings(
                SettingsSection::Integrations,
                0,
                0,
                0,
                0,
                false,
                tog.center_x(),
                tog.center_y(),
            )
            .is_some());
        }
    }

    #[test]
    fn modules_has_no_duplicate_discord_toggle() {
        let tog5 = row_toggle_rect(5);
        assert_eq!(
            hit_test_settings(SettingsSection::Modules, 0, 0, 0, 0, false, tog5.center_x(), tog5.center_y()),
            None
        );
    }

    #[test]
    fn displays_scroll_maps_visual_rows_to_real_profile_indices() {
        let pr0 = display_profile_rects(0);
        let pr3 = display_profile_rects(3);
        assert_eq!(
            hit_test_settings(SettingsSection::Displays, 6, 2, 0, 0, false, pr0.apply.center_x(), pr0.apply.center_y()),
            Some(SettingsAction::ApplyProfile(2))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Displays, 6, 2, 0, 0, false, pr3.apply.center_x(), pr3.apply.center_y()),
            Some(SettingsAction::ApplyProfile(5))
        );
    }

    #[test]
    fn system_section_exposes_startup_and_eco_toggles() {
        let t0 = system_toggle_rect(0);
        let t1 = system_toggle_rect(1);
        assert_eq!(
            hit_test_settings(SettingsSection::System, 0, 0, 0, 0, false, t0.center_x(), t0.center_y()),
            Some(SettingsAction::ToggleStartWithWindows)
        );
        assert_eq!(
            hit_test_settings(SettingsSection::System, 0, 0, 0, 0, false, t1.center_x(), t1.center_y()),
            Some(SettingsAction::ToggleEcoMode)
        );
        let inst = system_install_update_btn_rect();
        assert_eq!(
            hit_test_settings(SettingsSection::System, 0, 0, 0, 0, false, inst.center_x(), inst.center_y()),
            None
        );
        assert_eq!(
            hit_test_settings(SettingsSection::System, 0, 0, 0, 0, true, inst.center_x(), inst.center_y()),
            Some(SettingsAction::InstallUpdate)
        );
        let last_info = system_info_row_rect(4);
        assert!(last_info.bottom() < system_update_btn_rect().y);
    }

    #[test]
    fn integrations_scroll_hits_vault_setup_rows() {
        let sc = 16; // rows 16..=21 visible as vis 0..=5
        let (preset_r, url_r) = integrations_layout::integ_vault_server_rects(2);
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, preset_r.center_x(), preset_r.center_y()),
            Some(SettingsAction::CycleVaultServerPreset)
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, url_r.center_x(), url_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultServerUrl))
        );
        let (email_r, pass_r, eye_r) = integrations_layout::integ_vault_cred_rects(3);
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, email_r.center_x(), email_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultEmail))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, pass_r.center_x(), pass_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultMasterPassword))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, eye_r.center_x(), eye_r.center_y()),
            Some(SettingsAction::ToggleVaultShowPassword)
        );
        let (code_r, email_btn, connect_btn, out_btn) = integrations_layout::integ_vault_auth_rects(4);
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, code_r.center_x(), code_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultTwoFactorCode))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, email_btn.center_x(), email_btn.center_y()),
            Some(SettingsAction::VaultSendEmail2fa)
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, connect_btn.center_x(), connect_btn.center_y()),
            Some(SettingsAction::VaultConnect)
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, out_btn.center_x(), out_btn.center_y()),
            Some(SettingsAction::VaultDisconnect)
        );
        let (id_r, sec_r, btn_r) = integrations_layout::integ_vault_api_rects(5);
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, id_r.center_x(), id_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultApiClientId))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, sec_r.center_x(), sec_r.center_y()),
            Some(SettingsAction::FocusTextField(super::super::SettingsTextField::VaultApiClientSecret))
        );
        assert_eq!(
            hit_test_settings(SettingsSection::Integrations, 0, 0, 0, sc, false, btn_r.center_x(), btn_r.center_y()),
            Some(SettingsAction::VaultConnectApiKey)
        );
    }
}
