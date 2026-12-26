//! Native frameless Direct2D painter for the 6-section Ailand Settings Window (0 MB when closed).

use ailand_core::{
    theme_spec, AppSettings, ColorRgba, DisplayAudioProfile, DisplayMonitorInfo, RectF,
    SettingsSection, ThemeId, SETTINGS_WIN_H, SETTINGS_WIN_RADIUS, SETTINGS_WIN_W,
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
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::D2dContext;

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
    ToggleHdrAll,
    CaptureProfile,
    ApplyProfile(usize),
    SetTvProfile(usize),
    SetDesktopProfile(usize),
    DeleteProfile(usize),
    OpenGameBar,
}

#[inline]
fn d2d_c(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[inline]
fn d2d_r(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

#[inline]
fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: d2d_r(r), radiusX: rad, radiusY: rad }
}

#[inline]
fn col(b: &ID2D1SolidColorBrush, c: ColorRgba) -> &ID2D1SolidColorBrush {
    unsafe { b.SetColor(&d2d_c(c)); }
    b
}

#[allow(clippy::too_many_arguments)]
fn text(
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

fn draw_toggle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    on: bool,
    accent: ColorRgba,
) {
    let track = if on {
        accent.with_alpha(0.92)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.16)
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, rect.h * 0.5), col(brush, track));
        let kr = rect.h * 0.5 - 3.0;
        let kx = if on { rect.right() - 3.0 - kr } else { rect.x + 3.0 + kr };
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: kx, Y: rect.center_y() },
                radiusX: kr,
                radiusY: kr,
            },
            col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.98)),
        );
    }
}

fn draw_sep(dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
    unsafe {
        dc.FillRectangle(&d2d_r(RectF::new(x, y, w, 1.0)), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.075)));
    }
}

pub fn settings_tab_rects() -> [(SettingsSection, RectF); 6] {
    let widths = [58.0, 74.0, 68.0, 64.0, 88.0, 60.0];
    let mut x = 24.0;
    let y = 58.0;
    let mut out = [(SettingsSection::General, RectF::empty()); 6];
    for (i, sec) in SettingsSection::ALL.into_iter().enumerate() {
        out[i] = (sec, RectF::new(x, y, widths[i], 28.0));
        x += widths[i] + 12.0;
    }
    out
}

pub fn settings_close_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 44.0, 14.0, 28.0, 28.0)
}

pub fn settings_min_rect() -> RectF {
    RectF::new(SETTINGS_WIN_W - 76.0, 14.0, 28.0, 28.0)
}

fn row_rect(idx: usize) -> RectF {
    RectF::new(24.0, 108.0 + idx as f32 * 52.0, SETTINGS_WIN_W - 48.0, 48.0)
}

fn row_toggle_rect(idx: usize) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - 40.0, r.center_y() - 10.0, 38.0, 20.0)
}

fn row_pill_rect(idx: usize, w: f32) -> RectF {
    let r = row_rect(idx);
    RectF::new(r.right() - w, r.center_y() - 12.0, w, 24.0)
}

