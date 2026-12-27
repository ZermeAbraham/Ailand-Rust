//! Smart Top-Edge Peek handle (`76x5` DIP hairline capsule).
//! Replaces Modo Bolita with a zero-clutter edge handle that sits above browser tabs.
//! ZERO `dc.PushLayer` calls.

use ailand_core::{ColorRgba, IslandModel, RectF};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};

use super::{rounded_rect, set_color};

pub(super) fn paint_peek(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    pill: RectF,
    r: f32,
    model: &IslandModel,
    accent_col: ColorRgba,
    hover: f32,
) {
    let playing = model.media.has_media && model.media.is_playing;
    let base_col = if playing {
        let glow = (0.58 + hover * 0.34 + model.aura_bass * 0.25).clamp(0.45, 0.98);
        ColorRgba::new(
            accent_col.r * 0.65 + 0.35,
            accent_col.g * 0.65 + 0.35,
            accent_col.b * 0.65 + 0.35,
            glow,
        )
    } else {
        ColorRgba::new(1.0, 1.0, 1.0, (0.42 + hover * 0.38).clamp(0.35, 0.90))
    };

    unsafe {
        if playing && (model.aura_bass > 0.08 || hover > 0.1) {
            let halo = RectF::new(pill.x - 4.0, pill.y - 1.5, pill.w + 8.0, pill.h + 3.0);
            let ha = (0.16 + model.aura_bass * 0.18 + hover * 0.12).clamp(0.0, 0.38);
            dc.FillRoundedRectangle(
                &rounded_rect(halo, r + 2.0),
                set_color(brush, accent_col.with_alpha(ha)),
            );
        }
        dc.FillRoundedRectangle(&rounded_rect(pill, r), set_color(brush, base_col));
    }
}
