//! Shared layout geometry and strict hit-testing for `SettingsSection::Integrations`.
//! Every button, toggle, and inline text field rect is defined ONCE here and reused by
//! both the painter (`integrations.rs`) and `hit_test_integrations`.

use ailand_core::RectF;

use super::{
    row_pill_rect, row_rect, row_toggle_rect, toggle_hit_rect, SettingsAction, SettingsTextField,
    INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};

#[inline]
pub(super) fn integ_notif_recheck_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    let tog = row_toggle_rect(vis);
    RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0)
}

#[inline]
pub(super) fn integ_otp_test_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    let tog = row_toggle_rect(vis);
    RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0)
}

#[inline]
pub(super) fn integ_imap_prov_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    let tog = row_toggle_rect(vis);
    RectF::new(tog.x - 168.0, r.center_y() - 12.0, 160.0, 24.0)
}

#[inline]
pub(super) fn integ_imap_host_port_rects(vis: usize) -> (RectF, RectF) {
    let r = row_rect(vis);
    (
        RectF::new(r.right() - 284.0, r.center_y() - 13.0, 206.0, 26.0),
        RectF::new(r.right() - 70.0, r.center_y() - 13.0, 68.0, 26.0),
    )
}

#[inline]
pub(super) fn integ_imap_mail_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0)
}

#[inline]
pub(super) fn integ_imap_pass_rects(vis: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis);
    (
        RectF::new(r.right() - 294.0, r.center_y() - 13.0, 146.0, 26.0),
        RectF::new(r.right() - 140.0, r.center_y() - 13.0, 74.0, 26.0),
        RectF::new(r.right() - 60.0, r.center_y() - 13.0, 58.0, 26.0),
    )
}

#[inline]
pub(super) fn integ_gemini_rects(vis: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis);
    (
        RectF::new(r.right() - 284.0, r.center_y() - 13.0, 142.0, 26.0),
        RectF::new(r.right() - 134.0, r.center_y() - 12.0, 64.0, 24.0),
        RectF::new(r.right() - 62.0, r.center_y() - 12.0, 60.0, 24.0),
    )
}

#[inline]
pub(super) fn integ_discord_cred_rects(vis: usize) -> (RectF, RectF) {
    let r = row_rect(vis);
    (
        RectF::new(r.right() - 294.0, r.center_y() - 13.0, 140.0, 26.0),
        RectF::new(r.right() - 146.0, r.center_y() - 13.0, 144.0, 26.0),
    )
}

#[inline]
pub(super) fn integ_discord_voice_rects(vis: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis);
    (
        RectF::new(r.right() - 360.0, r.center_y() - 13.0, 144.0, 26.0),
        RectF::new(r.right() - 210.0, r.center_y() - 13.0, 118.0, 26.0),
        RectF::new(r.right() - 86.0, r.center_y() - 13.0, 84.0, 26.0),
    )
}

#[inline]
pub(super) fn integ_playnite_btn_rect(vis: usize) -> RectF {
    row_pill_rect(vis, 92.0)
}

#[inline]
pub(super) fn integ_vault_autolock_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    let tog = row_toggle_rect(vis);
    RectF::new(tog.x - 86.0, r.center_y() - 12.0, 78.0, 24.0)
}

#[inline]
pub(super) fn integ_vault_server_rects(vis: usize) -> (RectF, RectF) {
    let r = row_rect(vis);
    let preset_r = RectF::new(r.right() - 350.0, r.center_y() - 13.0, 96.0, 26.0);
    let url_r = RectF::new(r.right() - 248.0, r.center_y() - 13.0, 248.0, 26.0);
    (preset_r, url_r)
}

#[inline]
pub(super) fn integ_vault_cred_rects(vis: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis);
    let email_r = RectF::new(r.right() - 356.0, r.center_y() - 13.0, 172.0, 26.0);
    let pass_r = RectF::new(r.right() - 178.0, r.center_y() - 13.0, 140.0, 26.0);
    let eye_r = RectF::new(r.right() - 32.0, r.center_y() - 13.0, 32.0, 26.0);
    (email_r, pass_r, eye_r)
}

#[inline]
pub(super) fn integ_vault_auth_rects(vis: usize) -> (RectF, RectF, RectF, RectF) {
    let r = row_rect(vis);
    let code_r = RectF::new(r.right() - 352.0, r.center_y() - 13.0, 122.0, 26.0);
    let email_btn = RectF::new(r.right() - 224.0, r.center_y() - 13.0, 74.0, 26.0);
    let connect_btn = RectF::new(r.right() - 144.0, r.center_y() - 13.0, 82.0, 26.0);
    let out_btn = RectF::new(r.right() - 56.0, r.center_y() - 13.0, 56.0, 26.0);
    (code_r, email_btn, connect_btn, out_btn)
}

#[inline]
pub(super) fn integ_vault_api_rects(vis: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis);
    let id_r = RectF::new(r.right() - 356.0, r.center_y() - 13.0, 132.0, 26.0);
    let sec_r = RectF::new(r.right() - 218.0, r.center_y() - 13.0, 124.0, 26.0);
    let btn_r = RectF::new(r.right() - 88.0, r.center_y() - 13.0, 88.0, 26.0);
    (id_r, sec_r, btn_r)
}

#[inline]
pub(super) fn integ_weather_city_rect(vis: usize) -> RectF {
    let r = row_rect(vis);
    RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0)
}

