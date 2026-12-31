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
    shell_alpha: f32,
) -> Result<()> {
    let sa = shell_alpha.clamp(0.0, 1.0);
    if sa <= 0.004 {
        return Ok(());
    }
    // 1. Discreet quadratic contact shadow outside glass blur (skipped in Eco Mode)
    let eco = model.is_eco_mode();
    if !eco && theme.shadow_alpha > 0.01 {
        const STEPS: usize = 5;
        for i in 0..STEPS {
            let t = i as f32 / (STEPS - 1) as f32;
            let spread = 7.0 * (1.0 - t) + 0.7 * t;
            let y_off = 3.0 * (1.0 - t) + 0.5 * t;
            let a = theme.shadow_alpha * 0.25 * (1.0 - t * 0.75).powf(2.1) * (0.5 + 0.5 * t) * sa;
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

    // 2. Neutral smoked translucent tint (solid lightweight fill in Eco Mode) + cached sheen
    let tint_alpha = if eco && model.effective_theme_id().uses_backdrop_blur() {
        0.94 * sa
    } else {
        theme.glass_tint.a * sa
    };
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(pill, r),
            set_color(brush, theme.glass_tint.with_alpha(tint_alpha)),
        );
    }
    aura::paint_glass_sheen(dc, brushes, pill, r, theme.sheen_top, theme.sheen_bottom, sa)?;

    // 3. Reactive Album Aura wash (skip completely when user sets aura_intensity == 0)
    if model.settings.aura_intensity > 0
        && model.theme.supports_album_aura()
        && model.media.has_media
    {
        aura::paint_reactive_album_aura(dc, brushes, pill, r, model, theme, wash_bmp, sa)?;
    }

    // 4. Cursor spotlight
    if translucent {
        aura::paint_cursor_spotlight(dc, brushes, pill, r, model.cursor_dip, hover, sa)?;
    }

    // 5. Hairline double rim
    let reactive_int = if model.media.is_playing && model.effective_audio_waves() {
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
        sa,
    )
}
