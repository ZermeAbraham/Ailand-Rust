//! Generic first-run Onboarding view rendered INSIDE the island (`IslandState::Onboarding`).
//! 3 concise steps: Theme picker → Privacy & OTP opt-in → Essential hotkeys. ZERO `dc.PushLayer`.

use std::fmt::Write;

use ailand_core::{theme_spec, ColorRgba, HotkeyAction, IslandModel, RectF, ThemeId, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use super::{draw_text, rounded_rect, set_color};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingHit {
    Theme(ThemeId),
    ToggleNotif,
    ToggleOtp,
    ToggleSmartPeek,
    Skip,
    NextOrFinish,
}

fn next_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 108.0, pill.bottom() - 40.0, 90.0, 26.0)
}

fn skip_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.x + 18.0, pill.bottom() - 40.0, 68.0, 26.0)
}

fn theme_card_rect(pill: RectF, idx: usize) -> RectF {
    let w = (pill.w - 36.0 - 20.0) / 3.0;
    RectF::new(pill.x + 18.0 + idx as f32 * (w + 10.0), pill.y + 68.0, w, 86.0)
}

fn toggle_row_rect(pill: RectF, idx: usize) -> RectF {
    RectF::new(pill.x + 18.0, pill.y + 64.0 + idx as f32 * 34.0, pill.w - 36.0, 28.0)
}