pub(super) fn hit_test_integrations(scroll: usize, px: f32, py: f32) -> Option<SettingsAction> {
    let sc = scroll.min(INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS));
    for vis in 0..INTEGRATIONS_VISIBLE_ROWS {
        let r = row_rect(vis);
        if !r.contains(px, py) {
            continue;
        }
        let tog_hit = toggle_hit_rect(row_toggle_rect(vis));
        let idx = sc + vis;
        return match idx {
            0 => {
                if integ_notif_recheck_rect(vis).contains(px, py) {
                    Some(SettingsAction::RecheckNotifPermission)
                } else if tog_hit.contains(px, py) {
                    Some(SettingsAction::ToggleModNotifications)
                } else {
                    None
                }
            }
            1 => {
                if integ_otp_test_rect(vis).contains(px, py) {
                    Some(SettingsAction::TestOtpCopy)
                } else if tog_hit.contains(px, py) {
                    Some(SettingsAction::ToggleModOtp)
                } else {
                    None
                }
            }
            2 => tog_hit.contains(px, py).then_some(SettingsAction::ToggleOtpWindowsNotifications),
            3 => tog_hit.contains(px, py).then_some(SettingsAction::ToggleOtpAllowAnyApp),
            4 => {
                if integ_imap_prov_rect(vis).contains(px, py) {
                    Some(SettingsAction::CycleImapProvider)
                } else if tog_hit.contains(px, py) {
                    Some(SettingsAction::ToggleImapEnabled)
                } else {
                    None
                }
            }
            5 => {
                let (host_r, port_r) = integ_imap_host_port_rects(vis);
                if host_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapHost))
                } else if port_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapPort))
                } else {
                    None
                }
            }
            6 => integ_imap_mail_rect(vis)
                .contains(px, py)
                .then_some(SettingsAction::FocusTextField(SettingsTextField::ImapEmail)),
            7 => {
                let (pass_r, test_r, clr_r) = integ_imap_pass_rects(vis);
                if pass_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapPassword))
                } else if test_r.contains(px, py) {
                    Some(SettingsAction::TestImapConnection)
                } else if clr_r.contains(px, py) {
                    Some(SettingsAction::ClearImapPassword)
                } else {
                    None
                }
            }
            9 => {
                let (key_r, paste_r, clr_r) = integ_gemini_rects(vis);
                if key_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::GeminiApiKey))
                } else if paste_r.contains(px, py) {
                    Some(SettingsAction::PasteGeminiKey)
                } else if clr_r.contains(px, py) {
                    Some(SettingsAction::ClearGeminiKey)
                } else {
                    None
                }
            }
            10 => tog_hit.contains(px, py).then_some(SettingsAction::ToggleModDiscord),
            11 => {
                let (id_r, sec_r) = integ_discord_cred_rects(vis);
                if id_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordClientId))
                } else if sec_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordSecret))
                } else {
                    None
                }
            }
            12 => {
                let (url_r, trg_r, auth_r) = integ_discord_voice_rects(vis);
                if url_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordChannelUrl))
                } else if trg_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordTriggerGames))
                } else if auth_r.contains(px, py) {
                    Some(SettingsAction::AuthorizeDiscord)
                } else {
                    None
                }
            }
            13 => integ_playnite_btn_rect(vis)
                .contains(px, py)
                .then_some(SettingsAction::LaunchOrDetectPlaynite),
            14 => integ_weather_city_rect(vis)
                .contains(px, py)
                .then_some(SettingsAction::FocusTextField(SettingsTextField::WeatherCity)),
            15 => tog_hit.contains(px, py).then_some(SettingsAction::ToggleSmoothAutoLite),
            16 => tog_hit.contains(px, py).then_some(SettingsAction::ToggleBatteryAlerts),
            17 => {
                if integ_vault_autolock_rect(vis).contains(px, py) {
                    Some(SettingsAction::CycleVaultAutolock)
                } else if tog_hit.contains(px, py) {
                    Some(SettingsAction::ToggleModVault)
                } else {
                    None
                }
            }
            18 => {
                let (preset_r, url_r) = integ_vault_server_rects(vis);
                if preset_r.contains(px, py) {
                    Some(SettingsAction::CycleVaultServerPreset)
                } else if url_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultServerUrl))
                } else {
                    None
                }
            }
            19 => {
                let (email_r, pass_r, eye_r) = integ_vault_cred_rects(vis);
                if email_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultEmail))
                } else if pass_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultMasterPassword))
                } else if eye_r.contains(px, py) {
                    Some(SettingsAction::ToggleVaultShowPassword)
                } else {
                    None
                }
            }
            20 => {
                let (code_r, email_btn, connect_btn, out_btn) = integ_vault_auth_rects(vis);
                if code_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultTwoFactorCode))
                } else if email_btn.contains(px, py) {
                    Some(SettingsAction::VaultSendEmail2fa)
                } else if connect_btn.contains(px, py) {
                    Some(SettingsAction::VaultConnect)
                } else if out_btn.contains(px, py) {
                    Some(SettingsAction::VaultDisconnect)
                } else {
                    None
                }
            }
            21 => {
                let (id_r, sec_r, btn_r) = integ_vault_api_rects(vis);
                if id_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultApiClientId))
                } else if sec_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::VaultApiClientSecret))
                } else if btn_r.contains(px, py) {
                    Some(SettingsAction::VaultConnectApiKey)
                } else {
                    None
                }
            }
            _ => None,
        };
    }
    None
}
