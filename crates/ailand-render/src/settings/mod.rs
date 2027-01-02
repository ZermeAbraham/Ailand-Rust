//! Native frameless Direct2D painter for the 7-section Ailand Settings Window (0 MB when closed).

mod integrations;
mod integrations_layout;
mod layout;
mod sections;

pub use layout::{hit_test_settings, settings_close_rect, settings_min_rect};
pub(super) use layout::{
    appearance_theme_rect, display_profile_rects, displays_header_rects, general_row_rect,
    general_toggle_rect, hotkey_reset_rect, hotkey_row_rects, row_pill_rect, row_rect,
    row_toggle_rect, settings_tab_rects, system_info_row_rect, system_install_update_btn_rect,
    system_row_rect, system_toggle_rect, system_update_btn_rect, toggle_hit_rect,
};

use ailand_core::{
    theme_spec, AppSettings, ColorRgba, DisplayAudioProfile, DisplayMonitorInfo, HotkeyAction,
    HotkeyBinding, OtpDiagnostic, RectF, SettingsSection, ThemeId, SETTINGS_WIN_H,
    SETTINGS_WIN_RADIUS, SETTINGS_WIN_W,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::{AlignedFormat, D2dContext};

pub const DISPLAYS_VISIBLE_PROFILES: usize = 4;
pub const HOTKEY_VISIBLE_ROWS: usize = 6;
pub const INTEGRATIONS_TOTAL_ROWS: usize = 22;
pub const INTEGRATIONS_VISIBLE_ROWS: usize = 6;

/// Non-secret snapshot of GitHub Releases auto-updater state rendered in Settings → System.
#[derive(Debug, Clone, Default)]
pub struct UpdateSettingsView {
    pub available_version: Option<String>,
    pub busy: bool,
    pub status_hint: String,
}

/// Non-secret snapshot of Bitwarden / Vaultwarden configuration rendered in Settings.
#[derive(Debug, Clone, Default)]
pub struct VaultSettingsView {
    pub connected: bool,
    pub unlocked: bool,
    pub busy: bool,
    pub server_url: String,
    pub email: String,
    pub master_pass_len: usize,
    pub show_master_pass: bool,
    pub two_factor_needed: bool,
    pub new_device_needed: bool,
    pub has_email_2fa: bool,
    pub active_2fa_provider: u8,
    pub two_factor_code: String,
    pub api_client_id: String,
    pub api_secret_set: bool,
    pub hello_enrolled: bool,
    pub item_count: usize,
    pub status_text: String,
    pub is_error: bool,
}

/// Editable inline text fields inside `SettingsSection::Integrations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTextField {
    ImapHost,
    ImapPort,
    ImapEmail,
    ImapPassword,
    DiscordClientId,
    DiscordSecret,
    DiscordChannelUrl,
    DiscordTriggerGames,
    GeminiApiKey,
    WeatherCity,
    VaultServerUrl,
    VaultEmail,
    VaultMasterPassword,
    VaultTwoFactorCode,
    VaultApiClientId,
    VaultApiClientSecret,
}

