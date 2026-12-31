//! Boxless lazy painter for `HubTab::Vault` (Setup / Locked / Unlocked / Edit).
//! Coherent with Liquid Glass / Album Aura / OLED Pure. ZERO `dc.PushLayer` calls anywhere.

use std::fmt::Write;

use ailand_core::{
    ColorRgba, ExpandedAction, IslandModel, RectF, VaultLayout, VaultUiScreen,
    VAULT_VISIBLE_ROWS,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::TextFormats;
use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
fn draw_input(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    rect: RectF,
    label: &str,
    placeholder: bool,
    focused: bool,
    accent: ColorRgba,
    prim: ColorRgba,
    sec: ColorRgba,
    alpha: f32,
) -> Result<()> {
    let bg = if focused {
        accent.with_alpha(0.18 * alpha)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.075 * alpha)
    };
    let border = if focused {
        accent.with_alpha(0.85 * alpha)
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, 0.12 * alpha)
    };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(rect, 7.0), set_color(brush, bg));
        dc.DrawRoundedRectangle(&rounded_rect(rect, 7.0), set_color(brush, border), if focused { 1.1 } else { 0.8 }, None);
    }
    draw_text(
        dc,
        scratch,
        brush,
        if placeholder && !focused { sec } else { prim },
        false,
        label,
        &formats.tiny,
        RectF::new(rect.x + 8.0, rect.y, (rect.w - 16.0).max(8.0), rect.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_chip_btn(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    rect: RectF,
    label: &str,
    fill: ColorRgba,
    fg: ColorRgba,
    radius: f32,
) -> Result<()> {
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(rect, radius), set_color(brush, fill));
    }
    draw_text(dc, scratch, brush, fg, false, label, &formats.tiny, rect, DWRITE_TEXT_ALIGNMENT_CENTER)
}

