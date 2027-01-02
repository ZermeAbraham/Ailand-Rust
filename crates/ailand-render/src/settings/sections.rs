//! Section painters for the 7-section native Settings window (zero overlap, hover feedback,
//! scrollbars, and single-source rects from `layout.rs`).

use ailand_core::{
    theme_spec, ColorRgba, HotkeyAction, RectF, SettingsSection, ThemeId, SETTINGS_WIN_W,
};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;

use super::{
    appearance_theme_rect, col, display_profile_rects, displays_header_rects, draw_btn_bg,
    draw_scrollbar, draw_sep, draw_toggle, general_row_rect, general_toggle_rect,
    hotkey_reset_rect, hotkey_row_rects, row_pill_rect, row_rect, row_toggle_rect, rr,
    system_info_row_rect, system_install_update_btn_rect, system_row_rect, system_toggle_rect,
    system_update_btn_rect, text, SettingsAction, SettingsViewState, DISPLAYS_VISIBLE_PROFILES,
    HOTKEY_VISIBLE_ROWS,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_active_section(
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
    let hov = |act: SettingsAction| st.hover_id == Some(act);
    match st.section {
        SettingsSection::General => {
            let rows = [
                ("Abrir al pasar el cursor", "Expande la píldora tras una breve pausa", st.settings.hover_to_open, SettingsAction::ToggleHoverOpen),
                ("Cerrar al salir el cursor", "Contrae automáticamente el Hub", st.settings.auto_close_on_leave, SettingsAction::ToggleAutoClose),
                ("Repliegue inteligente en navegadores", "Pasa a barra 96×7 px sobre pestañas o fullscreen no-juego", st.settings.smart_browser_peek, SettingsAction::ToggleSmartBrowserPeek),
                ("Cuidado OLED (pixel-shift)", "Micro-desplazamiento cada 3 min en tema OLED", st.settings.oled_care, SettingsAction::ToggleOledCare),
                ("Ocultar isla durante juegos", "0% CPU solo en juegos reales y emuladores", st.settings.game_mode_hide_island, SettingsAction::ToggleGameHide),
                ("Animación al abrir apps", "Giro de ícono nativo en la isla al lanzar ventanas nuevas", st.settings.app_launch_animations, SettingsAction::ToggleAppLaunchAnimations),
                ("Háptica en mando", "Pulsos calibrados XInput + Sony DualSense/DS4", st.settings.gamepad_haptics, SettingsAction::ToggleHaptics),
            ];
            for (i, (title, sub, val, act)) in rows.iter().enumerate() {
                let r = general_row_rect(i);
                let is_hov = hov(*act);
                if is_hov {
                    unsafe { dc.FillRoundedRectangle(&rr(r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.04))); }
                }
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 3.0, r.w - 60.0, 19.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 21.0, r.w - 60.0, 17.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, general_toggle_rect(i), *val, accent, is_hov);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
        }
        SettingsSection::Appearance => {
            text(dc, scratch, brush, muted, "TEMA VISUAL", &f.tiny, RectF::new(24.0, 97.0, 160.0, 14.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                let r = appearance_theme_rect(i);
                let active = st.settings.theme == id;
                let is_hov = hov(SettingsAction::SetTheme(id));
                let preview_bg = match id {
                    ThemeId::LiquidGlass => ColorRgba::from_hex(0x1E222E, if is_hov { 0.96 } else { 0.90 }),
                    ThemeId::AlbumAura => ColorRgba::from_hex(0x3B1838, if is_hov { 0.98 } else { 0.92 }),
                    ThemeId::OledPure => ColorRgba::from_hex(0x000000, 0.98),
                };
                unsafe {
                    dc.FillRoundedRectangle(&rr(r, 12.0), col(brush, preview_bg));
                    dc.DrawRoundedRectangle(
                        &rr(r, 12.0),
                        col(brush, if active { prim } else if is_hov { ColorRgba::new(1.0, 1.0, 1.0, 0.42) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.12) }),
                        if active { 1.6 } else if is_hov { 1.2 } else { 0.8 },
                        None,
                    );
                    dc.FillRoundedRectangle(&rr(RectF::new(r.x + 24.0, r.y + 22.0, r.w - 48.0, 16.0), 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.14)));
                    dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.x + 34.0, Y: r.y + 30.0 }, radiusX: 3.5, radiusY: 3.5 }, col(brush, theme_spec(id).accent));
                }
                text(dc, scratch, brush, prim, id.label(), &f.chip, RectF::new(r.x, r.bottom() - 28.0, r.w, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            for (idx, title, sub, val, act) in [
                (2, "Letras sincronizadas en la píldora", "Muestra solo el verso activo estilo Nusa", st.settings.show_lyrics, SettingsAction::ToggleShowLyrics),
                (3, "Ondas reactivas al audio", "Respira suavemente con la música", st.settings.audio_reactive_waves, SettingsAction::ToggleAudioWaves),
            ] {
                let r = row_rect(idx);
                let is_hov = hov(act);
                if is_hov {
                    unsafe { dc.FillRoundedRectangle(&rr(r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.04))); }
                }
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(idx), val, accent, is_hov);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            for (idx, title, sub, val, act) in [
                (4, "Intensidad del aura musical", "Pulsa para alternar (0% / 25% / 50% / 75% / 100%)", format!("{}%", st.settings.aura_intensity), SettingsAction::CycleAuraIntensity),
                (5, "Límite imágenes en portapapeles", "Pulsa para alternar (5 / 10 / 20 / 40)", st.settings.clipboard_max_images.to_string(), SettingsAction::CycleClipImages),
            ] {
                let r = row_rect(idx);
                text(dc, scratch, brush, prim, title, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 90.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, sub, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 90.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                let p = row_pill_rect(idx, 62.0);
                draw_btn_bg(dc, brush, p, 10.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(act));
                text(dc, scratch, brush, prim, &val, &f.chip, p, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
        }
        SettingsSection::Displays => {
            let (btn_hdr, btn_cap, btn_mon, btn_rec) = displays_header_rects();
            draw_btn_bg(dc, brush, btn_hdr, 10.0, accent.with_alpha(0.28), hov(SettingsAction::ToggleHdrAll));
            draw_btn_bg(dc, brush, btn_cap, 10.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::CaptureProfile));
            draw_btn_bg(dc, brush, btn_mon, 9.0, ColorRgba::new(1.0, 1.0, 1.0, 0.09), hov(SettingsAction::CycleIslandMonitor));
            draw_btn_bg(dc, brush, btn_rec, 9.0, ColorRgba::new(1.0, 1.0, 1.0, 0.09), hov(SettingsAction::RecenterIsland));
            text(dc, scratch, brush, prim, "Alternar HDR", &f.chip, btn_hdr, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(dc, scratch, brush, prim, "Capturar perfil actual", &f.chip, btn_cap, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(dc, scratch, brush, prim, st.island_monitor_label, &f.tiny, btn_mon, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(dc, scratch, brush, prim, "Centrar isla", &f.tiny, btn_rec, DWRITE_TEXT_ALIGNMENT_CENTER);
            if st.profiles.is_empty() {
                text(dc, scratch, brush, muted, "Sin perfiles guardados. Captura tu configuración actual de pantallas y audio.", &f.sub, RectF::new(24.0, 182.0, SETTINGS_WIN_W - 48.0, 30.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            } else {
                let sc = st.displays_scroll.min(st.profiles.len().saturating_sub(DISPLAYS_VISIBLE_PROFILES));
                for (vis, prof) in st.profiles.iter().skip(sc).take(DISPLAYS_VISIBLE_PROFILES).enumerate() {
                    let i = sc + vis;
                    let pr = display_profile_rects(vis);
                    let is_tv = st.settings.tv_profile_id == prof.id;
                    let is_desk = st.settings.desktop_profile_id == prof.id;
                    let sub = format!("{} monitor(es) · {}", prof.monitors.len(), if prof.audio_name.is_empty() { "Audio actual" } else { &prof.audio_name });
                    text(dc, scratch, brush, prim, &prof.name, &f.label, RectF::new(pr.row.x, pr.row.y + 3.0, 260.0, 19.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                    text(dc, scratch, brush, muted, &sub, &f.sub, RectF::new(pr.row.x, pr.row.y + 21.0, 260.0, 17.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                    draw_btn_bg(dc, brush, pr.apply, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.12), hov(SettingsAction::ApplyProfile(i)));
                    draw_btn_bg(dc, brush, pr.tv, 8.0, if is_tv { accent.with_alpha(0.45) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.08) }, hov(SettingsAction::SetTvProfile(i)));
                    draw_btn_bg(dc, brush, pr.desktop, 8.0, if is_desk { ColorRgba::from_hex(0x22C55E, 0.35) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.08) }, hov(SettingsAction::SetDesktopProfile(i)));
                    draw_btn_bg(dc, brush, pr.delete, 8.0, ColorRgba::from_hex(0xEF4444, 0.20), hov(SettingsAction::DeleteProfile(i)));
                    text(dc, scratch, brush, prim, "Aplicar", &f.tiny, pr.apply, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "TV", &f.tiny, pr.tv, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "Escritorio", &f.tiny, pr.desktop, DWRITE_TEXT_ALIGNMENT_CENTER);
                    text(dc, scratch, brush, prim, "×", &f.chip, pr.delete, DWRITE_TEXT_ALIGNMENT_CENTER);
                    draw_sep(dc, brush, pr.row.x, pr.row.bottom(), pr.row.w);
                }
                draw_scrollbar(dc, brush, RectF::new(SETTINGS_WIN_W - 14.0, 176.0, 4.0, 194.0), sc, DISPLAYS_VISIBLE_PROFILES, st.profiles.len());
            }
            let mon_summary = if st.displays.is_empty() {
                "Monitores activos: no detectados".to_string()
            } else {
                st.displays.iter().take(3).map(|m| {
                    format!("{} ({}×{}{})", m.name, m.width, m.height, if m.hdr_supported { if m.hdr_enabled { " · HDR ON" } else { " · HDR OFF" } } else { "" })
                }).collect::<Vec<_>>().join("  •  ")
            };
            text(dc, scratch, brush, sec, &mon_summary, &f.tiny, RectF::new(24.0, 388.0, SETTINGS_WIN_W - 48.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING);
        }
        SettingsSection::Modules => {
            for (i, (t, s, v, act)) in [
                ("Portapapeles", "Historial local con deduplicación SHA-256", st.settings.mod_clipboard, SettingsAction::ToggleModClipboard),
                ("Estante Drag & Drop", "Arrastra archivos, imágenes y notas", st.settings.mod_shelf, SettingsAction::ToggleModShelf),
                ("Clima Open-Meteo", "Lazy, cero tráfico hasta abrir la pestaña", st.settings.mod_weather, SettingsAction::ToggleModWeather),
                ("Game Bar & GameTracker", "Integrada en la isla + carrusel con mando", st.settings.mod_gaming, SettingsAction::ToggleModGaming),
            ].iter().enumerate() {
                let r = row_rect(i);
                let is_hov = hov(*act);
                if is_hov {
                    unsafe { dc.FillRoundedRectangle(&rr(r, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.04))); }
                }
                text(dc, scratch, brush, prim, t, &f.label, RectF::new(r.x, r.y + 4.0, r.w - 60.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, muted, s, &f.sub, RectF::new(r.x, r.y + 23.0, r.w - 60.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(dc, brush, row_toggle_rect(i), *v, accent, is_hov);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let r4 = row_rect(4);
            text(dc, scratch, brush, prim, "Límite textos en portapapeles", &f.label, RectF::new(r4.x, r4.y + 4.0, r4.w - 100.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Pulsa para cambiar (15 / 30 / 60 / 120)", &f.sub, RectF::new(r4.x, r4.y + 23.0, r4.w - 100.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let p4 = row_pill_rect(4, 62.0);
            draw_btn_bg(dc, brush, p4, 10.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::CycleClipTexts));
            text(dc, scratch, brush, prim, &st.settings.clipboard_max_texts.to_string(), &f.chip, p4, DWRITE_TEXT_ALIGNMENT_CENTER);
            draw_sep(dc, brush, r4.x, r4.bottom(), r4.w);
            text(dc, scratch, brush, muted, "Discord Local RPC, OTP y otras integraciones están en la pestaña Integraciones.", &f.tiny, RectF::new(24.0, row_rect(5).y + 10.0, SETTINGS_WIN_W - 48.0, 24.0), DWRITE_TEXT_ALIGNMENT_LEADING);
        }
        SettingsSection::Integrations => {
            super::integrations::paint_integrations_section(dc, dwrite, brush, scratch, f, st, accent, prim, sec, muted);
        }
        SettingsSection::Hotkeys => {
            let sc = st.hotkey_scroll.min(HotkeyAction::ALL.len().saturating_sub(HOTKEY_VISIBLE_ROWS));
            for i in 0..HOTKEY_VISIBLE_ROWS {
                let Some(&act) = HotkeyAction::ALL.get(sc + i) else { break; };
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

                let dot_col = if capturing { ColorRgba::from_hex(0xFBBF24, 1.0) } else if binding.is_empty() { muted } else if ok_flag { ColorRgba::from_hex(0x4ADE80, 1.0) } else { ColorRgba::from_hex(0xEF4444, 1.0) };
                unsafe { dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: pill.x - 10.0, Y: r.center_y() }, radiusX: 3.0, radiusY: 3.0 }, col(brush, dot_col)); }
                draw_btn_bg(dc, brush, pill, 8.0, if capturing { accent.with_alpha(0.35) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.09) }, hov(SettingsAction::StartCaptureHotkey(act)));
                draw_btn_bg(dc, brush, clr, 8.0, ColorRgba::new(1.0, 1.0, 1.0, 0.07), hov(SettingsAction::ClearHotkey(act)));
                let lbl = if capturing { "Pulsa teclas...".to_string() } else { binding.format_label() };
                text(dc, scratch, brush, prim, &lbl, &f.tiny, pill, DWRITE_TEXT_ALIGNMENT_CENTER);
                text(dc, scratch, brush, sec, "×", &f.chip, clr, DWRITE_TEXT_ALIGNMENT_CENTER);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            draw_scrollbar(dc, brush, RectF::new(SETTINGS_WIN_W - 14.0, 106.0, 4.0, 308.0), sc, HOTKEY_VISIBLE_ROWS, HotkeyAction::ALL.len());
            let scroll_info = format!("Mostrando {}-{} de {} (rueda para desplazar)", sc + 1, (sc + HOTKEY_VISIBLE_ROWS).min(HotkeyAction::ALL.len()), HotkeyAction::ALL.len());
            text(dc, scratch, brush, muted, &scroll_info, &f.tiny, RectF::new(24.0, hotkey_reset_rect().y, 340.0, 26.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            let rst = hotkey_reset_rect();
            draw_btn_bg(dc, brush, rst, 9.0, ColorRgba::new(1.0, 1.0, 1.0, 0.10), hov(SettingsAction::ResetHotkeys));
            text(dc, scratch, brush, prim, "Restaurar predeterminados", &f.tiny, rst, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        SettingsSection::System => {
            let r0 = system_row_rect(0);
            let is_hov = hov(SettingsAction::ToggleStartWithWindows);
            if is_hov {
                unsafe { dc.FillRoundedRectangle(&rr(r0, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.04))); }
            }
            text(dc, scratch, brush, prim, "Iniciar con Windows", &f.label, RectF::new(r0.x, r0.y + 3.0, r0.w - 60.0, 19.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, muted, "Arranca Ailand automáticamente al iniciar sesión en Windows", &f.sub, RectF::new(r0.x, r0.y + 21.0, r0.w - 60.0, 17.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            draw_toggle(dc, brush, system_toggle_rect(0), st.start_with_windows, accent, is_hov);
            draw_sep(dc, brush, r0.x, r0.bottom(), r0.w);

            let r1 = system_row_rect(1);
            let eco_hov = hov(SettingsAction::ToggleEcoMode);
            if eco_hov {
                unsafe { dc.FillRoundedRectangle(&rr(r1, 8.0), col(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.04))); }
            }
            let eco_sub = if st.system_battery_saver && !st.settings.eco_mode {
                "Activo automáticamente (Ahorro de batería Windows)"
            } else {
                "Fondo sólido ligero, muelles suaves y pausa ondas/animaciones"
            };
            text(dc, scratch, brush, prim, "Modo Ahorro / Eco", &f.label, RectF::new(r1.x, r1.y + 3.0, r1.w - 60.0, 19.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            text(dc, scratch, brush, if st.eco_mode_active { ColorRgba::from_hex(0x4ADE80, 0.92) } else { muted }, eco_sub, &f.sub, RectF::new(r1.x, r1.y + 21.0, r1.w - 60.0, 17.0), DWRITE_TEXT_ALIGNMENT_LEADING);
            draw_toggle(dc, brush, system_toggle_rect(1), st.settings.eco_mode || st.system_battery_saver, accent, eco_hov);
            draw_sep(dc, brush, r1.x, r1.bottom(), r1.w);

            let engine_label = if st.eco_mode_active {
                format!("D3D11 {} + Eco (Fondo sólido)", st.backend_name)
            } else {
                format!("D3D11 {} + {}", st.backend_name, if crate::is_windows_11_or_later() { "DWM HostBackdrop" } else { "Fallback Win10" })
            };
            let items = [
                ("Versión", format!("v{}", env!("CARGO_PKG_VERSION"))),
                ("Memoria (Privada / WS)", format!("{:.2} / {:.2} MB", st.private_mb, st.ws_mb)),
                ("Motor gráfico", engine_label),
                ("Mando detectado", st.gamepad_summary.to_string()),
                ("Modo ligero Smooth", if st.smooth_lite_active { "Activo (Clima/Portap. en pausa · Estante ON)".into() } else { "Inactivo (Modo completo)".into() }),
            ];
            for (idx, (k, v)) in items.iter().enumerate() {
                let r = system_info_row_rect(idx);
                text(dc, scratch, brush, prim, k, &f.label, RectF::new(r.x, r.y, 240.0, r.h), DWRITE_TEXT_ALIGNMENT_LEADING);
                text(dc, scratch, brush, sec, v, &f.chip, RectF::new(r.x + 240.0, r.y, r.w - 240.0, r.h), DWRITE_TEXT_ALIGNMENT_TRAILING);
                draw_sep(dc, brush, r.x, r.bottom(), r.w);
            }
            let upd_btn = system_update_btn_rect();
            draw_btn_bg(dc, brush, upd_btn, 9.0, accent.with_alpha(0.30), hov(SettingsAction::CheckUpdates));
            text(
                dc,
                scratch,
                brush,
                prim,
                if st.update.busy { "Comprobando…" } else { "Buscar actualizaciones" },
                &f.tiny,
                upd_btn,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );
            if let Some(ref ver) = st.update.available_version {
                let inst_btn = system_install_update_btn_rect();
                draw_btn_bg(dc, brush, inst_btn, 9.0, ColorRgba::from_hex(0x22C55E, 0.34), hov(SettingsAction::InstallUpdate));
                let lbl = if st.update.busy {
                    "Descargando…".to_string()
                } else {
                    format!("Descargar e instalar {ver}")
                };
                text(dc, scratch, brush, prim, &lbl, &f.tiny, inst_btn, DWRITE_TEXT_ALIGNMENT_CENTER);
            } else {
                let hint = if st.update.status_hint.is_empty() {
                    "ailand-guard se actualiza por separado (ZermeAbraham/ailand-guard)"
                } else {
                    st.update.status_hint.as_str()
                };
                text(
                    dc,
                    scratch,
                    brush,
                    muted,
                    hint,
                    &f.tiny,
                    RectF::new(208.0, upd_btn.y, SETTINGS_WIN_W - 232.0, upd_btn.h),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
            }
        }
    }
}
