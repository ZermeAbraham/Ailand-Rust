//! Redesigned Smart Top-Edge Peek capsule (`96x7` idle / `132x8` playing).
//! Sits cleanly at `y = 2` DIP inside the unified top-edge stage with ZERO vertical HWND jumps.
//! ZERO `dc.PushLayer` calls.

use ailand_core::{ColorRgba, IslandModel, RectF};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows_numerics::Vector2;

use super::{paint_soft_spot, rounded_rect, set_color, to_d2d_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_peek(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    r: f32,
    model: &IslandModel,
    accent_col: ColorRgba,
    hover: f32,
    alpha: f32,
) {
    if alpha <= 0.02 {
        return;
    }
    let playing = model.media.has_media && model.media.is_playing;
    let has_media = model.media.has_media;

    // 1. Subtle outer glow when playing or hovered
    if playing || hover > 0.05 {
        let halo_a = (if playing {
            0.14 + model.aura_bass * 0.18 + hover * 0.10
        } else {
            0.10 * hover
        } * alpha)
            .clamp(0.0, 0.34);
        let halo = RectF::new(pill.x - 5.0, pill.y - 1.5, pill.w + 10.0, pill.h + 3.5);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(halo, r + 2.5),
                set_color(brush, accent_col.with_alpha(halo_a)),
            );
        }
    }

    // 2. Dark smoked glass micro-capsule body
    let body_a = ((if playing { 0.88 } else { 0.80 }) + hover * 0.10).clamp(0.0, 0.96) * alpha;
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(pill, r),
            set_color(brush, ColorRgba::from_hex(0x0E1016, body_a)),
        );
    }

    // 3. Album Aura gradient wash inside the capsule when media is active
    if has_media {
        let wash_a = (if playing {
            0.34 + model.aura_bass * 0.24 + hover * 0.12
        } else {
            0.22 + hover * 0.12
        }) * alpha;
        let _ = paint_soft_spot(
            dc,
            pill,
            r,
            pill.x + pill.w * 0.26,
            pill.center_y(),
            pill.w * 0.42,
            pill.h * 1.4,
            accent_col,
            wash_a,
        );
        let _ = paint_soft_spot(
            dc,
            pill,
            r,
            pill.right() - pill.w * 0.22,
            pill.center_y(),
            pill.w * 0.30,
            pill.h * 1.3,
            accent_col,
            wash_a * 0.65,
        );
    }

    // 4. Subtle hairline rim (brighter top specular edge)
    let top_rim = if playing {
        ColorRgba::new(
            accent_col.r * 0.55 + 0.45,
            accent_col.g * 0.55 + 0.45,
            accent_col.b * 0.55 + 0.45,
            (0.42 + hover * 0.26) * alpha,
        )
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, (0.28 + hover * 0.24) * alpha)
    };
    let bot_rim = ColorRgba::new(1.0, 1.0, 1.0, (0.08 + hover * 0.08) * alpha);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(top_rim) },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(bot_rim) },
    ];
    if let Ok(col) = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )
    } {
        let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { X: pill.center_x(), Y: pill.y },
            endPoint: Vector2 { X: pill.center_x(), Y: pill.bottom() },
        };
        if let Ok(grad) = unsafe { dc.CreateLinearGradientBrush(&lg, None, &col) } {
            let rim = RectF::new(pill.x + 0.4, pill.y + 0.4, pill.w - 0.8, pill.h - 0.8);
            unsafe {
                dc.DrawRoundedRectangle(&rounded_rect(rim, (r - 0.4).max(0.5)), &grad, 0.9, None);
            }
        }
    }

    // 5. Center detail: luminous jewel (idle) OR 3 animated micro-equalizer bars (playing)
    if playing {
        let bars = model.media.audio_bars;
        let samples = [bars[0], bars[2], bars[4]];
        let bar_w = 2.2;
        let gap = 3.2;
        let total_w = bar_w * 3.0 + gap * 2.0;
        let start_x = pill.center_x() - total_w * 0.5;
        let bright = ColorRgba::new(
            accent_col.r * 0.42 + 0.58,
            accent_col.g * 0.42 + 0.58,
            accent_col.b * 0.42 + 0.58,
            (0.92 * alpha).clamp(0.0, 1.0),
        );
        for (i, amp) in samples.into_iter().enumerate() {
            let h = (2.2 + amp.clamp(0.0, 1.0) * (pill.h - 3.2).max(2.6)).clamp(2.2, pill.h - 1.6);
            let x = start_x + i as f32 * (bar_w + gap);
            let y = pill.center_y() - h * 0.5;
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(x, y, bar_w, h), bar_w * 0.5),
                    set_color(brush, bright),
                );
            }
        }
    } else if has_media {
        // Paused media: calm accented dot + hairline
        let jewel_w = 30.0 + hover * 6.0;
        let jewel = RectF::new(
            pill.center_x() - jewel_w * 0.5,
            pill.center_y() - 1.1,
            jewel_w,
            2.2,
        );
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(jewel, 1.1),
                set_color(brush, accent_col.with_alpha((0.68 + hover * 0.25) * alpha)),
            );
        }
    } else {
        // Idle desktop / browser peek: refined luminous accent pill
        let jewel_w = 26.0 + hover * 10.0;
        let jewel = RectF::new(
            pill.center_x() - jewel_w * 0.5,
            pill.center_y() - 1.1,
            jewel_w,
            2.2,
        );
        let j_col = ColorRgba::new(
            accent_col.r * 0.35 + 0.65,
            accent_col.g * 0.35 + 0.65,
            accent_col.b * 0.35 + 0.65,
            (0.62 + hover * 0.34).clamp(0.4, 0.98) * alpha,
        );
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(jewel, 1.1), set_color(brush, j_col));
        }
    }
}