fn masked_dots(len: usize, focused: bool) -> String {
    let dots = "•".repeat(len.min(36));
    if focused {
        format!("{dots}▏")
    } else {
        dots
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_vault_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let Some(vm) = model.vault.as_deref() else {
        return draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            "Bóveda en reposo (0 MB)",
            &formats.label,
            RectF::new(pill.x + 18.0, pill.y + 82.0, pill.w - 36.0, 60.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
    };

    let layout = VaultLayout::for_pill(pill);
    let hov = |a: ExpandedAction| model.hovered_action == Some(a);

    match vm.screen {
        VaultUiScreen::Setup => {
            let srv_foc = vm.active_field == Some(0);
            let mail_foc = vm.active_field == Some(1);
            let pw_foc = vm.active_field == Some(2);
            let tf_foc = vm.active_field == Some(3);

            let srv_txt = if vm.server_input.is_empty() && !srv_foc {
                "https://vault.bitwarden.com".to_string()
            } else if srv_foc {
                format!("{}▏", vm.server_input)
            } else {
                vm.server_input.clone()
            };
            let mail_txt = if vm.email_input.is_empty() && !mail_foc {
                "Correo Bitwarden / Vaultwarden".to_string()
            } else if mail_foc {
                format!("{}▏", vm.email_input)
            } else {
                vm.email_input.clone()
            };
            let pw_txt = if vm.master_pass_len == 0 && !pw_foc {
                "Contraseña maestra".to_string()
            } else {
                masked_dots(vm.master_pass_len, pw_foc)
            };
            let tf_txt = if vm.two_factor_input.is_empty() && !tf_foc {
                if vm.two_factor_needed { "Código 2FA/Email" } else { "2FA (opc.)" }.to_string()
            } else if tf_foc {
                format!("{}▏", vm.two_factor_input)
            } else {
                vm.two_factor_input.clone()
            };

            draw_input(dc, brush, scratch, formats, layout.setup_server, &srv_txt, vm.server_input.is_empty(), srv_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.setup_email, &mail_txt, vm.email_input.is_empty(), mail_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.setup_password, &pw_txt, vm.master_pass_len == 0, pw_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.setup_2fa, &tf_txt, vm.two_factor_input.is_empty(), tf_foc, accent_col, prim_col, sec_col, alpha)?;

            let submit_bg = accent_col.with_alpha(if hov(ExpandedAction::VaultSubmit) { 0.48 } else { 0.34 } * alpha);
            draw_chip_btn(dc, brush, scratch, formats, layout.setup_submit, if vm.busy { "Conectando…" } else { "Conectar" }, submit_bg, prim_col, 10.0)?;

            let foot_msg = if !vm.error_text.is_empty() {
                vm.error_text.as_str()
            } else if !vm.status_hint.is_empty() {
                vm.status_hint.as_str()
            } else {
                "Tab cambia campo · Enter conecta · Sin clave en disco"
            };
            let foot_col = if !vm.error_text.is_empty() {
                ColorRgba::from_hex(0xF87171, 0.95 * alpha)
            } else {
                sec_col
            };
            draw_text(
                dc, scratch, brush, foot_col, translucent, foot_msg, &formats.tiny,
                RectF::new(pill.x + 18.0, pill.y + 124.0, layout.setup_submit.x - 10.0 - (pill.x + 18.0), 22.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc, scratch, brush, sec_col.with_alpha(0.65 * alpha), translucent,
                "Solo HTTPS + WinHTTP + Argon2id/PBKDF2 local en RAM", &formats.tiny,
                RectF::new(pill.x + 18.0, pill.y + 158.0, pill.w - 36.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
        VaultUiScreen::Locked => {
            let ctx_badge = if vm.context_label.is_empty() {
                vm.email_input.as_str()
            } else {
                text_buf.clear();
                let _ = write!(text_buf, "{} · {}", vm.email_input, vm.context_label);
                text_buf.as_str()
            };
            draw_text(
                dc, scratch, brush, prim_col, translucent, ctx_badge, &formats.sub,
                RectF::new(pill.x + 18.0, pill.y + 48.0, pill.w - 36.0, 22.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;

            let can_hello = vm.hello_available && vm.hello_enrolled;
            let hello_bg = if can_hello {
                accent_col.with_alpha(if hov(ExpandedAction::VaultHelloUnlock) { 0.45 } else { 0.30 } * alpha)
            } else {
                ColorRgba::new(1.0, 1.0, 1.0, 0.05 * alpha)
            };
            let hello_lbl = if can_hello {
                "Windows Hello (TPM)"
            } else if vm.hello_available {
                "Desbloquea con clave para activar Hello TPM"
            } else {
                "Windows Hello TPM no disponible"
            };
            draw_chip_btn(dc, brush, scratch, formats, layout.locked_hello_btn, hello_lbl, hello_bg, if can_hello { prim_col } else { sec_col }, 10.0)?;
            draw_chip_btn(
                dc, brush, scratch, formats, layout.locked_signout_btn, "Salir",
                ColorRgba::from_hex(0xEF4444, if hov(ExpandedAction::VaultSignOut) { 0.36 } else { 0.18 } * alpha),
                prim_col, 10.0,
            )?;

            let pw_foc = vm.active_field == Some(2);
            let pw_txt = if vm.master_pass_len == 0 && !pw_foc {
                "Contraseña maestra…".to_string()
            } else {
                masked_dots(vm.master_pass_len, pw_foc)
            };
            draw_input(dc, brush, scratch, formats, layout.locked_password, &pw_txt, vm.master_pass_len == 0, pw_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_chip_btn(
                dc, brush, scratch, formats, layout.locked_unlock_btn,
                if vm.busy { "Abriendo…" } else { "Desbloquear" },
                ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultSubmit) { 0.22 } else { 0.12 } * alpha),
                prim_col, 10.0,
            )?;

            let foot_msg = if !vm.error_text.is_empty() {
                vm.error_text.as_str()
            } else if !vm.status_hint.is_empty() {
                vm.status_hint.as_str()
            } else {
                "Bloqueado · 0 secretos descifrados en RAM"
            };
            let foot_col = if !vm.error_text.is_empty() {
                ColorRgba::from_hex(0xF87171, 0.95 * alpha)
            } else {
                sec_col
            };
            draw_text(
                dc, scratch, brush, foot_col, translucent, foot_msg, &formats.tiny,
                RectF::new(pill.x + 18.0, pill.y + 154.0, pill.w - 36.0, 22.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
        VaultUiScreen::Unlocked => {
            // Top contextual bar + actions
            let ctx_text = if !vm.context_label.is_empty() {
                text_buf.clear();
                if vm.context_exact_count > 0 {
                    let _ = write!(text_buf, "● {} ({})", vm.context_label, vm.context_exact_count);
                } else {
                    let _ = write!(text_buf, "{}", vm.context_label);
                }
                text_buf.as_str()
            } else {
                "Sin contexto activo"
            };
            draw_text(
                dc, scratch, brush,
                if vm.context_exact_count > 0 { accent_col.with_alpha(alpha) } else { sec_col },
                translucent, ctx_text, &formats.tiny, layout.context_pill, DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;

            let sbg = if vm.search_active {
                accent_col.with_alpha(0.28 * alpha)
            } else {
                ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultToggleSearch) { 0.14 } else { 0.065 } * alpha)
            };
            let slbl = if !vm.search_query.is_empty() {
                format!("⌕ {}", vm.search_query)
            } else if vm.search_active {
                "Escribe…".into()
            } else {
                "⌕ Buscar".into()
            };
            draw_chip_btn(dc, brush, scratch, formats, layout.search_btn, &slbl, sbg, if vm.search_active || !vm.search_query.is_empty() { prim_col } else { sec_col }, 9.0)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.new_btn, "+", ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultNewItem) { 0.18 } else { 0.08 } * alpha), prim_col, 8.0)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.sync_btn, "↻", ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultSync) { 0.18 } else { 0.08 } * alpha), prim_col, 8.0)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.lock_btn, "🔒", ColorRgba::from_hex(0xF59E0B, if hov(ExpandedAction::VaultLock) { 0.34 } else { 0.16 } * alpha), prim_col, 8.0)?;

            let visible = vm.visible_count();
            if visible == 0 {
                let empty_msg = if !vm.status_hint.is_empty() {
                    vm.status_hint.as_str()
                } else if !vm.search_query.is_empty() {
                    "Sin resultados para esa búsqueda"
                } else {
                    "Bóveda vacía · Pulsa [+] o [↻] para sincronizar"
                };
                return draw_text(
                    dc, scratch, brush, sec_col, translucent, empty_msg, &formats.label,
                    RectF::new(pill.x + 18.0, pill.y + 82.0, pill.w - 36.0, 90.0),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                );
            }

            for i in 0..visible.min(VAULT_VISIBLE_ROWS) {
                let row = &vm.rows[vm.scroll + i];
                let rr = layout.rows[i];
                let row_hov = matches!(
                    model.hovered_action,
                    Some(
                        ExpandedAction::VaultCopyUser(idx)
                            | ExpandedAction::VaultCopyPass(idx)
                            | ExpandedAction::VaultCopyTotp(idx)
                            | ExpandedAction::VaultAutoType(idx)
                            | ExpandedAction::VaultEditItem(idx)
                    ) if idx == i
                );
                if row_hov {
                    unsafe {
                        dc.FillRoundedRectangle(
                            &rounded_rect(rr.row_rect, 8.0),
                            set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06 * alpha)),
                        );
                    }
                }
                if i > 0 {
                    unsafe {
                        dc.FillRectangle(
                            &to_d2d_rect(RectF::new(rr.row_rect.x + 4.0, rr.row_rect.y - 2.0, rr.row_rect.w - 8.0, 1.0)),
                            set_color(brush, hairline),
                        );
                    }
                }

                // Exact-match indicator dot
                let dot_c = if row.is_exact_match {
                    accent_col.with_alpha(alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.22 * alpha)
                };
                unsafe {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: rr.row_rect.x + 10.0, Y: rr.row_rect.center_y() },
                            radiusX: 3.2,
                            radiusY: 3.2,
                        },
                        set_color(brush, dot_c),
                    );
                }

                let tx = rr.row_rect.x + 20.0;
                let tw = (rr.user_btn.x - 6.0 - tx).max(40.0);
                draw_text(
                    dc, scratch, brush, prim_col, translucent, &row.name, &formats.chip,
                    RectF::new(tx, rr.row_rect.y + 2.0, tw, 16.0), DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let sub_txt = if !row.username.is_empty() {
                    row.username.as_str()
                } else {
                    row.domain_badge.as_str()
                };
                draw_text(
                    dc, scratch, brush, sec_col, translucent, sub_txt, &formats.tiny,
                    RectF::new(tx, rr.row_rect.y + 17.0, tw, 14.0), DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;

                draw_chip_btn(
                    dc, brush, scratch, formats, rr.user_btn, "Usr",
                    ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultCopyUser(i)) { 0.20 } else { 0.075 } * alpha),
                    prim_col, 6.0,
                )?;
                if row.has_password {
                    draw_chip_btn(
                        dc, brush, scratch, formats, rr.pass_btn, "Pwd",
                        accent_col.with_alpha(if hov(ExpandedAction::VaultCopyPass(i)) { 0.42 } else { 0.22 } * alpha),
                        prim_col, 6.0,
                    )?;
                }
                if row.has_totp {
                    text_buf.clear();
                    let _ = write!(text_buf, "2FA {}s", row.totp_remaining_secs);
                    draw_chip_btn(
                        dc, brush, scratch, formats, rr.totp_btn, text_buf.as_str(),
                        ColorRgba::from_hex(0x22C55E, if hov(ExpandedAction::VaultCopyTotp(i)) { 0.40 } else { 0.20 } * alpha),
                        prim_col, 6.0,
                    )?;
                }
                draw_chip_btn(
                    dc, brush, scratch, formats, rr.auto_btn, "Auto",
                    ColorRgba::from_hex(0x38BDF8, if hov(ExpandedAction::VaultAutoType(i)) { 0.38 } else { 0.18 } * alpha),
                    prim_col, 6.0,
                )?;
                draw_chip_btn(
                    dc, brush, scratch, formats, rr.edit_btn, "✎",
                    ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultEditItem(i)) { 0.20 } else { 0.07 } * alpha),
                    sec_col, 6.0,
                )?;
            }

            let total = vm.rows.len();
            if total > VAULT_VISIBLE_ROWS {
                let top = layout.rows[0].row_rect.y;
                let bot = layout.rows[VAULT_VISIBLE_ROWS - 1].row_rect.bottom();
                let track_h = (bot - top).max(16.0);
                let max_scroll = (total - VAULT_VISIBLE_ROWS).max(1) as f32;
                let frac = (vm.scroll as f32 / max_scroll).clamp(0.0, 1.0);
                let thumb_h = ((VAULT_VISIBLE_ROWS as f32 / total as f32) * track_h).clamp(18.0, track_h);
                let thumb_y = top + (track_h - thumb_h) * frac;
                let tx = pill.right() - 10.0;
                unsafe {
                    dc.FillRoundedRectangle(&rounded_rect(RectF::new(tx, top, 3.0, track_h), 1.5), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)));
                    dc.FillRoundedRectangle(&rounded_rect(RectF::new(tx, thumb_y, 3.0, thumb_h), 1.5), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.34 * alpha)));
                }
            }
        }
        VaultUiScreen::Edit => {
            let n_foc = vm.active_field == Some(10);
            let u_foc = vm.active_field == Some(11);
            let us_foc = vm.active_field == Some(12);
            let p_foc = vm.active_field == Some(13);

            let n_txt = if vm.edit_name.is_empty() && !n_foc { "Nombre (ej. GitHub)".into() } else if n_foc { format!("{}▏", vm.edit_name) } else { vm.edit_name.clone() };
            let uri_txt = if vm.edit_uri.is_empty() && !u_foc { "https://sitio.com".into() } else if u_foc { format!("{}▏", vm.edit_uri) } else { vm.edit_uri.clone() };
            let us_txt = if vm.edit_user.is_empty() && !us_foc { "Usuario o correo".into() } else if us_foc { format!("{}▏", vm.edit_user) } else { vm.edit_user.clone() };
            let pw_txt = if vm.edit_pass_len == 0 && !p_foc { "Contraseña (o pulsa Gen)".into() } else { masked_dots(vm.edit_pass_len, p_foc) };

            draw_input(dc, brush, scratch, formats, layout.edit_name, &n_txt, vm.edit_name.is_empty(), n_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.edit_uri, &uri_txt, vm.edit_uri.is_empty(), u_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.edit_user, &us_txt, vm.edit_user.is_empty(), us_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_input(dc, brush, scratch, formats, layout.edit_password, &pw_txt, vm.edit_pass_len == 0, p_foc, accent_col, prim_col, sec_col, alpha)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.edit_gen_btn, "Gen", accent_col.with_alpha(if hov(ExpandedAction::VaultGenPassword) { 0.44 } else { 0.28 } * alpha), prim_col, 8.0)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.edit_cancel_btn, "Cancelar", ColorRgba::new(1.0, 1.0, 1.0, if hov(ExpandedAction::VaultCancelEdit) { 0.16 } else { 0.08 } * alpha), sec_col, 9.0)?;
            draw_chip_btn(dc, brush, scratch, formats, layout.edit_save_btn, if vm.busy { "Guardando…" } else { "Guardar" }, ColorRgba::from_hex(0x22C55E, if hov(ExpandedAction::VaultSaveEdit) { 0.42 } else { 0.26 } * alpha), prim_col, 9.0)?;

            let msg = if !vm.error_text.is_empty() { vm.error_text.as_str() } else if vm.edit_is_new { "Nueva credencial (cifrado AES-256-CBC + HMAC)" } else { "Editando credencial" };
            draw_text(
                dc, scratch, brush, if !vm.error_text.is_empty() { ColorRgba::from_hex(0xF87171, 0.95 * alpha) } else { sec_col },
                translucent, msg, &formats.tiny,
                RectF::new(pill.x + 18.0, pill.y + 155.0, layout.edit_cancel_btn.x - 8.0 - (pill.x + 18.0), 20.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
    }
    Ok(())
}