pub fn hit_test_onboarding_in_pill(
    pill: RectF,
    step: u8,
    px: f32,
    py: f32,
) -> Option<OnboardingHit> {
    if next_btn_rect(pill).contains(px, py) {
        return Some(OnboardingHit::NextOrFinish);
    }
    if skip_btn_rect(pill).contains(px, py) {
        return Some(OnboardingHit::Skip);
    }
    match step {
        0 => {
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                if theme_card_rect(pill, i).contains(px, py) {
                    return Some(OnboardingHit::Theme(id));
                }
            }
        }
        1 => {
            if toggle_row_rect(pill, 0).contains(px, py) { return Some(OnboardingHit::ToggleNotif); }
            if toggle_row_rect(pill, 1).contains(px, py) { return Some(OnboardingHit::ToggleOtp); }
            if toggle_row_rect(pill, 2).contains(px, py) { return Some(OnboardingHit::ToggleSmartPeek); }
        }
        _ => {}
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_onboarding(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    f: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let a = alpha.clamp(0.0, 1.0);
    let prim = theme.text_primary.with_alpha(theme.text_primary.a * a);
    let sec = theme.text_secondary.with_alpha(theme.text_secondary.a * a);
    let accent = theme.accent;
    let step = model.onboarding_step.min(2);

    let (title, subtitle) = match step {
        0 => ("Bienvenido a Ailand v5", "Elige tu estilo visual (puedes cambiarlo cuando quieras)"),
        1 => ("Privacidad y OTP (opt-in)", "Nada sale de tu PC salvo APIs que actives explícitamente"),
        _ => ("Atajos esenciales", "Todo personalizable en Configuración → Atajos"),
    };
    draw_text(dc, scratch, brush, prim, translucent, title, &f.title, RectF::new(pill.x + 18.0, pill.y + 16.0, pill.w - 96.0, 22.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
    draw_text(dc, scratch, brush, sec, translucent, subtitle, &f.tiny, RectF::new(pill.x + 18.0, pill.y + 37.0, pill.w - 36.0, 18.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;

    // Step dots (top-right)
    for i in 0..3u8 {
        let col = if i == step { accent.with_alpha(a) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.25 * a) };
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: pill.right() - 48.0 + i as f32 * 13.0, Y: pill.y + 27.0 },
                    radiusX: if i == step { 3.8 } else { 2.6 },
                    radiusY: if i == step { 3.8 } else { 2.6 },
                },
                set_color(brush, col),
            );
        }
    }

    match step {
        0 => {
            for (i, id) in ThemeId::ALL.into_iter().enumerate() {
                let cr = theme_card_rect(pill, i);
                let active = model.theme == id;
                let bg = match id {
                    ThemeId::LiquidGlass => ColorRgba::from_hex(0x1E222E, 0.88 * a),
                    ThemeId::AlbumAura => ColorRgba::from_hex(0x3B1838, 0.90 * a),
                    ThemeId::OledPure => ColorRgba::from_hex(0x000000, 0.96 * a),
                };
                unsafe {
                    dc.FillRoundedRectangle(&rounded_rect(cr, 12.0), set_color(brush, bg));
                    dc.DrawRoundedRectangle(
                        &rounded_rect(cr, 12.0),
                        set_color(brush, if active { prim } else { ColorRgba::new(1.0, 1.0, 1.0, 0.14 * a) }),
                        if active { 1.5 } else { 0.8 },
                        None,
                    );
                    dc.FillEllipse(
                        &D2D1_ELLIPSE { point: Vector2 { X: cr.center_x(), Y: cr.y + 30.0 }, radiusX: 8.0, radiusY: 8.0 },
                        set_color(brush, theme_spec(id).accent.with_alpha(a)),
                    );
                }
                draw_text(dc, scratch, brush, prim, translucent, id.label(), &f.chip, RectF::new(cr.x, cr.bottom() - 30.0, cr.w, 22.0), DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
        }
        1 => {
            let rows = [
                ("Notificaciones Windows (WinRT)", model.settings.mod_notifications),
                ("Lector OTP (2FA) con exclusión Win+V", model.settings.mod_otp),
                ("Repliegue inteligente en navegadores", model.settings.smart_browser_peek),
            ];
            for (i, (label, on)) in rows.iter().enumerate() {
                let rr = toggle_row_rect(pill, i);
                unsafe {
                    dc.FillRoundedRectangle(&rounded_rect(rr, 8.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06 * a)));
                    let tr = RectF::new(rr.right() - 42.0, rr.center_y() - 9.0, 34.0, 18.0);
                    dc.FillRoundedRectangle(&rounded_rect(tr, 9.0), set_color(brush, if *on { accent.with_alpha(0.92 * a) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.18 * a) }));
                    let kx = if *on { tr.right() - 9.0 } else { tr.x + 9.0 };
                    dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: kx, Y: tr.center_y() }, radiusX: 6.5, radiusY: 6.5 }, set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, a)));
                }
                draw_text(dc, scratch, brush, prim, translucent, label, &f.chip, RectF::new(rr.x + 12.0, rr.y, rr.w - 64.0, rr.h), DWRITE_TEXT_ALIGNMENT_LEADING)?;
            }
        }
        _ => {
            let hk = &model.settings.hotkeys;
            for i in 0..4usize {
                text_buf.clear();
                let desc = match i {
                    0 => {
                        let _ = write!(text_buf, "{}", hk.get(HotkeyAction::QuickAsk).format_label());
                        "Quick Ask (Gemini / Conversor / Apps)"
                    }
                    1 => {
                        let _ = write!(text_buf, "{}", hk.get(HotkeyAction::Screenshot).format_label());
                        "Captura + Editor 1:1 + OCR + Pin"
                    }
                    2 => {
                        let _ = write!(text_buf, "{} / Botón Home", hk.get(HotkeyAction::GameBar).format_label());
                        "Game Bar integrada"
                    }
                    _ => {
                        let _ = write!(
                            text_buf,
                            "{} / {}",
                            hk.get(HotkeyAction::PasteOtp).format_label(),
                            hk.get(HotkeyAction::DiscordVoice).format_label()
                        );
                        "Pegar OTP / Discord Voz"
                    }
                };
                let y = pill.y + 64.0 + i as f32 * 26.0;
                draw_text(dc, scratch, brush, accent.with_alpha(a), translucent, text_buf, &f.tiny, RectF::new(pill.x + 18.0, y, 185.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
                draw_text(dc, scratch, brush, sec, translucent, desc, &f.tiny, RectF::new(pill.x + 206.0, y, pill.w - 224.0, 20.0), DWRITE_TEXT_ALIGNMENT_LEADING)?;
            }
        }
    }

    let sk = skip_btn_rect(pill);
    let nx = next_btn_rect(pill);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(sk, 10.0), set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * a)));
        dc.FillRoundedRectangle(&rounded_rect(nx, 10.0), set_color(brush, accent.with_alpha(0.36 * a)));
    }
    draw_text(dc, scratch, brush, sec, translucent, "Omitir", &f.tiny, sk, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    draw_text(dc, scratch, brush, prim, translucent, if step >= 2 { "Empezar" } else { "Siguiente" }, &f.chip, nx, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    Ok(())
}
