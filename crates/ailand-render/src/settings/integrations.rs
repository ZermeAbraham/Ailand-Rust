//! Scrollable Integrations page painter & hit-tester (OTP, WinRT, IMAP IDLE, Gemini DPAPI,
//! Discord Local RPC, Playnite, and live OTP diagnostics). Zero overlap!

use ailand_core::{imap_preset_by_id, ColorRgba, RectF, SETTINGS_WIN_W};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;

use super::{
    col, draw_sep, draw_toggle, row_pill_rect, row_rect, row_toggle_rect, rr, text,
    SettingsAction, SettingsTextField, SettingsViewState,
};

pub const INTEGRATIONS_TOTAL_ROWS: usize = 17;
pub const INTEGRATIONS_VISIBLE_ROWS: usize = 6;

fn field_value<'a>(st: &'a SettingsViewState<'_>, f: SettingsTextField, fallback: &'a str) -> String {
    if st.editing_field == Some(f) {
        return format!("{}▏", st.edit_buffer);
    }
    fallback.to_string()
}

#[allow(clippy::too_many_arguments)]
fn draw_input_box(
    dc: &ID2D1DeviceContext,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    rect: RectF,
    label: &str,
    active: bool,
    is_placeholder: bool,
    accent: ColorRgba,
    prim: ColorRgba,
    muted: ColorRgba,
) {
    let bg = if active {
        accent.with_alpha(0.16)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.08)
    };
    let border = if active {
        accent.with_alpha(0.85)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.14)
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, 7.0), col(brush, bg));
        dc.DrawRoundedRectangle(&rr(rect, 7.0), col(brush, border), if active { 1.1 } else { 0.7 }, None);
    }
    let tc = if is_placeholder && !active { muted } else { prim };
    text(
        dc,
        scratch,
        brush,
        tc,
        label,
        fmt,
        RectF::new(rect.x + 8.0, rect.y, rect.w - 16.0, rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_integrations_section(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    f: &TextFormats,
    st: &SettingsViewState<'_>,
    accent: ColorRgba,
    prim: ColorRgba,
    sec: ColorRgba,
    muted: ColorRgba,
) {
    let scroll = st.integrations_scroll.min(INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS));
    for vis in 0..INTEGRATIONS_VISIBLE_ROWS {
        let idx = scroll + vis;
        if idx >= INTEGRATIONS_TOTAL_ROWS {
            break;
        }
        let r = row_rect(vis);
        let tog = row_toggle_rect(vis);
        match idx {
            // ── Block 1: OTP & WinRT Notifications ──────────────────────────
            0 => {
                let p_lbl = format!("Notificaciones WinRT · Permiso: {}", st.otp_diag.permission);
                text(dc, scratch, brush, prim, "Notificaciones Windows (WinRT)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 156.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &p_lbl, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 156.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let btn = RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0);
                unsafe { dc.FillRoundedRectangle(&rr(btn, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
                text(dc, scratch, brush, prim, "Reverificar", &f.tiny, btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.mod_notifications, accent);
            }
            1 => {
                text(dc, scratch, brush, prim, "Lector OTP (2FA) · Banner [Pegar]", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 160.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Excluye Win+V y restaura el portapapeles tras pegar", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 160.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let test_otp = RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0);
                unsafe { dc.FillRoundedRectangle(&rr(test_otp, 8.0), col(brush, accent.with_alpha(0.28))); }
                text(dc, scratch, brush, prim, "Probar OTP", &f.tiny, test_otp, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.mod_otp, accent);
            }
            2 => {
                text(dc, scratch, brush, prim, "OTP desde notificaciones Windows", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Desactívalo para usar solo correo IMAP (0 hilos Win)", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.otp_windows_notifications, accent);
            }
            3 => {
                text(dc, scratch, brush, prim, "Aceptar OTP de cualquier app", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Actívalo si tu app de banco/SMS no está en la lista", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.otp_allow_any_app, accent);
            }
            // ── Block 2: Correo OTP en tiempo real (IMAP IDLE) ──────────────
            4 => {
                let (_, preset_lbl, _, _) = imap_preset_by_id(&st.settings.imap_provider);
                text(dc, scratch, brush, prim, "Correo OTP (IMAP IDLE < 2s)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 220.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &st.otp_diag.imap_status, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 220.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let prov_btn = RectF::new(tog.x - 168.0, r.center_y() - 12.0, 160.0, 24.0);
                unsafe { dc.FillRoundedRectangle(&rr(prov_btn, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
                text(dc, scratch, brush, prim, preset_lbl, &f.tiny, prov_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.imap_enabled, accent);
            }
            5 => {
                text(dc, scratch, brush, prim, "Servidor y puerto IMAP", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let host_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 206.0, 26.0);
                let port_r = RectF::new(r.right() - 70.0, r.center_y() - 13.0, 68.0, 26.0);
                let h_val = field_value(st, SettingsTextField::ImapHost, &st.settings.imap_host);
                let p_s = st.settings.imap_port.to_string();
                let p_val = field_value(st, SettingsTextField::ImapPort, &p_s);
                draw_input_box(dc, scratch, brush, &f.tiny, host_r, if h_val.is_empty() { "imap.ejemplo.com" } else { &h_val }, st.editing_field == Some(SettingsTextField::ImapHost), st.settings.imap_host.is_empty(), accent, prim, muted);
                draw_input_box(dc, scratch, brush, &f.tiny, port_r, &p_val, st.editing_field == Some(SettingsTextField::ImapPort), false, accent, prim, muted);
            }
            6 => {
                text(dc, scratch, brush, prim, "Correo IMAP", &f.label, RectF::new(r.x, r.y + 4.0, 190.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let mail_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0);
                let m_val = field_value(st, SettingsTextField::ImapEmail, &st.settings.imap_email);
                draw_input_box(dc, scratch, brush, &f.tiny, mail_r, if m_val.is_empty() { "Clic para escribir correo…" } else { &m_val }, st.editing_field == Some(SettingsTextField::ImapEmail), st.settings.imap_email.is_empty(), accent, prim, muted);
            }
            7 => {
                text(dc, scratch, brush, prim, "Contraseña app (DPAPI)", &f.label, RectF::new(r.x, r.y + 4.0, 190.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let pass_r = RectF::new(r.right() - 294.0, r.center_y() - 13.0, 146.0, 26.0);
                let test_r = RectF::new(r.right() - 140.0, r.center_y() - 13.0, 74.0, 26.0);
                let clr_r = RectF::new(r.right() - 60.0, r.center_y() - 13.0, 58.0, 26.0);
                let disp = if st.editing_field == Some(SettingsTextField::ImapPassword) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count().min(16)))
                } else if st.imap_pass_configured {
                    "•••••••• (cifrada)".into()
                } else {
                    "Clic o Ctrl+V…".into()
                };
                draw_input_box(dc, scratch, brush, &f.tiny, pass_r, &disp, st.editing_field == Some(SettingsTextField::ImapPassword), !st.imap_pass_configured, accent, prim, muted);
                unsafe {
                    dc.FillRoundedRectangle(&rr(test_r, 8.0), col(brush, accent.with_alpha(0.30)));
                    dc.FillRoundedRectangle(&rr(clr_r, 8.0), col(brush, ColorRgba::from_hex(0xEF4444, if st.imap_pass_configured { 0.28 } else { 0.12 })));
                }
                text(dc, scratch, brush, prim, "Probar", &f.tiny, test_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, prim, "Borrar", &f.tiny, clr_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            // ── Block 3: Live OTP Diagnostic card ───────────────────────────
            8 => {
                let d = st.otp_diag;
                let line2 = format!(
                    "Última app: {} · {} {}",
                    d.source_app,
                    d.outcome,
                    if d.timestamp.is_empty() { String::new() } else { format!("({})", d.timestamp) }
                );
                let dot_c = match d.allowed_source {
                    Some(true) => ColorRgba::from_hex(0x4ADE80, 1.0),
                    Some(false) => ColorRgba::from_hex(0xF87171, 1.0),
                    None => muted,
                };
                unsafe {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.x + 5.0, Y: r.y + 15.0 }, radiusX: 3.5, radiusY: 3.5 }, col(brush, dot_c));
                }
                text(dc, scratch, brush, prim, "Diagnóstico OTP en vivo (sin guardar códigos)", &f.label, RectF::new(r.x + 15.0, r.y + 4.0, r.w - 16.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &line2, &f.tiny, RectF::new(r.x + 15.0, r.y + 24.0, r.w - 16.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            }
            // ── Block 4: Gemini API Key (DPAPI) ─────────────────────────────
            9 => {
                text(dc, scratch, brush, prim, "Gemini API Key (DPAPI)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 294.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let g_disp = if st.editing_field == Some(SettingsTextField::GeminiApiKey) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count().min(14)))
                } else if st.gemini_key_configured {
                    "•••••••• (DPAPI)".into()
                } else {
                    "Clic o Pegar…".into()
                };
                text(dc, scratch, brush, if st.gemini_key_configured { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, if st.gemini_key_configured { "Cifrada con DPAPI" } else { "Sin configurar" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 294.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let key_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 142.0, 26.0);
                let paste_r = RectF::new(r.right() - 134.0, r.center_y() - 12.0, 64.0, 24.0);
                let clr_r = RectF::new(r.right() - 62.0, r.center_y() - 12.0, 60.0, 24.0);
                draw_input_box(dc, scratch, brush, &f.tiny, key_r, &g_disp, st.editing_field == Some(SettingsTextField::GeminiApiKey), !st.gemini_key_configured, accent, prim, muted);
                unsafe {
                    dc.FillRoundedRectangle(&rr(paste_r, 8.0), col(brush, accent.with_alpha(0.28)));
                    dc.FillRoundedRectangle(&rr(clr_r, 8.0), col(brush, ColorRgba::from_hex(0xEF4444, if st.gemini_key_configured { 0.28 } else { 0.12 })));
                }
                text(dc, scratch, brush, prim, "Pegar", &f.tiny, paste_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, prim, "Borrar", &f.tiny, clr_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            // ── Block 5: Discord Local RPC + Playnite ───────────────────────
            10 => {
                text(dc, scratch, brush, prim, "Discord Local RPC", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, if st.discord_ipc_online { "Cliente detectado (Named Pipe activo)" } else { "Discord cerrado o no detectado" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.mod_discord, accent);
            }
            11 => {
                text(dc, scratch, brush, prim, "Discord Client ID y Secret", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let id_r = RectF::new(r.right() - 294.0, r.center_y() - 13.0, 140.0, 26.0);
                let sec_r = RectF::new(r.right() - 146.0, r.center_y() - 13.0, 144.0, 26.0);
                let id_val = field_value(st, SettingsTextField::DiscordClientId, &st.settings.discord_client_id);
                let sec_disp = if st.editing_field == Some(SettingsTextField::DiscordSecret) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count().min(12)))
                } else if st.discord_secret_configured {
                    "•••• (DPAPI)".into()
                } else {
                    "Secret (DPAPI)…".into()
                };
                draw_input_box(dc, scratch, brush, &f.tiny, id_r, if id_val.is_empty() { "Client ID…" } else { &id_val }, st.editing_field == Some(SettingsTextField::DiscordClientId), st.settings.discord_client_id.is_empty(), accent, prim, muted);
                draw_input_box(dc, scratch, brush, &f.tiny, sec_r, &sec_disp, st.editing_field == Some(SettingsTextField::DiscordSecret), !st.discord_secret_configured, accent, prim, muted);
            }
            12 => {
                text(dc, scratch, brush, prim, "Canal voz / Juegos / OAuth2", &f.label, RectF::new(r.x, r.y + 4.0, 198.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let url_r = RectF::new(r.right() - 360.0, r.center_y() - 13.0, 144.0, 26.0);
                let trg_r = RectF::new(r.right() - 210.0, r.center_y() - 13.0, 118.0, 26.0);
                let auth_r = RectF::new(r.right() - 86.0, r.center_y() - 13.0, 84.0, 26.0);
                let url_val = field_value(st, SettingsTextField::DiscordChannelUrl, &st.settings.discord_channel_url);
                let trg_val = field_value(st, SettingsTextField::DiscordTriggerGames, &st.settings.discord_trigger_games);
                draw_input_box(dc, scratch, brush, &f.tiny, url_r, if url_val.is_empty() { "URL canal voz…" } else { &url_val }, st.editing_field == Some(SettingsTextField::DiscordChannelUrl), st.settings.discord_channel_url.is_empty(), accent, prim, muted);
                draw_input_box(dc, scratch, brush, &f.tiny, trg_r, if trg_val.is_empty() { "Juegos (cs2,val)" } else { &trg_val }, st.editing_field == Some(SettingsTextField::DiscordTriggerGames), st.settings.discord_trigger_games.is_empty(), accent, prim, muted);
                unsafe { dc.FillRoundedRectangle(&rr(auth_r, 8.0), col(brush, ColorRgba::from_hex(0x5865F2, 0.42))); }
                text(dc, scratch, brush, prim, "Autorizar", &f.tiny, auth_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            13 => {
                text(dc, scratch, brush, prim, "Playnite", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 110.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, if st.playnite_found { "Ejecutable encontrado en el sistema" } else { "No detectado en rutas estándar" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 110.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let p1 = row_pill_rect(vis, 92.0);
                unsafe { dc.FillRoundedRectangle(&rr(p1, 10.0), col(brush, accent.with_alpha(0.28))); }
                text(dc, scratch, brush, prim, if st.playnite_found { "Abrir" } else { "Detectar" }, &f.tiny, p1, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            14 => {
                text(dc, scratch, brush, prim, "Ciudad clima (Open-Meteo)", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Escribe una ciudad y pulsa Enter para geocodificar", &f.sub, RectF::new(r.x, r.y + 23.0, 320.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let city_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0);
                let c_val = field_value(st, SettingsTextField::WeatherCity, "");
                draw_input_box(dc, scratch, brush, &f.tiny, city_r, if c_val.is_empty() { "Ej: Madrid, CDMX, Tokyo…" } else { &c_val }, st.editing_field == Some(SettingsTextField::WeatherCity), st.editing_field != Some(SettingsTextField::WeatherCity), accent, prim, muted);
            }
            // ── Block 6: Smooth-Lite & Battery Alerts ───────────────────────
            15 => {
                let sub = if st.smooth_lite_active {
                    "Activo: Clima/Portapapeles en pausa · Estante y OTP ON"
                } else {
                    "Pausa Clima/Portapapeles cuando Smooth está abierto"
                };
                text(dc, scratch, brush, prim, "Modo ligero automático (Smooth)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, if st.smooth_lite_active { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.smooth_auto_lite, accent);
            }
            16 => {
                text(dc, scratch, brush, prim, "Alertas batería (Mandos + BT)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Avisa al ≤20% / ≤10% (HID/XInput prioritario sobre BT)", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.battery_alerts, accent);
            }
            _ => {}
        }
        draw_sep(dc, brush, r.x, r.bottom(), r.w);
    }

    let info = format!(
        "Mostrando {}-{} de {} (rueda para desplazar · Enter guarda texto)",
        scroll + 1,
        (scroll + INTEGRATIONS_VISIBLE_ROWS).min(INTEGRATIONS_TOTAL_ROWS),
        INTEGRATIONS_TOTAL_ROWS
    );
    text(dc, scratch, brush, muted, &info, &f.tiny, RectF::new(24.0, ailand_core::SETTINGS_WIN_H - 70.0, SETTINGS_WIN_W - 48.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
}

pub(super) fn hit_test_integrations(scroll: usize, px: f32, py: f32) -> Option<SettingsAction> {
    let sc = scroll.min(INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS));
    for vis in 0..INTEGRATIONS_VISIBLE_ROWS {
        let r = row_rect(vis);
        if !r.contains(px, py) {
            continue;
        }
        let tog = row_toggle_rect(vis);
        let idx = sc + vis;
        return match idx {
            0 => {
                let btn = RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0);
                if btn.contains(px, py) {
                    Some(SettingsAction::RecheckNotifPermission)
                } else {
                    Some(SettingsAction::ToggleModNotifications)
                }
            }
            1 => {
                let test_otp = RectF::new(tog.x - 94.0, r.center_y() - 12.0, 86.0, 24.0);
                if test_otp.contains(px, py) {
                    Some(SettingsAction::TestOtpCopy)
                } else {
                    Some(SettingsAction::ToggleModOtp)
                }
            }
            2 => Some(SettingsAction::ToggleOtpWindowsNotifications),
            3 => Some(SettingsAction::ToggleOtpAllowAnyApp),
            4 => {
                let prov_btn = RectF::new(tog.x - 168.0, r.center_y() - 12.0, 160.0, 24.0);
                if prov_btn.contains(px, py) {
                    Some(SettingsAction::CycleImapProvider)
                } else {
                    Some(SettingsAction::ToggleImapEnabled)
                }
            }
            5 => {
                let host_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 206.0, 26.0);
                let port_r = RectF::new(r.right() - 70.0, r.center_y() - 13.0, 68.0, 26.0);
                if host_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapHost))
                } else if port_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapPort))
                } else {
                    None
                }
            }
            6 => {
                let mail_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0);
                if mail_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::ImapEmail))
                } else {
                    None
                }
            }
            7 => {
                let pass_r = RectF::new(r.right() - 294.0, r.center_y() - 13.0, 146.0, 26.0);
                let test_r = RectF::new(r.right() - 140.0, r.center_y() - 13.0, 74.0, 26.0);
                let clr_r = RectF::new(r.right() - 60.0, r.center_y() - 13.0, 58.0, 26.0);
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
                let key_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 142.0, 26.0);
                let paste_r = RectF::new(r.right() - 134.0, r.center_y() - 12.0, 64.0, 24.0);
                let clr_r = RectF::new(r.right() - 62.0, r.center_y() - 12.0, 60.0, 24.0);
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
            10 => Some(SettingsAction::ToggleModDiscord),
            11 => {
                let id_r = RectF::new(r.right() - 294.0, r.center_y() - 13.0, 140.0, 26.0);
                let sec_r = RectF::new(r.right() - 146.0, r.center_y() - 13.0, 144.0, 26.0);
                if id_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordClientId))
                } else if sec_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::DiscordSecret))
                } else {
                    None
                }
            }
            12 => {
                let url_r = RectF::new(r.right() - 360.0, r.center_y() - 13.0, 144.0, 26.0);
                let trg_r = RectF::new(r.right() - 210.0, r.center_y() - 13.0, 118.0, 26.0);
                let auth_r = RectF::new(r.right() - 86.0, r.center_y() - 13.0, 84.0, 26.0);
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
            13 => {
                if row_pill_rect(vis, 92.0).contains(px, py) {
                    Some(SettingsAction::LaunchOrDetectPlaynite)
                } else {
                    None
                }
            }
            14 => {
                let city_r = RectF::new(r.right() - 284.0, r.center_y() - 13.0, 282.0, 26.0);
                if city_r.contains(px, py) {
                    Some(SettingsAction::FocusTextField(SettingsTextField::WeatherCity))
                } else {
                    None
                }
            }
            15 => Some(SettingsAction::ToggleSmoothAutoLite),
            16 => Some(SettingsAction::ToggleBatteryAlerts),
            _ => None,
        };
    }
    None
}
