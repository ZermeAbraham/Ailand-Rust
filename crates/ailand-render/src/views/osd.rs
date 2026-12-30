//! Liquid volume/brightness OSD and Quick Audio Switcher renderer.
//! Zero `dc.PushLayer` calls.

use ailand_core::{AudioDeviceIcon, ColorRgba, OsdKind, OsdState, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::BrushCache;
use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

fn draw_speaker_glyph(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    level: f32,
    muted: bool,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        // Minimal speaker cone silhouette
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(cx - 6.0, cy - 2.6, 3.8, 5.2), 1.0),
            b,
        );
        dc.DrawLine(Vector2 { X: cx - 2.6, Y: cy - 2.4 }, Vector2 { X: cx + 1.2, Y: cy - 5.2 }, b, 1.5, None);
        dc.DrawLine(Vector2 { X: cx - 2.6, Y: cy + 2.4 }, Vector2 { X: cx + 1.2, Y: cy + 5.2 }, b, 1.5, None);
        dc.DrawLine(Vector2 { X: cx + 1.2, Y: cy - 5.2 }, Vector2 { X: cx + 1.2, Y: cy + 5.2 }, b, 1.5, None);
        if muted {
            dc.DrawLine(Vector2 { X: cx + 3.2, Y: cy - 2.8 }, Vector2 { X: cx + 7.4, Y: cy + 2.8 }, b, 1.5, None);
            dc.DrawLine(Vector2 { X: cx + 7.4, Y: cy - 2.8 }, Vector2 { X: cx + 3.2, Y: cy + 2.8 }, b, 1.5, None);
        } else {
            if level > 0.04 {
                dc.DrawLine(Vector2 { X: cx + 3.8, Y: cy - 2.4 }, Vector2 { X: cx + 4.8, Y: cy }, b, 1.3, None);
                dc.DrawLine(Vector2 { X: cx + 4.8, Y: cy }, Vector2 { X: cx + 3.8, Y: cy + 2.4 }, b, 1.3, None);
            }
            if level > 0.50 {
                dc.DrawLine(Vector2 { X: cx + 6.0, Y: cy - 4.4 }, Vector2 { X: cx + 7.5, Y: cy }, b, 1.3, None);
                dc.DrawLine(Vector2 { X: cx + 7.5, Y: cy }, Vector2 { X: cx + 6.0, Y: cy + 4.4 }, b, 1.3, None);
            }
        }
    }
}

fn draw_brightness_glyph(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 3.1, radiusY: 3.1 },
            b,
        );
        for i in 0..8 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_4;
            dc.DrawLine(
                Vector2 { X: cx + a.cos() * 4.8, Y: cy + a.sin() * 4.8 },
                Vector2 { X: cx + a.cos() * 6.8, Y: cy + a.sin() * 6.8 },
                b,
                1.35,
                None,
            );
        }
    }
}

