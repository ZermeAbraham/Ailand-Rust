//! Enriched ephemeral toast notification renderer with category icons & accents.
//! ZERO `dc.PushLayer` calls.

use ailand_core::{ColorRgba, IslandModel, RectF, ThemeSpec, ToastKind};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::d2d::BrushCache;
use super::{draw_text, rounded_rect, set_color};

/// Rect of the right-side interactive action pill (e.g. `[Pegar]` on OTP banners, `[Abrir]` on magic links).
pub fn toast_action_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 78.0, pill.center_y() - 13.0, 64.0, 26.0)
}

/// Rect of the secondary interactive pill positioned left of the primary button (e.g. `[Copiar]`).
pub fn toast_secondary_action_btn_rect(pill: RectF) -> RectF {
    RectF::new(pill.right() - 78.0 - 66.0, pill.center_y() - 13.0, 60.0, 26.0)
}

fn toast_accent(kind: ToastKind, custom: Option<ColorRgba>, fallback: ColorRgba) -> ColorRgba {
    if let Some(c) = custom {
        return c;
    }
    match kind {
        ToastKind::Info => fallback,
        ToastKind::Otp => ColorRgba::from_hex(0x34D399, 1.0),
        ToastKind::MagicLink => ColorRgba::from_hex(0x2DD4BF, 1.0),
        ToastKind::VaultFill => ColorRgba::from_hex(0x60A5FA, 1.0),
        ToastKind::Gamepad => ColorRgba::from_hex(0x818CF8, 1.0),
        ToastKind::Power => ColorRgba::from_hex(0xFBBF24, 1.0),
        ToastKind::Download => ColorRgba::from_hex(0x38BDF8, 1.0),
        ToastKind::Notification => ColorRgba::from_hex(0xA78BFA, 1.0),
        ToastKind::Osd => fallback,
        ToastKind::SmartClip => ColorRgba::from_hex(0x818CF8, 1.0),
    }
}