pub fn hit_test_settings(
    section: SettingsSection,
    profile_count: usize,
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
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleOledCare); }
            if row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleGameHide); }
            if row_rect(4).contains(px, py) { return Some(SettingsAction::ToggleHaptics); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::CycleClipTexts); }
        }
        SettingsSection::Appearance => {
            let tw = (SETTINGS_WIN_W - 48.0 - 24.0) / 3.0;
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                let r = RectF::new(24.0 + i as f32 * (tw + 12.0), 116.0, tw, 86.0);
                if r.contains(px, py) {
                    return Some(SettingsAction::SetTheme(id));
                }
            }
            if row_rect(2).contains(px, py) { return Some(SettingsAction::ToggleShowLyrics); }
            if row_rect(3).contains(px, py) { return Some(SettingsAction::ToggleAudioWaves); }
            if row_rect(4).contains(px, py) { return Some(SettingsAction::CycleAuraIntensity); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::CycleClipImages); }
        }
        SettingsSection::Displays => {
            let btn_hdr = RectF::new(24.0, 108.0, 148.0, 30.0);
            let btn_cap = RectF::new(182.0, 108.0, 184.0, 30.0);
            if btn_hdr.contains(px, py) { return Some(SettingsAction::ToggleHdrAll); }
            if btn_cap.contains(px, py) { return Some(SettingsAction::CaptureProfile); }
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
            if row_rect(4).contains(px, py) { return Some(SettingsAction::ToggleModOtp); }
            if row_rect(5).contains(px, py) { return Some(SettingsAction::ToggleModDiscord); }
        }
        SettingsSection::Integrations => {
            let gb = RectF::new(24.0, 224.0, 180.0, 32.0);
            if gb.contains(px, py) {
                return Some(SettingsAction::OpenGameBar);
            }
        }
        SettingsSection::System => {}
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
    }

    // Header brand gem + title + window controls
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: 32.0, Y: 28.0 },
                radiusX: 7.0,
                radiusY: 7.0,
            },
            col(brush, accent),
        );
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

    // Borderless section tabs with active dot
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
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: r.center_x(), Y: r.bottom() - 2.0 },
                        radiusX: 2.3,
                        radiusY: 2.3,
                    },
                    col(brush, accent),
                );
            }
        }
    }
    draw_sep(dc, brush, 24.0, 92.0, SETTINGS_WIN_W - 48.0);

    // Active section content
    match st.section {
        SettingsSection::General => {
            let rows = [
                ("Abrir al pasar el cursor", "Expande la píldora tras una breve pausa", st.settings.hover_to_open),
                ("Cerrar al salir el cursor", "Contrae automáticamente el Hub", st.settings.auto_close_on_leave),
                ("Cuidado OLED (pixel-shift)", "Micro-desplazamiento cada 3 min en tema OLED", st.settings.oled_care),
                ("Apagar isla durante juegos", "0% CPU en pantalla completa / emuladores", st.settings.game_mode_hide_island),
                ("Háptica en mando", "Pulsos suaves al navegar la Game Bar", st.settings.gamepad_haptics),
            ];
            for (i, (title, sub, val)) in rows.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(i), *val, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let r = row_rect(5);
            text(dc, scratch, brush, prim, "Límite textos en portapapeles", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 100.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Pulsa para cambiar (15 / 30 / 60 / 100)", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 100.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let pill = row_pill_rect(5, 64.0);
            unsafe { dc.FillRoundedRectangle(&rr(pill, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, &st.settings.clipboard_max_texts.to_string(), &f.chip, pill, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        SettingsSection::Appearance => {
            text(dc, scratch, brush, muted, "TEMA VISUAL", &f.tiny, RectF::new(24.0, 97.0, 160.0, 14.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let tw = (SETTINGS_WIN_W - 48.0 - 24.0) / 3.0;
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                let r = RectF::new(24.0 + i as f32 * (tw + 12.0), 116.0, tw, 86.0);
                let active = st.settings.theme == id;
                let preview_bg = match id {
                    ThemeId::LiquidGlass => ColorRgba::from_hex(0x1E222E, 0.90),
                    ThemeId::AlbumAura => ColorRgba::from_hex(0x3B1838, 0.92),
                    ThemeId::OledPure => ColorRgba::from_hex(0x000000, 0.98),
                };
                unsafe {
                    dc.FillRoundedRectangle(&rr(r, 12.0), col(brush, preview_bg));
                    dc.DrawRoundedRectangle(
                        &rr(r, 12.0),
                        col(brush, if active { prim } else { ColorRgba::new(1.0, 1.0, 1.0, 0.12) }),
                        if active { 1.6 } else { 0.8 },
                        None,
                    );
                    dc.FillRoundedRectangle(
                        &rr(RectF::new(r.x + 24.0, r.y + 22.0, r.w - 48.0, 16.0), 8.0),
                        col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14)),
                    );
                    dc.FillEllipse(
                        &D2D1_ELLIPSE { point: Vector2 { X: r.x + 34.0, Y: r.y + 30.0 }, radiusX: 3.5, radiusY: 3.5 },
                        col(brush, theme_spec(id).accent),
                    );
                }
                text(dc, scratch, brush, prim, id.label(), &f.chip, RectF::new(r.x, r.bottom() - 28.0, r.w, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER);
            }

            let rows = [
                (2, "Letras sincronizadas en la píldora", "Muestra solo el verso activo estilo Nusa", st.settings.show_lyrics),
                (3, "Ondas reactivas al audio", "Respira suavemente con la música", st.settings.audio_reactive_waves),
            ];
            for (idx, title, sub, val) in rows {
                let r = row_rect(idx);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(idx), val, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let r4 = row_rect(4);
            text(dc, scratch, brush, prim, "Intensidad del aura musical", &f.label, RectF::new(r4.x, r4.y + 4.0, r4.w - 90.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Pulsa para alternar (20% / 40% / 70% / 100%)", &f.sub, RectF::new(r4.x, r4.y + 23.0, r4.w - 90.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let p4 = row_pill_rect(4, 62.0);
            unsafe { dc.FillRoundedRectangle(&rr(p4, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, &format!("{}%", st.settings.aura_intensity), &f.chip, p4, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_sep(dc, brush, r4.x, r4.bottom(), r4.w);

            let r5 = row_rect(5);
            text(dc, scratch, brush, prim, "Límite imágenes en portapapeles", &f.label, RectF::new(r5.x, r5.y + 4.0, r5.w - 90.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Pulsa para alternar (5 / 10 / 20 / 40)", &f.sub, RectF::new(r5.x, r5.y + 23.0, r5.w - 90.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let p5 = row_pill_rect(5, 62.0);
            unsafe { dc.FillRoundedRectangle(&rr(p5, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, &st.settings.clipboard_max_images.to_string(), &f.chip, p5, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        SettingsSection::Displays => {
            let btn_hdr = RectF::new(24.0, 108.0, 148.0, 30.0);
            let btn_cap = RectF::new(182.0, 108.0, 184.0, 30.0);
            unsafe {
                dc.FillRoundedRectangle(&rr(btn_hdr, 10.0), col(brush, accent.with_alpha(0.28)));
                dc.FillRoundedRectangle(&rr(btn_cap, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10)));
            }
            text(dc, scratch, brush, prim, "Alternar HDR", &f.chip, btn_hdr, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(dc, scratch, brush, prim, "Capturar perfil actual", &f.chip, btn_cap, DWRITE_TEXT_ALIGNMENT_CENTER);

            if st.profiles.is_empty() {
                text(
                    dc,
                    scratch,
                    brush,
                    muted,
                    "Sin perfiles guardados. Captura tu configuración actual de pantallas y audio.",
                    &f.sub,
                    RectF::new(24.0, 166.0, SETTINGS_WIN_W - 48.0, 30.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
            } else {
                for (i, prof) in st.profiles.iter().take(4).enumerate() {
                    let pr = RectF::new(24.0, 158.0 + i as f32 * 56.0, SETTINGS_WIN_W - 48.0, 48.0);
                    let is_tv = st.settings.tv_profile_id == prof.id;
                    let is_desk = st.settings.desktop_profile_id == prof.id;
                    let sub = format!(
                        "{} monitor(es) · {}",
                        prof.monitors.len(),
                        if prof.audio_name.is_empty() { "Audio actual" } else { &prof.audio_name }
                    );
                    text(dc, scratch, brush, prim, &prof.name, &f.label, RectF::new(pr.x, pr.y + 4.0, 260.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                    text(dc, scratch, brush, muted, &sub, &f.sub, RectF::new(pr.x, pr.y + 23.0, 260.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);

                    let del_r = RectF::new(pr.right() - 26.0, pr.center_y() - 12.0, 24.0, 24.0);
                    let desk_r = RectF::new(del_r.x - 74.0, pr.center_y() - 12.0, 68.0, 24.0);
                    let tv_r = RectF::new(desk_r.x - 48.0, pr.center_y() - 12.0, 42.0, 24.0);
                    let app_r = RectF::new(tv_r.x - 66.0, pr.center_y() - 12.0, 60.0, 24.0);
                    unsafe {
                        dc.FillRoundedRectangle(&rr(app_r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12)));
                        dc.FillRoundedRectangle(&rr(tv_r, 8.0), col(brush, if is_tv { accent.with_alpha(0.45) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.08) }));
                        dc.FillRoundedRectangle(&rr(desk_r, 8.0), col(brush, if is_desk { ColorRgba::from_hex(0x22C55E, 0.35) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.08) }));
                        dc.FillRoundedRectangle(&rr(del_r, 8.0), col(brush, ColorRgba::from_hex(0xEF4444, 0.20)));
                    }
                    text(dc, scratch, brush, prim, "Aplicar", &f.tiny, app_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "TV", &f.tiny, tv_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "Escritorio", &f.tiny, desk_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "×", &f.chip, del_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                    draw_sep(dc, brush, pr.x, pr.bottom(), pr.w);
                }
            }

            let y_mon = 392.0;
            let mon_summary = if st.displays.is_empty() {
                "Monitores activos: no detectados".to_string()
            } else {
                let first: Vec<String> = st
                    .displays
                    .iter()
                    .take(3)
                    .map(|m| {
                        format!(
                            "{} ({}×{}{})",
                            m.name,
                            m.width,
                            m.height,
                            if m.hdr_supported {
                                if m.hdr_enabled { " · HDR ON" } else { " · HDR OFF" }
                            } else {
                                ""
                            }
                        )
                    })
                    .collect();
                first.join("  •  ")
            };
            text(dc, scratch, brush, sec, &mon_summary, &f.tiny, RectF::new(24.0, y_mon, SETTINGS_WIN_W - 48.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING);
        }
        SettingsSection::Modules => {
            let rows = [
                ("Portapapeles", "Historial local con deduplicación SHA-256", st.settings.mod_clipboard),
                ("Estante Drag & Drop", "Arrastra archivos, imágenes y notas", st.settings.mod_shelf),
                ("Clima Open-Meteo", "Lazy, cero tráfico hasta abrir la pestaña", st.settings.mod_weather),
                ("Game Bar & GameTracker", "Detección pasiva + carrusel con mando", st.settings.mod_gaming),
                ("Protección OTP (2FA)", "Exclusión Win+V y de historial al copiar", st.settings.mod_otp),
                ("Discord Local RPC", "Detección Named Pipe bajo demanda", st.settings.mod_discord),
            ];
            for (i, (t, s, v)) in rows.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, t, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, s, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(i), *v, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
        }
        SettingsSection::Integrations => {
            let info = [
                ("Discord Local RPC", if st.discord_ipc_online { "Cliente detectado (Named Pipe activo)" } else { "Discord cerrado o no detectado" }),
                ("Playnite", if st.playnite_found { "Ejecutable encontrado en el sistema" } else { "No detectado en %LOCALAPPDATA%\\Playnite" }),
                ("Lector OTP (Win+V)", "Exclusión de nube y monitor habilitada"),
            ];
            for (i, (k, v)) in info.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, k, &f.label, RectF::new(r.x, r.y + 4.0, r.w, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, v, &f.sub, RectF::new(r.x, r.y + 23.0, r.w, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let gb = RectF::new(24.0, 224.0, 180.0, 32.0);
            unsafe { dc.FillRoundedRectangle(&rr(gb, 12.0), col(brush, accent.with_alpha(0.28))); }
            text(dc, scratch, brush, prim, "Abrir Game Bar", &f.chip, gb, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        SettingsSection::System => {
            let items = [
                ("RAM Privada actual", format!("{:.2} MB", st.private_mb)),
                ("Working Set", format!("{:.2} MB", st.ws_mb)),
                ("Motor gráfico", String::from("D3D11 WARP + DWM HostBackdrop")),
                ("Atajo Game Bar", String::from("Ctrl + Alt + G  (o LB+RB+Back)")),
                ("Atajo Modo Bolita", String::from("Ctrl + Alt + S")),
                ("Atajo Alternar HDR", String::from("Ctrl + Alt + Shift + H")),
            ];
            for (i, (k, v)) in items.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, k, &f.label, RectF::new(r.x, r.y, 240.0, r.h), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, v, &f.chip, RectF::new(r.x + 240.0, r.y, r.w - 240.0, r.h), DWRITE_TEXT_ALIGNMENT_TRAILING);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
        }
    }

    // Footer status
    draw_sep(dc, brush, 24.0, SETTINGS_WIN_H - 42.0, SETTINGS_WIN_W - 48.0);
    let foot = if st.status_message.is_empty() {
        "Guardado local en %LOCALAPPDATA%\\AilandNative\\cache.db  ·  0 MB al cerrar esta ventana"
    } else {
        st.status_message
    };
    text(dc, scratch, brush, muted, foot, &f.tiny, RectF::new(24.0, SETTINGS_WIN_H - 36.0, SETTINGS_WIN_W - 48.0, 24.0), DWRITE_TEXT_ALIGNMENT_LEADING);

    unsafe { dc.EndDraw(None, None) }
}
