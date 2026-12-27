//! Native frameless Direct2D painter for the 7-section Ailand Settings Window (0 MB when closed).

mod sections;

use ailand_core::{
    theme_spec, AppSettings, ColorRgba, DisplayAudioProfile, DisplayMonitorInfo, HotkeyAction,
    HotkeyBinding, RectF, SettingsSection, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_RADIUS,
    SETTINGS_WIN_W,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::D2dContext;

pub const HOTKEY_VISIBLE_ROWS: usize = 6;

/// Snapshot rendered by `paint_settings_frame`.
pub struct SettingsViewState<'a> {
    pub section: SettingsSection,
    pub settings: &'a AppSettings,
    pub displays: &'a [DisplayMonitorInfo],
    pub profiles: &'a [DisplayAudioProfile],
    pub private_mb: f32,
    pub ws_mb: f32,
    pub discord_ipc_online: bool,
    pub playnite_found: bool,
    pub gemini_key_configured: bool,
    pub gamepad_summary: &'a str,
    pub hotkey_scroll: usize,
    pub capturing_hotkey: Option<HotkeyAction>,
    pub hotkey_statuses: &'a [(HotkeyAction, bool, String)],
    pub status_message: &'a str,
    pub hover_id: Option<SettingsAction>,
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
    ToggleHaptics,
    CycleClipTexts,
    CycleClipImages,
    ToggleModClipboard,
    ToggleModShelf,
    ToggleModWeather,
    ToggleModGaming,
    ToggleModOtp,
    ToggleModDiscord,
    ToggleModNotifications,
    ToggleHdrAll,
    CaptureProfile,
    ApplyProfile(usize),
    SetTvProfile(usize),
    SetDesktopProfile(usize),
    DeleteProfile(usize),
    // Integrations
    LaunchOrDetectPlaynite,
    TestOtpCopy,
    PasteGeminiKey,
    ClearGeminiKey,
    // Hotkeys
    StartCaptureHotkey(HotkeyAction),
    ClearHotkey(HotkeyAction),
    SetHotkey(HotkeyAction, HotkeyBinding),
    ResetHotkeys,
    // System
    CheckUpdates,
}

#[inline]
pub(super) fn d2d_c(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[inline]
pub(super) fn d2d_r(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

#[inline]
pub(super) fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: d2d_r(r), radiusX: rad, radiusY: rad }
}

#[inline]
pub(super) fn col(b: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { b.SetColor(&d2d_c(c)); }
    b
}

#[allow(clippy::too_many_arguments)]
pub(super) fn text(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    c: ColorRgba,
    s: &str,
    fmt: &IDWriteTextFormat,
    rect: RectF,
    align: DWRITE_TEXT_ALIGNMENT,
) {
    scratch.clear();
    scratch.extend(s.encode_utf16());
    unsafe {
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        dc.DrawText(
            scratch,
            fmt,
            &d2d_r(rect),
            col(brush, c),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub(super) fn draw_toggle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    on: bool,
    accent: ColorRgba,
) {
    let track = if on { accent.with_alpha(0.92) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.16) };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, rect.h * 0.5), col(brush, track));
        let kr = rect.h * 0.5 - 3.0;
        let kx = if on { rect.right() - 3.0 - kr } else { rect.x + 3.0 + kr };
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: kx, Y: rect.center_y() }, radiusX: kr, radiusY: kr },
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.98)),
        );
    }
}

pub(super) fn draw_sep(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
    unsafe {
        dc.FillRectangle(&d2d_r(RectF::new(x, y, w, 1.0)), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075)));
    }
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

pub(super) fn row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 106.0 + idx as f32 * 52.0, SETTINGS_WIN_W - 48.0, 48.0)
}

pub(super) fn row_toggle_rect(idx: usize) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

pub(super) fn row_pill_rect(idx: usize, w: f32) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - w, r.center_y() - 12.0, w, 24.0)
}