/// Snapshot rendered by `paint_settings_frame`.
pub struct SettingsViewState<'a> {
    pub section: SettingsSection,
    pub settings: &'a AppSettings,
    pub displays: &'a [DisplayMonitorInfo],
    pub island_monitor_label: &'a str,
    pub profiles: &'a [DisplayAudioProfile],
    pub private_mb: f32,
    pub ws_mb: f32,
    pub backend_name: &'a str,
    pub discord_ipc_online: bool,
    pub playnite_found: bool,
    pub gemini_key_configured: bool,
    pub imap_pass_configured: bool,
    pub discord_secret_configured: bool,
    pub otp_diag: &'a OtpDiagnostic,
    pub gamepad_summary: &'a str,
    pub start_with_windows: bool,
    pub eco_mode_active: bool,
    pub system_battery_saver: bool,
    pub smooth_lite_active: bool,
    pub displays_scroll: usize,
    pub hotkey_scroll: usize,
    pub integrations_scroll: usize,
    pub editing_field: Option<SettingsTextField>,
    pub edit_buffer: &'a str,
    pub capturing_hotkey: Option<HotkeyAction>,
    pub hotkey_statuses: &'a [(HotkeyAction, bool, String)],
    pub status_message: &'a str,
    pub hover_id: Option<SettingsAction>,
    pub vault: &'a VaultSettingsView,
    pub update: &'a UpdateSettingsView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    Close,
    Minimize,
    SelectSection(SettingsSection),
    SetTheme(ThemeId),
    ToggleShowLyrics,
    ToggleAudioWaves,
    CycleAuraIntensity,
    ToggleHoverOpen,
    ToggleAutoClose,
    ToggleSmartBrowserPeek,
    ToggleOledCare,
    ToggleGameHide,
    ToggleAppLaunchAnimations,
    ToggleHaptics,
    CycleClipTexts,
    CycleClipImages,
    ToggleModClipboard,
    ToggleModShelf,
    ToggleModWeather,
    ToggleModGaming,
    ToggleModVault,
    CycleVaultAutolock,
    CycleVaultServerPreset,
    ToggleVaultShowPassword,
    VaultConnect,
    VaultSendEmail2fa,
    VaultConnectApiKey,
    VaultSyncNow,
    VaultDisconnect,
    ToggleModOtp,
    ToggleOtpWindowsNotifications,
    ToggleSmoothAutoLite,
    ToggleBatteryAlerts,
    ToggleModDiscord,
    AuthorizeDiscord,
    ToggleModNotifications,
    ToggleHdrAll,
    CaptureProfile,
    CycleIslandMonitor,
    RecenterIsland,
    ApplyProfile(usize),
    SetTvProfile(usize),
    SetDesktopProfile(usize),
    DeleteProfile(usize),
    // Integrations
    LaunchOrDetectPlaynite,
    TestOtpCopy,
    ToggleOtpAllowAnyApp,
    RecheckNotifPermission,
    ToggleImapEnabled,
    CycleImapProvider,
    TestImapConnection,
    ClearImapPassword,
    FocusTextField(SettingsTextField),
    PasteGeminiKey,
    ClearGeminiKey,
    // Hotkeys
    StartCaptureHotkey(HotkeyAction),
    ClearHotkey(HotkeyAction),
    SetHotkey(HotkeyAction, HotkeyBinding),
    ResetHotkeys,
    // System
    ToggleStartWithWindows,
    ToggleEcoMode,
    CheckUpdates,
    InstallUpdate,
}

pub(super) use crate::draw::{rounded_rect as rr, set_color as col, to_d2d_rect as d2d_r};

#[allow(clippy::too_many_arguments)]
pub(super) fn text(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    c: ColorRgba,
    s: &str,
    fmt: &AlignedFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) {
    let _ = crate::draw::draw_text(dc, scratch, brush, c, false, s, fmt, rect, align);
}

pub(super) fn draw_btn_bg(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    base: ColorRgba,
    hovered: bool,
) {
    let fill = if hovered {
        base.with_alpha((base.a + 0.14).clamp(0.0, 0.85))
    } else {
        base
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, radius), col(brush, fill));
        if hovered {
            dc.DrawRoundedRectangle(
                &rr(rect, radius),
                col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.28)),
                0.9,
                None,
            );
        }
    }
}

pub(super) fn draw_toggle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    on: bool,
    accent: ColorRgba,
    hovered: bool,
) {
    let track = if on {
        accent.with_alpha(if hovered { 1.0 } else { 0.90 })
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, if hovered { 0.26 } else { 0.16 })
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, rect.h * 0.5), col(brush, track));
        if hovered {
            dc.DrawRoundedRectangle(
                &rr(rect, rect.h * 0.5),
                col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.42)),
                0.9,
                None,
            );
        }
        let kr = rect.h * 0.5 - 3.0;
        let kx = if on { rect.right() - 3.0 - kr } else { rect.x + 3.0 + kr };
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: kx, Y: rect.center_y() }, radiusX: kr, radiusY: kr },
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.98)),
        );
    }
}

pub(super) fn draw_scrollbar(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    track: RectF,
    scroll: usize,
    visible: usize,
    total: usize,
) {
    if total <= visible || visible == 0 {
        return;
    }
    let max_scroll = (total - visible).max(1) as f32;
    let frac = (scroll as f32 / max_scroll).clamp(0.0, 1.0);
    let thumb_h = ((visible as f32 / total as f32) * track.h).clamp(24.0, track.h);
    let thumb_y = track.y + (track.h - thumb_h) * frac;
    let thumb = RectF::new(track.x, thumb_y, track.w, thumb_h);
    unsafe {
        dc.FillRoundedRectangle(&rr(track, track.w * 0.5), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08)));
        dc.FillRoundedRectangle(&rr(thumb, track.w * 0.5), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.34)));
    }
}

