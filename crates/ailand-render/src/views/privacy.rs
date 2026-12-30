//! Discreet Direct2D privacy indicators for active microphone/camera apps and 1-click mic mute.
//! Zero `dc.PushLayer` calls and zero animation timers in idle state.

use ailand_core::{ColorRgba, IslandModel, PrivacyState, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows_numerics::Vector2;

use crate::d2d::TextFormats;
use crate::draw::{draw_text, rounded_rect, set_color};

const COLOR_CAM_HEX: u32 = 0x22C55E;
const COLOR_MIC_HEX: u32 = 0xF59E0B;
const COLOR_MUTE_HEX: u32 = 0xEF4444;

fn mic_color(muted: bool, alpha: f32) -> ColorRgba {
    ColorRgba::from_hex(if muted { COLOR_MUTE_HEX } else { COLOR_MIC_HEX }, alpha)
}

fn cam_color(alpha: f32) -> ColorRgba {
    ColorRgba::from_hex(COLOR_CAM_HEX, alpha)
}

fn primary_tint(privacy: &PrivacyState, alpha: f32) -> ColorRgba {
    if privacy.mic_muted && privacy.has_mic_device && (privacy.mic_active() || !privacy.cam_active())
    {
        ColorRgba::from_hex(COLOR_MUTE_HEX, alpha)
    } else if privacy.cam_active() && !privacy.mic_active() {
        ColorRgba::from_hex(COLOR_CAM_HEX, alpha)
    } else {
        ColorRgba::from_hex(COLOR_MIC_HEX, alpha)
    }
}

fn draw_single_dot(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    r: f32,
    color: ColorRgba,
    slash: bool,
) {
    unsafe {
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: r + 2.4,
                radiusY: r + 2.4,
            },
            set_color(brush, color.with_alpha(color.a * 0.28)),
        );
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: r,
                radiusY: r,
            },
            set_color(brush, color),
        );
        if slash {
            let s = r + 1.1;
            dc.DrawLine(
                Vector2 { X: cx - s, Y: cy + s },
                Vector2 { X: cx + s, Y: cy - s },
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, (color.a * 0.92).clamp(0.0, 1.0))),
                1.25,
                None,
            );
        }
    }
}

/// Paints 1 or 2 privacy dots centered around `(cx, cy)`. Returns the rightmost dot center x.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_privacy_dots(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    cam_active: bool,
    mic_active: bool,
    mic_muted: bool,
    alpha: f32,
) {
    let r = 2.9;
    let show_mic = mic_active || (mic_muted && !cam_active);
    match (cam_active, show_mic) {
        (true, true) => {
            draw_single_dot(dc, brush, cx - 3.6, cy, r - 0.3, cam_color(alpha), false);
            draw_single_dot(dc, brush, cx + 3.6, cy, r - 0.3, mic_color(mic_muted, alpha), mic_muted);
        }
        (true, false) => {
            draw_single_dot(dc, brush, cx, cy, r, cam_color(alpha), false);
        }
        (false, true) => {
            draw_single_dot(dc, brush, cx, cy, r, mic_color(mic_muted, alpha), mic_muted);
        }
        (false, false) => {}
    }
}

/// Compact idle privacy pill badge showing dot(s) + active app name (or hover mute prompt).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_compact_privacy_badge(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    badge: RectF,
    model: &IslandModel,
    translucent: bool,
    hovered: bool,
    alpha: f32,
) -> Result<()> {
    let p = &model.privacy;
    let bg_a = if hovered { 0.24 } else { 0.14 };
    let tint = primary_tint(p, bg_a * alpha);
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(badge, 11.0), set_color(brush, tint));
        if hovered {
            dc.DrawRoundedRectangle(
                &rounded_rect(badge, 11.0),
                set_color(brush, primary_tint(p, 0.55 * alpha)),
                1.0,
                None,
            );
        }
    }
    let dual = p.cam_active() && p.mic_active();
    let dot_cx = badge.x + if dual { 12.0 } else { 9.5 };
    paint_privacy_dots(
        dc,
        brush,
        dot_cx,
        badge.center_y(),
        p.cam_active(),
        p.mic_active(),
        p.mic_muted,
        alpha,
    );
    let label_owned;
    let label = if hovered && p.can_toggle_mute_from_compact() {
        if p.mic_muted { "Activar" } else { "Silenciar" }
    } else {
        label_owned = p.compact_label();
        label_owned.as_str()
    };
    let tx = dot_cx + if dual { 9.5 } else { 7.0 };
    let tw = (badge.right() - 5.0 - tx).max(16.0);
    draw_text(
        dc,
        scratch,
        brush,
        ColorRgba::new(0.98, 0.98, 1.0, (if hovered { 1.0 } else { 0.90 }) * alpha),
        translucent,
        label,
        &formats.tiny,
        RectF::new(tx, badge.y, tw, badge.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )
}

