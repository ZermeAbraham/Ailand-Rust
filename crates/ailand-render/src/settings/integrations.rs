//! Scrollable Integrations page painter (OTP, WinRT, IMAP IDLE, Gemini DPAPI,
//! Discord Local RPC, Playnite, and live OTP diagnostics).
//! Uses shared rects from `integrations_layout`, hover feedback, unlimited password dots,
//! and real horizontal caret scrolling via `IDWriteTextLayout`.

use ailand_core::{imap_preset_by_id, ColorRgba, RectF, SETTINGS_WIN_W};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS,
};
use windows_numerics::Vector2;

use crate::d2d::{AlignedFormat, TextFormats};

use super::integrations_layout::{
    integ_discord_cred_rects, integ_discord_voice_rects, integ_gemini_rects,
    integ_imap_host_port_rects, integ_imap_mail_rect, integ_imap_pass_rects, integ_imap_prov_rect,
    integ_notif_recheck_rect, integ_otp_test_rect, integ_playnite_btn_rect,
    integ_vault_api_rects, integ_vault_auth_rects, integ_vault_autolock_rect,
    integ_vault_cred_rects, integ_vault_server_rects, integ_weather_city_rect,
};
use super::{
    col, d2d_r, draw_btn_bg, draw_scrollbar, draw_sep, draw_toggle, row_rect, row_toggle_rect, rr,
    text, SettingsAction, SettingsTextField, SettingsViewState, INTEGRATIONS_TOTAL_ROWS,
    INTEGRATIONS_VISIBLE_ROWS,
};

fn field_value<'a>(st: &'a SettingsViewState<'_>, f: SettingsTextField, fallback: &'a str) -> String {
    if st.editing_field == Some(f) {
        return format!("{}▏", st.edit_buffer);
    }
    fallback.to_string()
}