pub(super) fn hotkey_row_rects(vis_idx: usize) -> (RectF, RectF, RectF) {
    let r = row_rect(vis_idx);
    let clr = RectF::new(r.right() - 26.0, r.center_y() - 12.0, 24.0, 24.0);
    let pill = RectF::new(clr.x - 166.0, r.center_y() - 12.0, 158.0, 24.0);
    (r, pill, clr)
}

pub(super) fn hotkey_reset_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 24.0 - 188.0, SETTINGS_WIN_H - 76.0, 188.0, 26.0)
}

pub fn hit_test_settings(
    section: SettingsSection,
    profile_count: usize,
    hotkey_scroll: usize,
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
            if row_rect(0).contains(px, py) { return Some(SettingsAction::ToggleHoverOpen); }
            if row_rect(1).contains(px, py) { return Some(SettingsAction::ToggleAutoClose); }
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleSmartBrowserPeek); }
            if row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleOledCare); }
            if row_rect(4).contains(px, py) { return Some(SettingsAction::ToggleGameHide); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::ToggleHaptics); }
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
            if RectF::new(24.0, 108.0, 148.0, 30.0).contains(px, py) {
                return Some(SettingsAction::ToggleHdrAll);
            }
            if RectF::new(182.0, 108.0, 184.0, 30.0).contains(px, py) {
                return Some(SettingsAction::CaptureProfile);
            }
            for i in 0..profile_count.min(4) {
                let pr = RectF::new(24.0, 158.0 + i as f32 * 56.0, SETTINGS_WIN_W - 48.0, 48.0);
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
            // Row 0: Discord RPC toggle
            if row_rect(0).contains(px, py) { return Some(SettingsAction::ToggleModDiscord); }
            // Row 1: Playnite button
            if row_pill_rect(1, 92.0).contains(px, py) { return Some(SettingsAction::LaunchOrDetectPlaynite); }
            // Row 2: WinRT Notifications toggle
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleModNotifications); }
            // Row 3: OTP Reader (Test button + toggle)
            if row_toggle_rect(3).contains(px, py) { return Some(SettingsAction::ToggleModOtp); }
            let test_otp = RectF::new(row_toggle_rect(3).x - 94.0, row_rect(3).center_y() - 12.0, 84.0, 24.0);
            if test_otp.contains(px, py) { return Some(SettingsAction::TestOtpCopy); }
            // Row 4: Gemini API Key (DPAPI): Paste + Clear
            let clr_r = RectF::new(row_rect(4).right() - 62.0, row_rect(4).center_y() - 12.0, 60.0, 24.0);
            let paste_r = RectF::new(clr_r.x - 72.0, row_rect(4).center_y() - 12.0, 64.0, 24.0);
            if clr_r.contains(px, py) { return Some(SettingsAction::ClearGeminiKey); }
            if paste_r.contains(px, py) { return Some(SettingsAction::PasteGeminiKey); }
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
            let upd_btn = RectF::new(24.0, SETTINGS_WIN_H - 78.0, 174.0, 26.0);
            if upd_btn.contains(px, py) {
                return Some(SettingsAction::CheckUpdates);
            }
        }
    }
    None
}

pub fn paint_settings_frame(d2d: &mut D2dContext, st: &SettingsViewState<'_>) -> Result<()> {
    let dc = &d2d.dc;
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
        let bg_col = if st.settings.theme.uses_backdrop_blur() {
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

    sections::paint_active_section(dc, brush, scratch, f, st, accent, prim, sec, muted);

    draw_sep(dc, brush, 24.0, SETTINGS_WIN_H - 42.0, SETTINGS_WIN_W - 48.0);
    let foot = if st.status_message.is_empty() {
        "Guardado local en %LOCALAPPDATA%\\AilandNative\\cache.db  ·  0 MB al cerrar esta ventana"
    } else {
        st.status_message
    };
    text(dc, scratch, brush, muted, foot, &f.tiny, RectF::new(24.0, SETTINGS_WIN_H - 36.0, SETTINGS_WIN_W - 48.0, 24.0), DWRITE_TEXT_ALIGNMENT_LEADING);

    unsafe { dc.EndDraw(None, None) }
}
