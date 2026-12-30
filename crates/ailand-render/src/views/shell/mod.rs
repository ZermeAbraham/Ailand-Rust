//! Island shell chrome: shadow, smoked glass tint, sheen, reactive album aura,
//! cursor spotlight, double hairline rim, and borderless expanded header.
//! ZERO `dc.PushLayer` calls.

mod aura;
mod header;

use ailand_core::{ColorRgba, IslandModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_PRIMITIVE_BLEND_COPY,
    D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
};

use crate::d2d::{BrushCache, CachedBitmap};
use crate::draw::{rounded_rect, set_color};

pub(super) use header::paint_expanded_header;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_shell_chrome(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    pill: RectF,
    r: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    aura_override: Option<ColorRgba>,
    hover: f32,
    wash_bmp: Option<&CachedBitmap>,
) -> Result<()> {
    // 1. Discreet quadratic contact shadow outside glass blur
    if theme.shadow_alpha > 0.01 {
        const STEPS: usize = 10;
        for i in 0..STEPS {
            let t = i as f32 / (STEPS - 1) as f32;
            let spread = 7.0 * (1.0 - t) + 0.7 * t;
            let y_off = 3.0 * (1.0 - t) + 0.5 * t;
            let a = theme.shadow_alpha * 0.145 * (1.0 - t * 0.75).powf(2.1) * (0.5 + 0.5 * t);
            let sr = RectF::new(
                pill.x - spread,
                pill.y - spread * 0.25 + y_off,
                pill.w + spread * 2.0,
                pill.h + spread * 0.90,
            );
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(sr, r + spread),
                    set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, a.clamp(0.0, 0.35))),
                );
            }
        }
        unsafe {
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            dc.FillRoundedRectangle(
                &rounded_rect(pill, r),
                set_color(brush, ColorRgba::new(0.0, 0.0, 0.0, 0.0)),
            );
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    // 2. Neutral smoked translucent tint + cached sheen
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, r), set_color(brush, theme.glass_tint));
    }
    aura::paint_glass_sheen(dc, brushes, pill, r, theme.sheen_top, theme.sheen_bottom)?;

    // 3. Reactive Album Aura wash (skip completely when user sets aura_intensity == 0)
    if model.settings.aura_intensity > 0 {
        if model.theme.supports_album_aura() && model.media.has_media {
            aura::paint_reactive_album_aura(dc, brushes, pill, r, model, theme, wash_bmp)?;
        } else if theme.aura_glow.a > 0.01 {
            brushes.fill_soft_spot(
                dc,
                pill,
                r,
                pill.x + pill.w * 0.22,
                pill.y + pill.h * 0.36,
                (pill.w * 0.55).max(30.0),
                (pill.h * 0.90).max(24.0),
                theme.aura_glow,
                (theme.aura_glow.a + hover * 0.04).clamp(0.0, 0.34),
            )?;
        }
    }

    // 4. Cursor spotlight
    if translucent {
        aura::paint_cursor_spotlight(dc, brushes, pill, r, model.cursor_dip, hover)?;
    }

    // 5. Hairline double rim
    let reactive_int = if model.media.is_playing && model.settings.audio_reactive_waves {
        (model.settings.aura_intensity as f32 / 100.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    aura::paint_double_rim(
        dc,
        brush,
        brushes,
        pill,
        r,
        theme,
        aura_override,
        hover,
        model.aura_bass,
        model.aura_high,
        reactive_int,
    )
}