/// Discreet circular privacy indicator on the right edge of the compact media pill.
pub(super) fn paint_compact_media_privacy_dot(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    badge: RectF,
    model: &IslandModel,
    hovered: bool,
    alpha: f32,
) {
    let p = &model.privacy;
    unsafe {
        if hovered {
            dc.FillRoundedRectangle(
                &rounded_rect(badge, 11.0),
                set_color(brush, primary_tint(p, 0.24 * alpha)),
            );
            dc.DrawRoundedRectangle(
                &rounded_rect(badge, 11.0),
                set_color(brush, primary_tint(p, 0.52 * alpha)),
                1.0,
                None,
            );
        }
    }
    paint_privacy_dots(
        dc,
        brush,
        badge.center_x(),
        badge.center_y(),
        p.cam_active(),
        p.mic_active(),
        p.mic_muted,
        alpha,
    );
}

/// Expanded hub header chip showing active mic/cam app or muted status; click toggles mute.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_expanded_privacy_chip(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &TextFormats,
    chip: RectF,
    model: &IslandModel,
    translucent: bool,
    hovered: bool,
    alpha: f32,
) -> Result<()> {
    let p = &model.privacy;
    if !p.show_expanded_chip() || chip.w < 24.0 {
        return Ok(());
    }
    let bg_a = if hovered { 0.24 } else { 0.13 };
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(chip, 12.0),
            set_color(brush, primary_tint(p, bg_a * alpha)),
        );
        if hovered {
            dc.DrawRoundedRectangle(
                &rounded_rect(chip, 12.0),
                set_color(brush, primary_tint(p, 0.52 * alpha)),
                1.0,
                None,
            );
        }
    }
    let dual = p.cam_active() && p.mic_active();
    let dot_cx = if chip.w < 42.0 {
        chip.center_x()
    } else {
        chip.x + if dual { 13.0 } else { 10.5 }
    };
    paint_privacy_dots(
        dc,
        brush,
        dot_cx,
        chip.center_y(),
        p.cam_active(),
        p.mic_active(),
        p.mic_muted,
        alpha,
    );
    if chip.w < 42.0 {
        return Ok(());
    }
    let label_owned;
    let label = if hovered && p.has_mic_device {
        if p.mic_muted { "Activar" } else { "Silenciar" }
    } else {
        label_owned = p.compact_label();
        label_owned.as_str()
    };
    let tx = dot_cx + if dual { 10.0 } else { 7.5 };
    let tw = (chip.right() - 7.0 - tx).max(10.0);
    draw_text(
        dc,
        scratch,
        brush,
        ColorRgba::new(0.98, 0.98, 1.0, (if hovered { 1.0 } else { 0.92 }) * alpha),
        translucent,
        label,
        &formats.tiny,
        RectF::new(tx, chip.y, tw, chip.h),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )
}

/// Static micro-dot next to the OLED Peek filament when mic/cam is active (0 FPS in idle).
pub(super) fn paint_peek_privacy_dot(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    privacy: &PrivacyState,
    alpha: f32,
) {
    let color = primary_tint(privacy, alpha.clamp(0.0, 1.0));
    draw_single_dot(dc, brush, x, y, 2.3, color, privacy.mic_muted && privacy.has_mic_device);
}