fn draw_kind_glyph(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    kind: ToastKind,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        match kind {
            ToastKind::Info => {
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.5, radiusY: 4.5 },
                    b,
                );
            }
            ToastKind::Otp => {
                // Minimal key glyph
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 3.2, Y: cy },
                        radiusX: 3.1,
                        radiusY: 3.1,
                    },
                    b,
                    1.6,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy },
                    Vector2 { X: cx + 6.2, Y: cy },
                    b,
                    1.6,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + 4.4, Y: cy },
                    Vector2 { X: cx + 4.4, Y: cy + 2.8 },
                    b,
                    1.5,
                    None,
                );
            }
            ToastKind::MagicLink => {
                // Minimal two-loop chain-link glyph
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 6.8, cy - 3.0, 7.6, 6.0), 3.0),
                    b,
                    1.4,
                    None,
                );
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 0.8, cy - 3.0, 7.6, 6.0), 3.0),
                    b,
                    1.4,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 2.6, Y: cy },
                    Vector2 { X: cx + 2.6, Y: cy },
                    b,
                    1.4,
                    None,
                );
            }
            ToastKind::VaultFill => {
                // Minimal padlock glyph
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 5.2, cy - 0.8, 10.4, 7.6), 2.0),
                    b,
                    1.4,
                    None,
                );
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 3.2, cy - 5.6, 6.4, 6.4), 3.2),
                    b,
                    1.4,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy + 3.0 },
                        radiusX: 1.1,
                        radiusY: 1.1,
                    },
                    b,
                );
            }
            ToastKind::Gamepad => {
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 6.5, cy - 3.8, 13.0, 7.6), 3.2),
                    b,
                    1.4,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 4.0, Y: cy },
                    Vector2 { X: cx - 1.4, Y: cy },
                    b,
                    1.2,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx + 3.4, Y: cy },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    },
                    b,
                );
            }
            ToastKind::Power => {
                // Minimal battery silhouette + core fill
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 6.5, cy - 3.6, 11.4, 7.2), 1.8),
                    b,
                    1.3,
                    None,
                );
                dc.FillRectangle(
                    &super::to_d2d_rect(RectF::new(cx + 5.2, cy - 1.6, 1.8, 3.2)),
                    b,
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 4.6, cy - 1.8, 6.2, 3.6), 0.8),
                    b,
                );
            }
            ToastKind::Download => {
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy - 5.2 },
                    Vector2 { X: cx, Y: cy + 2.6 },
                    b,
                    1.6,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 3.6, Y: cy - 0.6 },
                    Vector2 { X: cx, Y: cy + 3.0 },
                    b,
                    1.6,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + 3.6, Y: cy - 0.6 },
                    Vector2 { X: cx, Y: cy + 3.0 },
                    b,
                    1.6,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 5.2, Y: cy + 5.2 },
                    Vector2 { X: cx + 5.2, Y: cy + 5.2 },
                    b,
                    1.5,
                    None,
                );
            }
            ToastKind::Notification => {
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 4.5, cy - 4.8, 9.0, 8.0), 4.0),
                    b,
                    1.4,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 5.8, Y: cy + 3.4 },
                    Vector2 { X: cx + 5.8, Y: cy + 3.4 },
                    b,
                    1.4,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy + 5.3 },
                        radiusX: 1.3,
                        radiusY: 1.3,
                    },
                    b,
                );
            }
            ToastKind::Osd => {
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.5, radiusY: 4.5 },
                    b,
                );
            }
            ToastKind::SmartClip => {
                // Clean 4-point sparkle glyph
                dc.DrawLine(Vector2 { X: cx, Y: cy - 5.6 }, Vector2 { X: cx, Y: cy + 5.6 }, b, 1.5, None);
                dc.DrawLine(Vector2 { X: cx - 5.6, Y: cy }, Vector2 { X: cx + 5.6, Y: cy }, b, 1.5, None);
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 2.0, radiusY: 2.0 },
                    b,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_toast(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let Some(toast) = model.toast.as_ref() else {
        return Ok(());
    };
    if toast.kind == ToastKind::Osd {
        if let Some(ref osd) = model.osd {
            return super::osd::paint_osd(
                dc, brush, brushes, scratch, formats, pill, pill_radius, osd,
                theme, accent_col, translucent, alpha,
            );
        }
    }
    let cat_col = toast_accent(toast.kind, toast.accent, accent_col);
    let _ = brushes.fill_soft_spot(
        dc,
        pill,
        pill_radius,
        pill.x + 28.0,
        pill.center_y(),
        72.0,
        42.0,
        cat_col,
        0.24 * alpha,
    );

    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    if let Some(swatch) = toast.swatch {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 11.5, radiusY: 11.5 },
                set_color(brush, swatch.with_alpha(alpha)),
            );
            dc.DrawEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 11.5, radiusY: 11.5 },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.72 * alpha)),
                1.2,
                None,
            );
        }
    } else {
        unsafe {
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
                set_color(brush, cat_col.with_alpha(0.22 * alpha)),
            );
            dc.DrawEllipse(
                &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
                set_color(brush, cat_col.with_alpha(0.45 * alpha)),
                0.9,
                None,
            );
        }
        draw_kind_glyph(dc, brush, cx, cy, toast.kind, cat_col.with_alpha(alpha));
    }

    let text_right_pad = if toast.secondary_action_label.is_some() {
        204.0
    } else if toast.action_label.is_some() {
        136.0
    } else {
        68.0
    };
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_primary.with_alpha(theme.text_primary.a * alpha),
        translucent,
        &toast.title,
        &formats.toast_title,
        RectF::new(pill.x + 48.0, pill.y + 7.0, (pill.w - text_right_pad).max(60.0), 20.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        theme.text_secondary.with_alpha(theme.text_secondary.a * alpha),
        translucent,
        &toast.subtitle,
        &formats.toast_sub,
        RectF::new(pill.x + 48.0, pill.y + 25.0, (pill.w - text_right_pad).max(60.0), 18.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    if let Some(ref sec_lbl) = toast.secondary_action_label {
        let sbtn = toast_secondary_action_btn_rect(pill);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(sbtn, 13.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.10 * alpha)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(sbtn, 13.0),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.28 * alpha)),
                0.9,
                None,
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            sec_lbl,
            &formats.chip,
            sbtn,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    if let Some(ref action_lbl) = toast.action_label {
        let btn = toast_action_btn_rect(pill);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(btn, 13.0),
                set_color(brush, cat_col.with_alpha(0.28 * alpha)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(btn, 13.0),
                set_color(brush, cat_col.with_alpha(0.65 * alpha)),
                0.9,
                None,
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            theme.text_primary.with_alpha(theme.text_primary.a * alpha),
            translucent,
            action_lbl,
            &formats.chip,
            btn,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    let bar_w = (pill.w - 48.0) * toast.progress();
    if bar_w > 2.0 {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(pill.x + 24.0, pill.bottom() - 4.5, bar_w, 2.2), 1.1),
                set_color(brush, cat_col.with_alpha(alpha)),
            );
        }
    }
    Ok(())
}