#[allow(clippy::too_many_arguments)]
fn draw_input_box(
    dc: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    brush: &ID2D1SolidColorBrush,
    fmt_inactive: &AlignedFormat,
    fmt_active: &IDWriteTextFormat,
    rect: RectF,
    label: &str,
    active: bool,
    hovered: bool,
    is_placeholder: bool,
    accent: ColorRgba,
    prim: ColorRgba,
    muted: ColorRgba,
) {
    let bg = if active {
        accent.with_alpha(0.18)
    } else if hovered {
        ColorRgba::new(1.0, 1.0, 1.0, 0.13)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.08)
    };
    let border = if active {
        accent.with_alpha(0.90)
    } else if hovered {
        ColorRgba::new(1.0, 1.0, 1.0, 0.30)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.14)
    };
    unsafe {
        dc.FillRoundedRectangle(&rr(rect, 7.0), col(brush, bg));
        dc.DrawRoundedRectangle(&rr(rect, 7.0), col(brush, border), if active { 1.1 } else { 0.8 }, None);
    }
    let tc = if is_placeholder && !active { muted } else { prim };
    let inner_w = (rect.w - 16.0).max(8.0);
    if active {
        scratch.clear();
        scratch.extend(label.encode_utf16());
        if let Ok(layout) = unsafe { dwrite.CreateTextLayout(scratch, fmt_active, 4096.0, rect.h) } {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let scroll_x = if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                (metrics.widthIncludingTrailingWhitespace - inner_w).max(0.0)
            } else {
                0.0
            };
            let clip = d2d_r(RectF::new(rect.x + 8.0, rect.y, inner_w, rect.h));
            unsafe {
                dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                dc.DrawTextLayout(
                    Vector2 { X: rect.x + 8.0 - scroll_x, Y: rect.y },
                    &layout,
                    col(brush, tc),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                dc.PopAxisAlignedClip();
            }
            return;
        }
    }
    text(
        dc,
        scratch,
        brush,
        tc,
        label,
        fmt_inactive,
        RectF::new(rect.x + 8.0, rect.y, inner_w, rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_integrations_section(
    dc: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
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
    let hov = |act: SettingsAction| st.hover_id == Some(act);
    for vis in 0..INTEGRATIONS_VISIBLE_ROWS {
        let idx = scroll + vis;
        if idx >= INTEGRATIONS_TOTAL_ROWS {
            break;
        }
        let r = row_rect(vis);
        let tog = row_toggle_rect(vis);
        match idx {
            0 => {
                let p_lbl = format!("Notificaciones WinRT · Permiso: {}", st.otp_diag.permission);
                text(dc, scratch, brush, prim, "Notificaciones Windows (WinRT)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 156.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &p_lbl, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 156.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let btn = integ_notif_recheck_rect(vis);
                draw_btn_bg(dc, brush, btn, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::RecheckNotifPermission));
                text(dc, scratch, brush, prim, "Reverificar", &f.tiny, btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.mod_notifications, accent, hov(SettingsAction::ToggleModNotifications));
            }
            1 => {
                text(dc, scratch, brush, prim, "Lector OTP (2FA) · Banner [Pegar]", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 160.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Excluye Win+V y restaura el portapapeles tras pegar", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 160.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let test_otp = integ_otp_test_rect(vis);
                draw_btn_bg(dc, brush, test_otp, 8.0, accent.with_alpha(0.28), hov(SettingsAction::TestOtpCopy));
                text(dc, scratch, brush, prim, "Probar OTP", &f.tiny, test_otp, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.mod_otp, accent, hov(SettingsAction::ToggleModOtp));
            }
            2 => {
                text(dc, scratch, brush, prim, "OTP desde notificaciones Windows", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Desactívalo para usar solo correo IMAP (0 hilos Win)", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.otp_windows_notifications, accent, hov(SettingsAction::ToggleOtpWindowsNotifications));
            }
            3 => {
                text(dc, scratch, brush, prim, "Aceptar OTP de cualquier app", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Actívalo si tu app de banco/SMS no está en la lista", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.otp_allow_any_app, accent, hov(SettingsAction::ToggleOtpAllowAnyApp));
            }
            4 => {
                let (_, preset_lbl, _, _) = imap_preset_by_id(&st.settings.imap_provider);
                text(dc, scratch, brush, prim, "Correo OTP (IMAP IDLE < 2s)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 220.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &st.otp_diag.imap_status, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 220.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let prov_btn = integ_imap_prov_rect(vis);
                draw_btn_bg(dc, brush, prov_btn, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::CycleImapProvider));
                text(dc, scratch, brush, prim, preset_lbl, &f.tiny, prov_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.imap_enabled, accent, hov(SettingsAction::ToggleImapEnabled));
            }
            5 => {
                text(dc, scratch, brush, prim, "Servidor y puerto IMAP", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (host_r, port_r) = integ_imap_host_port_rects(vis);
                let h_val = field_value(st, SettingsTextField::ImapHost, &st.settings.imap_host);
                let p_s = st.settings.imap_port.to_string();
                let p_val = field_value(st, SettingsTextField::ImapPort, &p_s);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, host_r, if h_val.is_empty() { "imap.ejemplo.com" } else { &h_val }, st.editing_field == Some(SettingsTextField::ImapHost), hov(SettingsAction::FocusTextField(SettingsTextField::ImapHost)), st.settings.imap_host.is_empty(), accent, prim, muted);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, port_r, &p_val, st.editing_field == Some(SettingsTextField::ImapPort), hov(SettingsAction::FocusTextField(SettingsTextField::ImapPort)), false, accent, prim, muted);
            }
            6 => {
                text(dc, scratch, brush, prim, "Correo IMAP", &f.label, RectF::new(r.x, r.y + 4.0, 190.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let mail_r = integ_imap_mail_rect(vis);
                let m_val = field_value(st, SettingsTextField::ImapEmail, &st.settings.imap_email);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, mail_r, if m_val.is_empty() { "Clic para escribir correo…" } else { &m_val }, st.editing_field == Some(SettingsTextField::ImapEmail), hov(SettingsAction::FocusTextField(SettingsTextField::ImapEmail)), st.settings.imap_email.is_empty(), accent, prim, muted);
            }
            7 => {
                text(dc, scratch, brush, prim, "Contraseña app (DPAPI)", &f.label, RectF::new(r.x, r.y + 4.0, 190.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (pass_r, test_r, clr_r) = integ_imap_pass_rects(vis);
                let disp = if st.editing_field == Some(SettingsTextField::ImapPassword) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count()))
                } else if st.imap_pass_configured {
                    "•••••••• (cifrada)".into()
                } else {
                    "Clic o Ctrl+V…".into()
                };
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, pass_r, &disp, st.editing_field == Some(SettingsTextField::ImapPassword), hov(SettingsAction::FocusTextField(SettingsTextField::ImapPassword)), !st.imap_pass_configured, accent, prim, muted);
                draw_btn_bg(dc, brush, test_r, 8.0, accent.with_alpha(0.30), hov(SettingsAction::TestImapConnection));
                draw_btn_bg(dc, brush, clr_r, 8.0, ColorRgba::from_hex(0xEF4444, if st.imap_pass_configured { 0.28 } else { 0.12 }), hov(SettingsAction::ClearImapPassword));
                text(dc, scratch, brush, prim, "Probar", &f.tiny, test_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, prim, "Borrar", &f.tiny, clr_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            8 => {
                let d = st.otp_diag;
                let line2 = format!("Última app: {} · {} {}", d.source_app, d.outcome, if d.timestamp.is_empty() { String::new() } else { format!("({})", d.timestamp) });
                let dot_c = match d.allowed_source {
                    Some(true) => ColorRgba::from_hex(0x4ADE80, 1.0),
                    Some(false) => ColorRgba::from_hex(0xF87171, 1.0),
                    None => muted,
                };
                unsafe { dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.x + 5.0, Y: r.y + 15.0 }, radiusX: 3.5, radiusY: 3.5 }, col(brush, dot_c)); }
                text(dc, scratch, brush, prim, "Diagnóstico OTP en vivo (sin guardar códigos)", &f.label, RectF::new(r.x + 15.0, r.y + 4.0, r.w - 16.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, &line2, &f.tiny, RectF::new(r.x + 15.0, r.y + 24.0, r.w - 16.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            }
            9 => {
                text(dc, scratch, brush, prim, "Gemini API Key (DPAPI)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 294.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let g_disp = if st.editing_field == Some(SettingsTextField::GeminiApiKey) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count()))
                } else if st.gemini_key_configured {
                    "•••••••• (DPAPI)".into()
                } else {
                    "Clic o Pegar…".into()
                };
                text(dc, scratch, brush, if st.gemini_key_configured { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, if st.gemini_key_configured { "Cifrada con DPAPI" } else { "Sin configurar" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 294.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (key_r, paste_r, clr_r) = integ_gemini_rects(vis);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, key_r, &g_disp, st.editing_field == Some(SettingsTextField::GeminiApiKey), hov(SettingsAction::FocusTextField(SettingsTextField::GeminiApiKey)), !st.gemini_key_configured, accent, prim, muted);
                draw_btn_bg(dc, brush, paste_r, 8.0, accent.with_alpha(0.28), hov(SettingsAction::PasteGeminiKey));
                draw_btn_bg(dc, brush, clr_r, 8.0, ColorRgba::from_hex(0xEF4444, if st.gemini_key_configured { 0.28 } else { 0.12 }), hov(SettingsAction::ClearGeminiKey));
                text(dc, scratch, brush, prim, "Pegar", &f.tiny, paste_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, prim, "Borrar", &f.tiny, clr_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            10 => {
                text(dc, scratch, brush, prim, "Discord Local RPC", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, if st.discord_ipc_online { "Cliente detectado (Named Pipe activo)" } else { "Discord cerrado o no detectado" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.mod_discord, accent, hov(SettingsAction::ToggleModDiscord));
            }
            11 => {
                text(dc, scratch, brush, prim, "Discord Client ID y Secret", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (id_r, sec_r) = integ_discord_cred_rects(vis);
                let id_val = field_value(st, SettingsTextField::DiscordClientId, &st.settings.discord_client_id);
                let sec_disp = if st.editing_field == Some(SettingsTextField::DiscordSecret) {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count()))
                } else if st.discord_secret_configured {
                    "•••• (DPAPI)".into()
                } else {
                    "Secret (DPAPI)…".into()
                };
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, id_r, if id_val.is_empty() { "Client ID…" } else { &id_val }, st.editing_field == Some(SettingsTextField::DiscordClientId), hov(SettingsAction::FocusTextField(SettingsTextField::DiscordClientId)), st.settings.discord_client_id.is_empty(), accent, prim, muted);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, sec_r, &sec_disp, st.editing_field == Some(SettingsTextField::DiscordSecret), hov(SettingsAction::FocusTextField(SettingsTextField::DiscordSecret)), !st.discord_secret_configured, accent, prim, muted);
            }
            12 => {
                text(dc, scratch, brush, prim, "Canal voz / Juegos / OAuth2", &f.label, RectF::new(r.x, r.y + 4.0, 198.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (url_r, trg_r, auth_r) = integ_discord_voice_rects(vis);
                let url_val = field_value(st, SettingsTextField::DiscordChannelUrl, &st.settings.discord_channel_url);
                let trg_val = field_value(st, SettingsTextField::DiscordTriggerGames, &st.settings.discord_trigger_games);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, url_r, if url_val.is_empty() { "URL canal voz…" } else { &url_val }, st.editing_field == Some(SettingsTextField::DiscordChannelUrl), hov(SettingsAction::FocusTextField(SettingsTextField::DiscordChannelUrl)), st.settings.discord_channel_url.is_empty(), accent, prim, muted);
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, trg_r, if trg_val.is_empty() { "Juegos (cs2,val)" } else { &trg_val }, st.editing_field == Some(SettingsTextField::DiscordTriggerGames), hov(SettingsAction::FocusTextField(SettingsTextField::DiscordTriggerGames)), st.settings.discord_trigger_games.is_empty(), accent, prim, muted);
                draw_btn_bg(dc, brush, auth_r, 8.0, ColorRgba::from_hex(0x5865F2, 0.42), hov(SettingsAction::AuthorizeDiscord));
                text(dc, scratch, brush, prim, "Autorizar", &f.tiny, auth_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            13 => {
                text(dc, scratch, brush, prim, "Playnite", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 110.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, if st.playnite_found { "Ejecutable encontrado en el sistema" } else { "No detectado en rutas estándar" }, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 110.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let p1 = integ_playnite_btn_rect(vis);
                draw_btn_bg(dc, brush, p1, 10.0, accent.with_alpha(0.28), hov(SettingsAction::LaunchOrDetectPlaynite));
                text(dc, scratch, brush, prim, if st.playnite_found { "Abrir" } else { "Detectar" }, &f.tiny, p1, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            14 => {
                text(dc, scratch, brush, prim, "Ciudad clima (Open-Meteo)", &f.label, RectF::new(r.x, r.y + 4.0, 210.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Escribe una ciudad y pulsa Enter para geocodificar", &f.sub, RectF::new(r.x, r.y + 23.0, 320.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let city_r = integ_weather_city_rect(vis);
                let c_val = field_value(st, SettingsTextField::WeatherCity, "");
                draw_input_box(dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, city_r, if c_val.is_empty() { "Ej: Madrid, CDMX, Tokyo…" } else { &c_val }, st.editing_field == Some(SettingsTextField::WeatherCity), hov(SettingsAction::FocusTextField(SettingsTextField::WeatherCity)), st.editing_field != Some(SettingsTextField::WeatherCity), accent, prim, muted);
            }
            15 => {
                let sub = if st.smooth_lite_active { "Activo: Clima/Portapapeles en pausa · Estante y OTP ON" } else { "Pausa Clima/Portapapeles cuando Smooth está abierto" };
                text(dc, scratch, brush, prim, "Modo ligero automático (Smooth)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, if st.smooth_lite_active { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.smooth_auto_lite, accent, hov(SettingsAction::ToggleSmoothAutoLite));
            }
            16 => {
                text(dc, scratch, brush, prim, "Alertas batería (Mandos + BT)", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Avisa al ≤20% / ≤10% (HID/XInput prioritario sobre BT)", &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, tog, st.settings.battery_alerts, accent, hov(SettingsAction::ToggleBatteryAlerts));
            }
            17 => {
                let v = st.vault;
                let (sub_txt, sub_col) = if !v.status_text.is_empty() {
                    let c = if v.is_error {
                        ColorRgba::from_hex(0xF87171, 0.96)
                    } else if v.connected {
                        ColorRgba::from_hex(0x4ADE80, 0.94)
                    } else {
                        sec
                    };
                    (v.status_text.clone(), c)
                } else if v.connected {
                    let hello_tag = if v.hello_enrolled { " · Hello TPM" } else { "" };
                    (
                        format!("Conectada: {} · {} entradas{hello_tag}", v.email, v.item_count),
                        ColorRgba::from_hex(0x4ADE80, 0.94),
                    )
                } else {
                    ("Desconectada · Vincula tu cuenta abajo (0 claves en disco)".to_string(), muted)
                };
                text(dc, scratch, brush, prim, "Bóveda Bitwarden / Vaultwarden", &f.label, RectF::new(r.x, r.y + 4.0, r.w - 156.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sub_col, &sub_txt, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 156.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let lock_btn = integ_vault_autolock_rect(vis);
                draw_btn_bg(dc, brush, lock_btn, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::CycleVaultAutolock));
                text(dc, scratch, brush, prim, &format!("Auto {}m", st.settings.vault_autolock_mins), &f.tiny, lock_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_toggle(dc, brush, tog, st.settings.mod_vault, accent, hov(SettingsAction::ToggleModVault));
            }
            18 => {
                text(dc, scratch, brush, prim, "Servidor Bitwarden", &f.label, RectF::new(r.x, r.y + 4.0, 196.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (preset_r, url_r) = integ_vault_server_rects(vis);
                let low = st.vault.server_url.trim().to_ascii_lowercase();
                let preset_lbl = if low.contains("bitwarden.eu") {
                    "EU .eu"
                } else if low.is_empty() || low.contains("bitwarden.com") {
                    "US .com"
                } else {
                    "Custom"
                };
                draw_btn_bg(dc, brush, preset_r, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::CycleVaultServerPreset));
                text(dc, scratch, brush, prim, preset_lbl, &f.tiny, preset_r, DWRITE_TEXT_ALIGNMENT_CENTER);
                let u_val = field_value(st, SettingsTextField::VaultServerUrl, &st.vault.server_url);
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, url_r,
                    if u_val.is_empty() { "https://vault.bitwarden.com" } else { &u_val },
                    st.editing_field == Some(SettingsTextField::VaultServerUrl),
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultServerUrl)),
                    st.vault.server_url.is_empty(), accent, prim, muted,
                );
            }
            19 => {
                text(dc, scratch, brush, prim, "Cuenta y clave maestra", &f.label, RectF::new(r.x, r.y + 4.0, 196.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (email_r, pass_r, eye_r) = integ_vault_cred_rects(vis);
                let m_val = field_value(st, SettingsTextField::VaultEmail, &st.vault.email);
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, email_r,
                    if m_val.is_empty() { "Correo Bitwarden…" } else { &m_val },
                    st.editing_field == Some(SettingsTextField::VaultEmail),
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultEmail)),
                    st.vault.email.is_empty(), accent, prim, muted,
                );
                let pw_editing = st.editing_field == Some(SettingsTextField::VaultMasterPassword);
                let pw_disp = if pw_editing {
                    if st.vault.show_master_pass {
                        format!("{}▏", st.edit_buffer)
                    } else {
                        format!("{}▏", "•".repeat(st.edit_buffer.chars().count()))
                    }
                } else if st.vault.master_pass_len > 0 {
                    format!("•••• ({} en RAM)", st.vault.master_pass_len)
                } else {
                    "Clave maestra (RAM)…".into()
                };
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, pass_r,
                    &pw_disp, pw_editing,
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultMasterPassword)),
                    st.vault.master_pass_len == 0 && !pw_editing, accent, prim, muted,
                );
                let eye_bg = if st.vault.show_master_pass {
                    accent.with_alpha(0.32)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.10)
                };
                draw_btn_bg(dc, brush, eye_r, 7.0, eye_bg, hov(SettingsAction::ToggleVaultShowPassword));
                text(
                    dc, scratch, brush, prim,
                    if st.vault.show_master_pass { "Ocu" } else { "Ver" },
                    &f.tiny, eye_r, DWRITE_TEXT_ALIGNMENT_CENTER,
                );
            }
            20 => {
                text(dc, scratch, brush, prim, "2FA / Verificación", &f.label, RectF::new(r.x, r.y + 4.0, 196.0, 38.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (code_r, email_btn, connect_btn, out_btn) = integ_vault_auth_rects(vis);
                let c_ph = if st.vault.new_device_needed {
                    "Código Email"
                } else if st.vault.two_factor_needed {
                    "Código 2FA"
                } else {
                    "2FA (opc.)"
                };
                let c_val = field_value(st, SettingsTextField::VaultTwoFactorCode, &st.vault.two_factor_code);
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, code_r,
                    if c_val.is_empty() { c_ph } else { &c_val },
                    st.editing_field == Some(SettingsTextField::VaultTwoFactorCode),
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultTwoFactorCode)),
                    st.vault.two_factor_code.is_empty(), accent, prim, muted,
                );
                let email_bg = if st.vault.has_email_2fa || st.vault.two_factor_needed {
                    accent.with_alpha(0.24)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.10)
                };
                draw_btn_bg(dc, brush, email_btn, 8.0, email_bg, hov(SettingsAction::VaultSendEmail2fa));
                text(dc, scratch, brush, prim, "Email 2FA", &f.tiny, email_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                let conn_lbl = if st.vault.busy {
                    "Conectando…"
                } else if st.vault.connected {
                    "Sincronizar"
                } else {
                    "Conectar"
                };
                draw_btn_bg(dc, brush, connect_btn, 8.0, accent.with_alpha(0.36), hov(SettingsAction::VaultConnect));
                text(dc, scratch, brush, prim, conn_lbl, &f.tiny, connect_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_btn_bg(
                    dc, brush, out_btn, 8.0,
                    ColorRgba::from_hex(0xEF4444, if st.vault.connected { 0.30 } else { 0.14 }),
                    hov(SettingsAction::VaultDisconnect),
                );
                text(dc, scratch, brush, prim, "Salir", &f.tiny, out_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            21 => {
                text(dc, scratch, brush, prim, "API Key (opcional)", &f.label, RectF::new(r.x, r.y + 4.0, 196.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, "Evita Captcha/Passkey (usa clave maestra)", &f.tiny, RectF::new(r.x, r.y + 24.0, 196.0, 16.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let (id_r, sec_r, btn_r) = integ_vault_api_rects(vis);
                let id_val = field_value(st, SettingsTextField::VaultApiClientId, &st.vault.api_client_id);
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, id_r,
                    if id_val.is_empty() { "client_id…" } else { &id_val },
                    st.editing_field == Some(SettingsTextField::VaultApiClientId),
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultApiClientId)),
                    st.vault.api_client_id.is_empty(), accent, prim, muted,
                );
                let sec_editing = st.editing_field == Some(SettingsTextField::VaultApiClientSecret);
                let sec_disp = if sec_editing {
                    format!("{}▏", "•".repeat(st.edit_buffer.chars().count()))
                } else if st.vault.api_secret_set {
                    "•••• (listo)".into()
                } else {
                    "client_secret…".into()
                };
                draw_input_box(
                    dc, dwrite, scratch, brush, &f.tiny, &f.tiny_untrimmed, sec_r,
                    &sec_disp, sec_editing,
                    hov(SettingsAction::FocusTextField(SettingsTextField::VaultApiClientSecret)),
                    !st.vault.api_secret_set && !sec_editing, accent, prim, muted,
                );
                draw_btn_bg(dc, brush, btn_r, 8.0, accent.with_alpha(0.32), hov(SettingsAction::VaultConnectApiKey));
                text(dc, scratch, brush, prim, "Conectar API", &f.tiny, btn_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            _ => {}
        }
        draw_sep(dc, brush, r.x, r.bottom(), r.w);
    }

    draw_scrollbar(dc, brush, RectF::new(SETTINGS_WIN_W - 14.0, 106.0, 4.0, 308.0), scroll, INTEGRATIONS_VISIBLE_ROWS, INTEGRATIONS_TOTAL_ROWS);

    let info = format!(
        "Mostrando {}-{} de {} (rueda para desplazar · Enter guarda texto)",
        scroll + 1,
        (scroll + INTEGRATIONS_VISIBLE_ROWS).min(INTEGRATIONS_TOTAL_ROWS),
        INTEGRATIONS_TOTAL_ROWS
    );
    text(dc, scratch, brush, muted, &info, &f.tiny, RectF::new(24.0, ailand_core::SETTINGS_WIN_H - 70.0, SETTINGS_WIN_W - 48.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
}