fn draw_audio_device_glyph(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    icon: AudioDeviceIcon,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        match icon {
            AudioDeviceIcon::Headphones => {
                dc.DrawEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy - 1.2 }, radiusX: 5.4, radiusY: 4.8 },
                    b,
                    1.5,
                    None,
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 6.8, cy - 0.5, 3.0, 5.6), 1.3),
                    b,
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx + 3.8, cy - 0.5, 3.0, 5.6), 1.3),
                    b,
                );
            }
            AudioDeviceIcon::Tv => {
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 6.8, cy - 4.8, 13.6, 8.6), 1.8),
                    b,
                    1.4,
                    None,
                );
                dc.DrawLine(Vector2 { X: cx - 3.6, Y: cy + 5.6 }, Vector2 { X: cx + 3.6, Y: cy + 5.6 }, b, 1.5, None);
            }
            AudioDeviceIcon::Speaker => {
                draw_speaker_glyph(dc, brush, cx, cy, 0.75, false, col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_osd(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    pill_radius: f32,
    osd: &OsdState,
    theme: ThemeSpec,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let cat_col = match osd.kind {
        OsdKind::Volume if osd.muted => ColorRgba::from_hex(0xEF4444, 1.0),
        OsdKind::Volume => accent_col,
        OsdKind::Brightness => ColorRgba::from_hex(0xFBBF24, 1.0),
        OsdKind::AudioDevice => ColorRgba::from_hex(0x38BDF8, 1.0),
    };
    let _ = brushes.fill_soft_spot(
        dc,
        pill,
        pill_radius,
        pill.x + 28.0,
        pill.center_y(),
        72.0,
        42.0,
        cat_col,
        0.22 * alpha,
    );

    let cx = pill.x + 26.0;
    let cy = pill.center_y();
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
            set_color(brush, cat_col.with_alpha(0.20 * alpha)),
        );
        dc.DrawEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
            set_color(brush, cat_col.with_alpha(0.42 * alpha)),
            0.9,
            None,
        );
    }

    match osd.kind {
        OsdKind::Volume => draw_speaker_glyph(dc, brush, cx, cy, osd.display_level, osd.muted, cat_col.with_alpha(alpha)),
        OsdKind::Brightness => draw_brightness_glyph(dc, brush, cx, cy, cat_col.with_alpha(alpha)),
        OsdKind::AudioDevice => draw_audio_device_glyph(dc, brush, cx, cy, osd.device_icon, cat_col.with_alpha(alpha)),
    }

    let left_x = pill.x + 48.0;
    let content_w = (pill.w - 68.0).max(80.0);

    match osd.kind {
        OsdKind::Volume | OsdKind::Brightness => {
            let pct = if osd.muted { 0 } else { (osd.display_level * 100.0).round() as i32 };
            let pct_label = if osd.muted { String::from("OFF") } else { format!("{pct}%") };
            draw_text(
                dc, scratch, brush,
                theme.text_primary.with_alpha(theme.text_primary.a * alpha),
                translucent, &osd.title, &formats.toast_title,
                RectF::new(left_x, pill.y + 8.0, content_w - 48.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc, scratch, brush,
                theme.text_secondary.with_alpha(0.95 * alpha),
                translucent, &pct_label, &formats.label,
                RectF::new(left_x + content_w - 48.0, pill.y + 8.0, 48.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;

            // Liquid bar track + sheen fill + glowing leading droplet
            let bar = RectF::new(left_x, pill.y + 32.0, content_w, 7.0);
            let fill_w = (bar.w * osd.display_level.clamp(0.0, 1.0)).max(0.0);
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(bar, 3.5),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.12 * alpha)),
                );
                if fill_w > 1.5 {
                    let fr = RectF::new(bar.x, bar.y, fill_w.max(7.0).min(bar.w), bar.h);
                    dc.FillRoundedRectangle(&rounded_rect(fr, 3.5), set_color(brush, cat_col.with_alpha(0.92 * alpha)));
                    dc.FillRectangle(
                        &to_d2d_rect(RectF::new(fr.x + 3.0, fr.y + 1.0, (fr.w - 6.0).max(0.0), 1.6)),
                        set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.30 * alpha)),
                    );
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: fr.right() - 3.5, Y: fr.center_y() },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.55 * alpha)),
                    );
                }
            }
        }
        OsdKind::AudioDevice => {
            draw_text(
                dc, scratch, brush,
                theme.text_primary.with_alpha(theme.text_primary.a * alpha),
                translucent, &osd.title, &formats.toast_title,
                RectF::new(left_x, pill.y + 7.0, content_w - 60.0, 20.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let count = osd.device_count.clamp(1, 6);
            let active = osd.device_index.min(count - 1);
            let total_w = (count as f32) * 8.0;
            let sx = left_x + content_w - total_w;
            for i in 0..count {
                let is_on = i == active;
                let dc_col = if is_on { cat_col.with_alpha(alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.24 * alpha) };
                unsafe {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: sx + (i as f32) * 8.0 + 3.0, Y: pill.y + 17.0 },
                            radiusX: if is_on { 2.8 } else { 2.0 },
                            radiusY: if is_on { 2.8 } else { 2.0 },
                        },
                        set_color(brush, dc_col),
                    );
                }
            }
            draw_text(
                dc, scratch, brush,
                theme.text_secondary.with_alpha(theme.text_secondary.a * alpha),
                translucent, &osd.subtitle, &formats.toast_sub,
                RectF::new(left_x, pill.y + 25.0, content_w - 78.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc, scratch, brush,
                theme.text_secondary.with_alpha(0.65 * alpha),
                translucent, "Rueda · cambiar", &formats.tiny,
                RectF::new(left_x + content_w - 76.0, pill.y + 25.0, 76.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
        }
    }
    Ok(())
}