pub(super) fn draw_sep(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
    unsafe {
        dc.FillRectangle(&d2d_r(RectF::new(x, y, w, 1.0)), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075)));
    }
}

pub fn paint_settings_frame(d2d: &mut D2dContext, st: &SettingsViewState<'_>) -> Result<()> {
    let dc = &d2d.dc;
    let dwrite = &d2d.shared.dwrite;
    let brush = &d2d.solid_brush;
    let scratch = &mut d2d.utf16_scratch;
    let f = &d2d.formats;
    let theme = theme_spec(st.settings.theme);
    let accent = theme.accent;
    let prim = ColorRgba::from_hex(0xF6F6F9, 0.99);
    let sec = ColorRgba::from_hex(0xB8BCC8, 0.86);
    let muted = ColorRgba::from_hex(0x888E9E, 0.82);

    let full = RectF::new(0.0, 0.0, SETTINGS_WIN_W, SETTINGS_WIN_H);
    unsafe {
        dc.BeginDraw();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        let bg_col = if st.eco_mode_active {
            ColorRgba::from_hex(0x0D0E12, 0.97)
        } else if st.settings.theme.uses_backdrop_blur() {
            ColorRgba::from_hex(0x0D0E12, 0.82)
        } else {
            ColorRgba::from_hex(0x050507, 0.98)
        };
        dc.FillRoundedRectangle(&rr(full, SETTINGS_WIN_RADIUS), col(brush, bg_col));
        dc.DrawRoundedRectangle(
            &rr(RectF::new(0.5, 0.5, SETTINGS_WIN_W - 1.0, SETTINGS_WIN_H - 1.0), SETTINGS_WIN_RADIUS - 0.5),
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14)),
            1.0,
            None,
        );
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 32.0, Y: 28.0 }, radiusX: 7.0, radiusY: 7.0 }, col(brush, accent));
    }

    text(dc, scratch, brush, prim, "Ailand", &f.title, RectF::new(48.0, 12.0, 140.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING);
    text(dc, scratch, brush, muted, "Configuración nativa · v5 Rust", &f.tiny, RectF::new(48.0, 31.0, 240.0, 14.0), DWRITE_TEXT_ALIGNMENT_LEADING);

    let min_r = settings_min_rect();
    let cls_r = settings_close_rect();
    if st.hover_id == Some(SettingsAction::Minimize) {
        unsafe { dc.FillRoundedRectangle(&rr(min_r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12))); }
    }
    if st.hover_id == Some(SettingsAction::Close) {
        unsafe { dc.FillRoundedRectangle(&rr(cls_r, 8.0), col(brush, ColorRgba::from_hex(0xEF4444, 0.35))); }
    }
    text(dc, scratch, brush, sec, "—", &f.label, min_r, DWRITE_TEXT_ALIGNMENT_CENTER);
    text(dc, scratch, brush, prim, "×", &f.clock, cls_r, DWRITE_TEXT_ALIGNMENT_CENTER);

    for (sec_id, r) in settings_tab_rects() {
        let active = st.section == sec_id;
        let hov = st.hover_id == Some(SettingsAction::SelectSection(sec_id));
        if hov && !active {
            unsafe { dc.FillRoundedRectangle(&rr(r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06))); }
        }
        text(
            dc,
            scratch,
            brush,
            if active || hov { prim } else { sec },
            sec_id.label(),
            if active { &f.label } else { &f.chip },
            RectF::new(r.x, r.y, r.w, 22.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        if active {
            unsafe {
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.center_x(), Y: r.bottom() - 2.0 }, radiusX: 2.3, radiusY: 2.3 }, col(brush, accent));
            }
        }
    }
    draw_sep(dc, brush, 24.0, 92.0, SETTINGS_WIN_W - 48.0);

    sections::paint_active_section(dc, dwrite, brush, scratch, f, st, accent, prim, sec, muted);

    draw_sep(dc, brush, 24.0, SETTINGS_WIN_H - 42.0, SETTINGS_WIN_W - 48.0);
    let foot = if st.status_message.is_empty() {
        "Guardado local en %LOCALAPPDATA%\\AilandNative\\cache.db  ·  0 MB al cerrar esta ventana"
    } else {
        st.status_message
    };
    text(dc, scratch, brush, muted, foot, &f.tiny, RectF::new(24.0, SETTINGS_WIN_H - 36.0, SETTINGS_WIN_W - 48.0, 24.0), DWRITE_TEXT_ALIGNMENT_LEADING);

    unsafe { dc.EndDraw(None, None) }
}
