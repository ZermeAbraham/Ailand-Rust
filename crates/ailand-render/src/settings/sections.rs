//! Section painters for the 7-section native Settings window (zero overlap!).

use ailand_core::{
    theme_spec, ColorRgba, HotkeyAction, RectF, SettingsSection, ThemeId, SETTINGS_WIN_W,
};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;

use super::{
    col, draw_sep, draw_toggle, hotkey_reset_rect, hotkey_row_rects, row_pill_rect, row_rect,
    row_toggle_rect, rr, text, SettingsViewState, HOTKEY_VISIBLE_ROWS,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_active_section(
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
    match st.section {
        SettingsSection::General => {
            let rows = [
                ("Abrir al pasar el cursor", "Expande la píldora tras una breve pausa", st.settings.hover_to_open),
                ("Cerrar al salir el cursor", "Contrae automáticamente el Hub", st.settings.auto_close_on_leave),
                ("Repliegue inteligente en navegadores", "Pasa a barra 76×5 px sobre pestañas o fullscreen no-juego", st.settings.smart_browser_peek),
                ("Cuidado OLED (pixel-shift)", "Micro-desplazamiento cada 3 min en tema OLED", st.settings.oled_care),
                ("Ocultar isla durante juegos", "0% CPU solo en juegos reales y emuladores", st.settings.game_mode_hide_island),
                ("Háptica en mando", "Pulsos calibrados XInput + Sony DualSense/DS4", st.settings.gamepad_haptics),
            ];
            for (i, (title, sub, val)) in rows.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(i), *val, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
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
                    dc.DrawRoundedRectangle(&rr(r, 12.0), col(brush, if active { prim } else { ColorRgba::new(1.0, 1.0, 1.0, 0.12) }), if active { 1.6 } else { 0.8 }, None);
                    dc.FillRoundedRectangle(&rr(RectF::new(r.x + 24.0, r.y + 22.0, r.w - 48.0, 16.0), 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14)));
                    dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.x + 34.0, Y: r.y + 30.0 }, radiusX: 3.5, radiusY: 3.5 }, col(brush, theme_spec(id).accent));
                }
                text(dc, scratch, brush, prim, id.label(), &f.chip, RectF::new(r.x, r.bottom() - 28.0, r.w, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            for (idx, title, sub, val) in [
                (2, "Letras sincronizadas en la píldora", "Muestra solo el verso activo estilo Nusa", st.settings.show_lyrics),
                (3, "Ondas reactivas al audio", "Respira suavemente con la música", st.settings.audio_reactive_waves),
            ] {
                let r = row_rect(idx);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(idx), val, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            for (idx, title, sub, val) in [
                (4, "Intensidad del aura musical", "Pulsa para alternar (20% / 40% / 70% / 100%)", format!("{}%", st.settings.aura_intensity)),
                (5, "Límite imágenes en portapapeles", "Pulsa para alternar (5 / 10 / 20 / 40)", st.settings.clipboard_max_images.to_string()),
            ] {
                let r = row_rect(idx);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 90.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 90.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let p = row_pill_rect(idx, 62.0);
                unsafe { dc.FillRoundedRectangle(&rr(p, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
                text(dc, scratch, brush, prim, &val, &f.chip, p, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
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
                text(dc, scratch, brush, muted, "Sin perfiles guardados. Captura tu configuración actual de pantallas y audio.", &f.sub, RectF::new(24.0, 166.0, SETTINGS_WIN_W - 48.0, 30.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            } else {
                for (i, prof) in st.profiles.iter().take(4).enumerate() {
                    let pr = RectF::new(24.0, 158.0 + i as f32 * 56.0, SETTINGS_WIN_W - 48.0, 48.0);
                    let is_tv = st.settings.tv_profile_id == prof.id;
                    let is_desk = st.settings.desktop_profile_id == prof.id;
                    let sub = format!("{} monitor(es) · {}", prof.monitors.len(), if prof.audio_name.is_empty() { "Audio actual" } else { &prof.audio_name });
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
            let mon_summary = if st.displays.is_empty() {
                "Monitores activos: no detectados".to_string()
            } else {
                st.displays.iter().take(3).map(|m| {
                    format!("{} ({}×{}{})", m.name, m.width, m.height, if m.hdr_supported { if m.hdr_enabled { " · HDR ON" } else { " · HDR OFF" } } else { "" })
                }).collect::<Vec<_>>().join("  •  ")
            };
            text(dc, scratch, brush, sec, &mon_summary, &f.tiny, RectF::new(24.0, 392.0, SETTINGS_WIN_W - 48.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING);
        }
        SettingsSection::Modules => {
            for (i, (t, s, v)) in [
                ("Portapapeles", "Historial local con deduplicación SHA-256", st.settings.mod_clipboard),
                ("Estante Drag & Drop", "Arrastra archivos, imágenes y notas", st.settings.mod_shelf),
                ("Clima Open-Meteo", "Lazy, cero tráfico hasta abrir la pestaña", st.settings.mod_weather),
                ("Game Bar & GameTracker", "Integrada en la isla + carrusel con mando", st.settings.mod_gaming),
            ].iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, t, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, s, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(i), *v, accent);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let r4 = row_rect(4);
            text(dc, scratch, brush, prim, "Límite textos en portapapeles", &f.label, RectF::new(r4.x, r4.y + 4.0, r4.w - 100.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Pulsa para cambiar (15 / 30 / 60 / 120)", &f.sub, RectF::new(r4.x, r4.y + 23.0, r4.w - 100.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let p4 = row_pill_rect(4, 62.0);
            unsafe { dc.FillRoundedRectangle(&rr(p4, 10.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, &st.settings.clipboard_max_texts.to_string(), &f.chip, p4, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_sep(dc, brush, r4.x, r4.bottom(), r4.w);

            let r5 = row_rect(5);
            text(dc, scratch, brush, prim, "Discord Local RPC", &f.label, RectF::new(r5.x, r5.y + 4.0, r5.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Detección Named Pipe bajo demanda", &f.sub, RectF::new(r5.x, r5.y + 23.0, r5.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            draw_toggle(dc, brush, row_toggle_rect(5), st.settings.mod_discord, accent);
            draw_sep(dc, brush, r5.x, r5.bottom(), r5.w);
        }
        SettingsSection::Integrations => {
            // Row 0: Discord Local RPC
            let r0 = row_rect(0);
            text(dc, scratch, brush, prim, "Discord Local RPC", &f.label, RectF::new(r0.x, r0.y + 4.0, r0.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, sec, if st.discord_ipc_online { "Cliente detectado (Named Pipe activo)" } else { "Discord cerrado o no detectado" }, &f.sub, RectF::new(r0.x, r0.y + 23.0, r0.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            draw_toggle(dc, brush, row_toggle_rect(0), st.settings.mod_discord, accent);
            draw_sep(dc, brush, r0.x, r0.bottom(), r0.w);

            // Row 1: Playnite
            let r1 = row_rect(1);
            text(dc, scratch, brush, prim, "Playnite", &f.label, RectF::new(r1.x, r1.y + 4.0, r1.w - 110.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, sec, if st.playnite_found { "Ejecutable encontrado en el sistema" } else { "No detectado en %LOCALAPPDATA%\\Playnite" }, &f.sub, RectF::new(r1.x, r1.y + 23.0, r1.w - 110.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let p1 = row_pill_rect(1, 92.0);
            unsafe { dc.FillRoundedRectangle(&rr(p1, 10.0), col(brush, accent.with_alpha(0.28))); }
            text(dc, scratch, brush, prim, if st.playnite_found { "Abrir" } else { "Detectar" }, &f.tiny, p1, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_sep(dc, brush, r1.x, r1.bottom(), r1.w);

            // Row 2: WinRT Notifications (opt-in)
            let r2 = row_rect(2);
            text(dc, scratch, brush, prim, "Notificaciones WinRT (opt-in)", &f.label, RectF::new(r2.x, r2.y + 4.0, r2.w - 64.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Escucha en tiempo real (Fase C · 0 polling en reposo)", &f.sub, RectF::new(r2.x, r2.y + 23.0, r2.w - 64.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            draw_toggle(dc, brush, row_toggle_rect(2), st.settings.mod_notifications, accent);
            draw_sep(dc, brush, r2.x, r2.bottom(), r2.w);

            // Row 3: Lector OTP (Win+V exclusion + Test button)
            let r3 = row_rect(3);
            text(dc, scratch, brush, prim, "Lector OTP (exclusión Win+V)", &f.label, RectF::new(r3.x, r3.y + 4.0, r3.w - 160.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Evita nube e historial al copiar códigos 2FA", &f.sub, RectF::new(r3.x, r3.y + 23.0, r3.w - 160.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let test_otp = RectF::new(row_toggle_rect(3).x - 94.0, r3.center_y() - 12.0, 84.0, 24.0);
            unsafe { dc.FillRoundedRectangle(&rr(test_otp, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, "Probar OTP", &f.tiny, test_otp, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_toggle(dc, brush, row_toggle_rect(3), st.settings.mod_otp, accent);
            draw_sep(dc, brush, r3.x, r3.bottom(), r3.w);

            // Row 4: Gemini API Key (Windows DPAPI)
            let r4 = row_rect(4);
            text(dc, scratch, brush, prim, "Gemini API Key (DPAPI)", &f.label, RectF::new(r4.x, r4.y + 4.0, r4.w - 160.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, if st.gemini_key_configured { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, if st.gemini_key_configured { "Clave guardada y cifrada con Windows DPAPI" } else { "Sin configurar — copia tu clave y pulsa Pegar" }, &f.sub, RectF::new(r4.x, r4.y + 23.0, r4.w - 160.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let clr_r = RectF::new(r4.right() - 62.0, r4.center_y() - 12.0, 60.0, 24.0);
            let paste_r = RectF::new(clr_r.x - 72.0, r4.center_y() - 12.0, 64.0, 24.0);
            unsafe {
                dc.FillRoundedRectangle(&rr(paste_r, 8.0), col(brush, accent.with_alpha(0.28)));
                dc.FillRoundedRectangle(&rr(clr_r, 8.0), col(brush, ColorRgba::from_hex(0xEF4444, if st.gemini_key_configured { 0.28 } else { 0.12 })));
            }
            text(dc, scratch, brush, prim, "Pegar", &f.tiny, paste_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(dc, scratch, brush, prim, "Borrar", &f.tiny, clr_r, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_sep(dc, brush, r4.x, r4.bottom(), r4.w);
        }
        SettingsSection::Hotkeys => {
            for i in 0..HOTKEY_VISIBLE_ROWS {
                let Some(&act) = HotkeyAction::ALL.get(st.hotkey_scroll + i) else { break; };
                let (r, pill, clr) = hotkey_row_rects(i);
                let capturing = st.capturing_hotkey == Some(act);
                let binding = st.settings.hotkeys.get(act);
                let status = st.hotkey_statuses.iter().find(|(a, _, _)| *a == act);
                let ok_flag = status.map(|(_, ok, _)| *ok).unwrap_or(true);
                let sub_txt = if capturing {
                    "Pulsa la combinación (Esc cancela, Supr borra)"
                } else if let Some((_, false, msg)) = status {
                    msg.as_str()
                } else {
                    "Protegido contra atajos reservados de Windows"
                };
                text(dc, scratch, brush, prim, act.label(), &f.label, RectF::new(r.x, r.y + 4.0, pill.x - r.x - 16.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, if !ok_flag && !capturing { ColorRgba::from_hex(0xF87171, 0.95) } else { muted }, sub_txt, &f.tiny, RectF::new(r.x, r.y + 24.0, pill.x - r.x - 16.0, 16.0), DWRITE_TEXT_ALIGNMENT_LEADING);

                // Status dot
                let dot_col = if capturing { ColorRgba::from_hex(0xFBBF24, 1.0) } else if binding.is_empty() { muted } else if ok_flag { ColorRgba::from_hex(0x4ADE80, 1.0) } else { ColorRgba::from_hex(0xEF4444, 1.0) };
                unsafe {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: pill.x - 10.0, Y: r.center_y() }, radiusX: 3.0, radiusY: 3.0 }, col(brush, dot_col));
                    dc.FillRoundedRectangle(&rr(pill, 8.0), col(brush, if capturing { accent.with_alpha(0.35) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.09) }));
                    dc.FillRoundedRectangle(&rr(clr, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.07)));
                }
                let lbl = if capturing { "Pulsa teclas...".to_string() } else { binding.format_label() };
                text(dc, scratch, brush, prim, &lbl, &f.tiny, pill, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, sec, "×", &f.chip, clr, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let scroll_info = format!("Mostrando {}-{} de {} (rueda para desplazar)", st.hotkey_scroll + 1, (st.hotkey_scroll + HOTKEY_VISIBLE_ROWS).min(HotkeyAction::ALL.len()), HotkeyAction::ALL.len());
            text(dc, scratch, brush, muted, &scroll_info, &f.tiny, RectF::new(24.0, hotkey_reset_rect().y, 340.0, 26.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let rst = hotkey_reset_rect();
            unsafe { dc.FillRoundedRectangle(&rr(rst, 9.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10))); }
            text(dc, scratch, brush, prim, "Restaurar predeterminados", &f.tiny, rst, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        SettingsSection::System => {
            let items = [
                ("Versión", format!("v{}", env!("CARGO_PKG_VERSION"))),
                ("RAM Privada actual", format!("{:.2} MB", st.private_mb)),
                ("Working Set", format!("{:.2} MB", st.ws_mb)),
                ("Motor gráfico", String::from("D3D11 WARP + DWM HostBackdrop")),
                ("Mando detectado", st.gamepad_summary.to_string()),
                ("Atajo Quick Ask / Captura", format!(
                    "{}  ·  {}",
                    st.settings.hotkeys.get(HotkeyAction::QuickAsk).format_label(),
                    st.settings.hotkeys.get(HotkeyAction::Screenshot).format_label(),
                )),
            ];
            for (i, (k, v)) in items.iter().enumerate() {
                let r = row_rect(i);
                text(dc, scratch, brush, prim, k, &f.label, RectF::new(r.x, r.y, 240.0, r.h), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, v, &f.chip, RectF::new(r.x + 240.0, r.y, r.w - 240.0, r.h), DWRITE_TEXT_ALIGNMENT_TRAILING);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let upd_btn = RectF::new(24.0, ailand_core::SETTINGS_WIN_H - 78.0, 174.0, 26.0);
            unsafe { dc.FillRoundedRectangle(&rr(upd_btn, 9.0), col(brush, accent.with_alpha(0.30))); }
            text(dc, scratch, brush, prim, "Buscar actualizaciones", &f.tiny, upd_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
    }
}
