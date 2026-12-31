//! Sleek glowing Volume/Brightness OSD (with mute tremor) and Quick Audio Switcher renderer.
//! Strictly ZERO `dc.PushLayer` calls.

use ailand_core::{AudioDeviceIcon, ColorRgba, OsdKind, OsdState, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows_numerics::Vector2;

use crate::d2d::BrushCache;
use super::glow_bar::paint_glow_track_bar;
use super::{draw_text, rounded_rect, set_color};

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
        dc.FillRoundedRectangle(
            &rounded_rect(RectF::new(cx - 6.0, cy - 2.6, 3.8, 5.2), 1.0),
            b,
        );
        dc.DrawLine(Vector2 { X: cx - 2.6, Y: cy - 2.4 }, Vector2 { X: cx + 1.2, Y: cy - 5.2 }, b, 1.5, None);
        dc.DrawLine(Vector2 { X: cx - 2.6, Y: cy + 2.4 }, Vector2 { X: cx + 1.2, Y: cy + 5.2 }, b, 1.5, None);
        dc.DrawLine(Vector2 { X: cx + 1.2, Y: cy - 5.2 }, Vector2 { X: cx + 1.2, Y: cy + 5.2 }, b, 1.5, None);
        if muted {
            dc.DrawLine(Vector2 { X: cx + 3.2, Y: cy - 2.8 }, Vector2 { X: cx + 7.4, Y: cy + 2.8 }, b, 1.55, None);
            dc.DrawLine(Vector2 { X: cx + 7.4, Y: cy - 2.8 }, Vector2 { X: cx + 3.2, Y: cy + 2.8 }, b, 1.55, None);
        } else {
            if level > 0.04 {
                dc.DrawLine(Vector2 { X: cx + 3.8, Y: cy - 2.4 }, Vector2 { X: cx + 4.9, Y: cy }, b, 1.35, None);
                dc.DrawLine(Vector2 { X: cx + 4.9, Y: cy }, Vector2 { X: cx + 3.8, Y: cy + 2.4 }, b, 1.35, None);
            }
            if level > 0.50 {
                dc.DrawLine(Vector2 { X: cx + 6.2, Y: cy - 4.5 }, Vector2 { X: cx + 7.7, Y: cy }, b, 1.35, None);
                dc.DrawLine(Vector2 { X: cx + 7.7, Y: cy }, Vector2 { X: cx + 6.2, Y: cy + 4.5 }, b, 1.35, None);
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
        dc.DrawEllipse(
            &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 3.6, radiusY: 3.6 },
            b,
            1.45,
            None,
        );
        for i in 0..8 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_4;
            dc.DrawLine(
                Vector2 { X: cx + a.cos() * 5.2, Y: cy + a.sin() * 5.2 },
                Vector2 { X: cx + a.cos() * 7.2, Y: cy + a.sin() * 7.2 },
                b,
                1.4,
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
    let icon_col = match osd.kind {
        OsdKind::Volume if osd.muted => ColorRgba::from_hex(0xEF4444, 1.0),
        OsdKind::Volume => ColorRgba::from_hex(0xF8FAFC, 1.0),
        OsdKind::Brightness => ColorRgba::from_hex(0xFACC15, 1.0),
        OsdKind::AudioDevice => ColorRgba::from_hex(0x38BDF8, 1.0),
    };
    let bar_col = match osd.kind {
        OsdKind::Volume if osd.muted => ColorRgba::from_hex(0xEF4444, 1.0),
        OsdKind::Volume => accent_col,
        OsdKind::Brightness => ColorRgba::from_hex(0xFB4B7A, 1.0),
        OsdKind::AudioDevice => ColorRgba::from_hex(0x38BDF8, 1.0),
    };

    let cy = pill.center_y();
    let base_cx = pill.x + 28.0;
    let shake_x = osd.shake_offset_dip();
    let cx = base_cx + shake_x;

    // Subtle ambient colored wash behind the pill matching the active slider glow
    let _ = brushes.fill_soft_spot(
        dc,
        pill,
        pill_radius,
        if matches!(osd.kind, OsdKind::Volume | OsdKind::Brightness) {
            pill.x + 54.0 + (pill.w - 118.0) * osd.display_level.clamp(0.0, 1.0)
        } else {
            base_cx
        },
        cy,
        82.0,
        42.0,
        bar_col,
        (0.20 + osd.icon_pulse * 0.08) * alpha,
    );

    match osd.kind {
        OsdKind::Volume | OsdKind::Brightness => {
            if osd.kind == OsdKind::Volume {
                draw_speaker_glyph(dc, brush, cx, cy, osd.display_level, osd.muted, icon_col.with_alpha(alpha));
            } else {
                draw_brightness_glyph(dc, brush, cx, cy, icon_col.with_alpha(alpha));
            }

            let track = RectF::new(pill.x + 54.0, cy - 3.0, (pill.w - 116.0).max(80.0), 6.0);
            let lvl = if osd.muted { 0.0 } else { osd.display_level };
            paint_glow_track_bar(dc, brush, track, lvl, bar_col, osd.icon_pulse, alpha, true);

            let pct = if osd.muted { 0 } else { (osd.display_level * 100.0).round() as i32 };
            let pct_label = if osd.muted { String::from("OFF") } else { format!("{pct}%") };
            draw_text(
                dc,
                scratch,
                brush,
                if osd.muted {
                    ColorRgba::from_hex(0xFCA5A5, alpha)
                } else {
                    theme.text_primary.with_alpha(0.96 * alpha)
                },
                translucent,
                &pct_label,
                &formats.toast_title,
                RectF::new(pill.right() - 56.0, pill.y, 42.0, pill.h),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
        }
        OsdKind::AudioDevice => {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: base_cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
                    set_color(brush, bar_col.with_alpha(0.20 * alpha)),
                );
                dc.DrawEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: base_cx, Y: cy }, radiusX: 13.0, radiusY: 13.0 },
                    set_color(brush, bar_col.with_alpha(0.42 * alpha)),
                    0.9,
                    None,
                );
            }
            draw_audio_device_glyph(dc, brush, base_cx, cy, osd.device_icon, bar_col.with_alpha(alpha));
            let left_x = pill.x + 50.0;
            let content_w = (pill.w - 70.0).max(80.0);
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
                let dc_col = if is_on { bar_col.with_alpha(alpha) } else { ColorRgba::new(1.0, 1.0, 1.0, 0.24 * alpha) };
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
