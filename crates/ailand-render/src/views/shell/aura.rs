//! Glass sheen, reactive album aura (1:1 parity with Python `glass.py`), cursor spotlight,
//! and double hairline rim backed by `BrushCache` and cached bitmap brush (zero PushLayer).

use ailand_core::{ColorRgba, IslandModel, IslandState, RectF, ThemeId, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};

use crate::d2d::{BrushCache, CachedBitmap, LinearGradSpec, LinearSlot};
use crate::draw::{paint_rounded_bitmap, paint_rounded_bitmap_cached, rounded_rect, set_color};

const AURA_MIN_OPACITY: f32 = 0.22;
const AURA_MAX_OPACITY: f32 = 0.82;
const AURA_RADIUS_BASE: f32 = 0.38;
const AURA_RADIUS_EXPANSION: f32 = 0.24;
const AURA_DRIFT_SPAN: f32 = 0.16;

pub(super) fn paint_glass_sheen(
    dc: &ID2D1DeviceContext,
    brushes: &mut BrushCache,
    pill: RectF,
    radius: f32,
    top_col: ColorRgba,
    bottom_col: ColorRgba,
    shell_alpha: f32,
) -> Result<()> {
    if top_col.a <= 0.004 && bottom_col.a <= 0.004 {
        return Ok(());
    }
    brushes.fill_linear_vertical(
        dc,
        LinearGradSpec {
            slot: LinearSlot::Sheen,
            rect: pill,
            radius,
            top: top_col,
            mid: ColorRgba::new(1.0, 1.0, 1.0, 0.0),
            bottom: bottom_col,
            opacity: shell_alpha.clamp(0.0, 1.0),
            stroke_only: false,
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_reactive_album_aura(
    dc: &ID2D1DeviceContext,
    brushes: &mut BrushCache,
    pill: RectF,
    radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    wash_bmp: Option<&CachedBitmap>,
    shell_alpha: f32,
) -> Result<()> {
    if model.settings.aura_intensity == 0 {
        return Ok(());
    }
    let sa = shell_alpha.clamp(0.0, 1.0);
    let intensity = (model.settings.aura_intensity as f32 / 100.0).clamp(0.0, 1.0);
    let int_gain = 0.18 + 1.05 * intensity.powf(0.85);
    let oled_scale = if model.theme == ThemeId::OledPure { 0.88 } else { 1.0 };
    let fallback = model.media.aura_color.unwrap_or(theme.accent);
    let [c_main, c_left, c_mid] = model
        .media
        .aura_palette
        .unwrap_or([fallback, fallback, fallback]);

    let is_compact = model.state == IslandState::Compact && pill.h <= 64.0;
    let reactive = model.media.is_playing && model.settings.audio_reactive_waves;
    let b = if reactive { model.aura_bass.clamp(0.0, 1.0) } else { 0.0 };
    let m = if reactive { (model.aura_mid * 0.92).clamp(0.0, 1.0) } else { 0.0 };
    let hi = if reactive { (model.aura_high * 0.72).clamp(0.0, 1.0) } else { 0.0 };
    let phase = if reactive { model.aura_phase } else { 0.0 };
    let drive = (b * 0.62 + m * 0.30 + hi * 0.14).clamp(0.0, 1.0);
    let glow_scale = (AURA_MIN_OPACITY + (AURA_MAX_OPACITY - AURA_MIN_OPACITY) * drive)
        * int_gain
        * oled_scale
        * sa;

    if let Some(wb) = wash_bmp {
        let wash_opacity = if is_compact {
            (0.24 + 0.20 * drive) * int_gain * oled_scale
        } else {
            (0.14 + 0.10 * drive) * int_gain * oled_scale
        };
        let op = wash_opacity.min(if is_compact { 0.52 } else { 0.30 }) * sa;
        if let Some(ref bb) = wb.brush {
            paint_rounded_bitmap_cached(dc, &wb.bmp, bb, pill, radius, op);
        } else {
            let _ = paint_rounded_bitmap(dc, &wb.bmp, pill, radius, op);
        }
    }

    if is_compact {
        let w = pill.w.max(20.0);
        let h = pill.h.max(12.0);
        // 1) Right warm/primary spot expanding with bass
        let main_cx = pill.x + w * (0.82 - 0.04 * (phase * 0.65).sin() - m * 0.03);
        let main_cy = pill.y + h * (0.88 + 0.05 * (phase * 0.45).cos());
        let main_r = w * (AURA_RADIUS_BASE + b * AURA_RADIUS_EXPANSION * (0.5 + 0.5 * intensity));
        brushes.fill_soft_spot(
            dc,
            pill,
            radius,
            main_cx,
            main_cy,
            main_r,
            h * 1.48,
            c_main,
            ((0.20 + 0.36 * b) * glow_scale).min(0.60),
        )?;

        // 2) Left cool/ambient spot under artwork breathing with mid + high
        let left_drift = (phase * 0.55).sin() * (AURA_DRIFT_SPAN * 0.30 * (0.30 + m));
        brushes.fill_soft_spot(
            dc,
            pill,
            radius,
            pill.x + w * (0.16 + left_drift),
            pill.y + h * 0.90,
            w * (0.36 + m * 0.10 + hi * 0.05),
            h * 1.38,
            c_left,
            ((0.18 + 0.24 * m + 0.14 * hi) * glow_scale).min(0.52),
        )?;

        // 3) Sweeping low center spot drifting with mids
        let drift_x = 0.50 + (phase * 0.85).sin() * (AURA_DRIFT_SPAN * (0.30 + 0.60 * m));
        brushes.fill_soft_spot(
            dc,
            pill,
            radius,
            pill.x + w * drift_x,
            pill.y + h * (0.96 - 0.06 * (phase * 0.70).cos()),
            w * (0.32 + m * 0.12),
            h * 1.28,
            c_mid,
            ((0.08 + 0.24 * m) * glow_scale).min(0.36),
        )?;

        // 4) Delicate high-frequency shimmer near artwork when treble peaks
        if hi > 0.04 {
            let hi_col = ColorRgba::new(
                (c_left.r * 0.65 + c_main.r * 0.35) * 0.7 + 0.3,
                (c_left.g * 0.65 + c_main.g * 0.35) * 0.7 + 0.3,
                (c_left.b * 0.65 + c_main.b * 0.35) * 0.7 + 0.3,
                1.0,
            );
            brushes.fill_soft_spot(
                dc,
                pill,
                radius,
                pill.x + w * (0.14 + 0.05 * (phase * 1.05).sin()),
                pill.y + h * 0.72,
                w * 0.24,
                h * 1.05,
                hi_col,
                (0.24 * hi * glow_scale).min(0.28),
            )?;
        }

        // Subtle dark top veil to preserve crisp white lyric legibility over vivid album colors.
        brushes.fill_linear_vertical(
            dc,
            LinearGradSpec {
                slot: LinearSlot::Veil,
                rect: RectF::new(pill.x, pill.y, pill.w, h * 0.62),
                radius,
                top: ColorRgba::new(0.027, 0.035, 0.055, 0.56),
                mid: ColorRgba::new(0.031, 0.039, 0.062, 0.24),
                bottom: ColorRgba::new(0.0, 0.0, 0.0, 0.0),
                opacity: sa,
                stroke_only: false,
            },
        )?;
    } else {
        // Expanded hub: diffused primary, secondary & subtle mid wash breathing with music
        let drift = if reactive {
            (phase * 0.55).sin() * pill.w * 0.045
        } else {
            0.0
        };
        let exp_gain = (0.48 + 0.72 * intensity.powf(0.85)) * sa;
        let bass_boost = 1.0 + 0.48 * b;
        brushes.fill_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.16 + drift,
            pill.y + pill.h * 0.48,
            pill.w * (0.40 + 0.08 * b),
            pill.h * (0.76 + 0.08 * b),
            c_main,
            (0.28 * exp_gain * bass_boost * oled_scale).min(0.48),
        )?;
        brushes.fill_soft_spot(
            dc,
            pill,
            radius,
            pill.x + pill.w * 0.52 - drift * 0.55,
            pill.y + pill.h * 0.90,
            pill.w * (0.44 + 0.06 * m),
            pill.h * 0.66,
            c_left,
            (0.18 * exp_gain * (1.0 + 0.35 * m) * oled_scale).min(0.32),
        )?;
        if reactive && hi > 0.04 {
            brushes.fill_soft_spot(
                dc,
                pill,
                radius,
                pill.x + pill.w * (0.82 - 0.03 * (phase * 0.75).sin()),
                pill.y + pill.h * 0.80,
                pill.w * 0.30,
                pill.h * 0.56,
                c_mid,
                (0.16 * hi * exp_gain * oled_scale).min(0.24),
            )?;
        }
    }
    Ok(())
}

pub(super) fn paint_cursor_spotlight(
    dc: &ID2D1DeviceContext,
    brushes: &mut BrushCache,
    pill: RectF,
    radius: f32,
    cursor_dip: Option<(f32, f32)>,
    hover: f32,
    shell_alpha: f32,
) -> Result<()> {
    if hover <= 0.02 {
        return Ok(());
    }
    let Some((cx, cy)) = cursor_dip else {
        return Ok(());
    };
    let rad = (pill.w.max(pill.h) * 0.30).clamp(50.0, 92.0);
    brushes.fill_soft_spot(
        dc,
        pill,
        radius,
        cx,
        cy,
        rad,
        rad,
        ColorRgba::new(1.0, 1.0, 1.0, 1.0),
        0.065 * hover * shell_alpha.clamp(0.0, 1.0),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_double_rim(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    pill: RectF,
    radius: f32,
    theme: ThemeSpec,
    aura_override: Option<ColorRgba>,
    hover: f32,
    aura_bass: f32,
    aura_high: f32,
    intensity: f32,
    shell_alpha: f32,
) -> Result<()> {
    let sa = shell_alpha.clamp(0.0, 1.0);
    if theme.outer_rim.a > 0.01 {
        let outer = RectF::new(pill.x - 0.5, pill.y - 0.5, pill.w + 1.0, pill.h + 1.0);
        unsafe {
            dc.DrawRoundedRectangle(
                &rounded_rect(outer, radius + 0.5),
                set_color(brush, theme.outer_rim.with_alpha(theme.outer_rim.a * sa)),
                1.0,
                None,
            );
        }
    }
    let base_top = aura_override
        .map(|a| {
            ColorRgba::new(
                a.r * 0.5 + 0.5,
                a.g * 0.5 + 0.5,
                a.b * 0.5 + 0.5,
                1.0,
            )
        })
        .unwrap_or_else(|| theme.border_top.with_alpha(1.0));
    let edge_boost = if aura_override.is_some() {
        (aura_bass * 0.75 + aura_high * 0.25) * intensity * 0.38
    } else {
        0.0
    };
    let rim_opacity = (theme.border_top.a + hover * 0.06 + edge_boost).clamp(0.0, 0.58);
    let bottom_rel = (theme.border_bottom.a / rim_opacity.max(0.01)).clamp(0.0, 1.0);
    let inner = RectF::new(pill.x + 0.5, pill.y + 0.5, pill.w - 1.0, pill.h - 1.0);
    brushes.fill_linear_vertical(
        dc,
        LinearGradSpec {
            slot: LinearSlot::Rim,
            rect: inner,
            radius: (radius - 0.5).max(0.0),
            top: base_top,
            mid: base_top.with_alpha(0.42),
            bottom: theme.border_bottom.with_alpha(bottom_rel),
            opacity: rim_opacity * sa,
            stroke_only: true,
        },
    )
}
