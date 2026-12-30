//! Reactive OLED top-edge filament and ferrofluid Bézier pinch-off transition (`IslandState::Peek`).
//! Zero `dc.PushLayer` calls; settles to 0 FPS when idle without active audio.

use ailand_core::{
    ColorRgba, FerroPhase, IslandModel, RectF, AILAND_REACTIVE_CONFIG, FERRO_BREAK_DIST,
    FERRO_MAG_DIST,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
};

use crate::d2d::{BrushCache, FilamentBrushSpec};
use crate::draw::set_color;
use super::peek_geom::{build_droplet, build_filament_curve, build_hourglass_neck, build_retract_neck};
use super::to_d2d_rect;

fn rgb_arr(c: [f32; 3], a: f32) -> ColorRgba {
    ColorRgba::new(c[0], c[1], c[2], a)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_oled_filament_and_ferrofluid(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    round_stroke: &ID2D1StrokeStyle,
    pill: RectF,
    model: &IslandModel,
) {
    let cfg = AILAND_REACTIVE_CONFIG;
    let cx_fil = model.stage_w_dip * 0.5 + model.ferro.offset_x.value;
    let cx_bot = pill.center_x();
    let droop = model.ferro.droop.value.max(0.0);
    let rem = model.ferro.remnant.value.max(0.0);
    let fil_vis = model.ferro.fil_vis.value.max(0.0);
    let playing = model.media.has_media && model.media.is_playing && model.settings.audio_reactive_waves;

    let (beat_pulse, aurora_shift) = if playing {
        let bp = ((model.aura_bass * 0.72 + model.aura_mid * 0.28) * cfg.music_reactivity).clamp(0.0, 1.35);
        let ash = (model.aura_phase * 0.9).sin() * 12.0 * cfg.music_reactivity.min(1.2);
        (bp, ash)
    } else {
        (0.0, 0.0)
    };

    let c1 = rgb_arr(model.ferro.color_c1, 1.0);
    let c2 = rgb_arr(model.ferro.color_c2, 1.0);
    let core = rgb_arr(model.ferro.color_core, 1.0);

    let reactive_hw = (54.0 * (1.0 + (beat_pulse - 0.25) * 0.20) - droop * 1.2).max(20.0);
    let glow_rx = (reactive_hw * 1.32).max(24.0);
    let glow_ry = ((15.0 + beat_pulse * 9.0 + droop * 0.8) * cfg.filament_brightness).max(6.0);
    let glow_op = ((0.44 + beat_pulse * 0.36) * cfg.filament_brightness * fil_vis.min(1.0)).clamp(0.0, 0.85);
    let core_op = ((0.86 + beat_pulse * 0.14) * cfg.filament_brightness * fil_vis.min(1.1)).clamp(0.0, 1.0);

    // Layer A: Downward ambient OLED glow (clipped cleanly to y >= 0 stage)
    if glow_op > 0.02 {
        let clip_r = RectF::new(0.0, 0.0, model.stage_w_dip, model.stage_h_dip);
        let _ = brushes.fill_soft_spot(
            dc, clip_r, 0.0, cx_fil, 1.5 + droop * 0.4, glow_rx, glow_ry, c1, glow_op * 0.48,
        );
        let _ = brushes.fill_soft_spot(
            dc, clip_r, 0.0, cx_fil, 1.0 + droop * 0.35, glow_rx * 0.68, glow_ry * 0.72, c2, glow_op * 0.58,
        );
    }

    // Layer C: Dynamic Ferrofluid liquid neck during drop or retract
    let break_dist = FERRO_BREAK_DIST;
    let mag_dist = FERRO_MAG_DIST;
    let mut neck_drawn = false;

    if model.ferro.phase == FerroPhase::Dropping
        && model.ferro.neck_attached
        && pill.y > 0.5
        && pill.y < break_dist
    {
        if let Some(fill_geom) = build_hourglass_neck(factory, cx_fil, cx_bot, pill.y, pill.w, break_dist, true) {
            unsafe {
                dc.FillGeometry(&fill_geom, set_color(brush, ColorRgba::from_hex(0x0B0C11, 0.96)), None);
            }
            neck_drawn = true;
        }
        if let Some(rim_geom) = build_hourglass_neck(factory, cx_fil, cx_bot, pill.y, pill.w, break_dist, false) {
            if let Ok(fg) = brushes.get_or_create_filament_brush(
                dc,
                FilamentBrushSpec {
                    x0: cx_fil - reactive_hw, x1: cx_fil + reactive_hw, y: 1.5,
                    c1, core, c2, shift_pct: aurora_shift, opacity: 0.72,
                },
            ) {
                unsafe { dc.DrawGeometry(&rim_geom, fg, 1.15, Some(round_stroke)); }
            }
        }
    } else if model.ferro.phase == FerroPhase::Retracting && pill.y > 0.2 && pill.y < mag_dist {
        if let Some(fill_geom) = build_retract_neck(factory, cx_fil, cx_bot, pill.y, pill.w, mag_dist, true) {
            unsafe {
                dc.FillGeometry(&fill_geom, set_color(brush, ColorRgba::from_hex(0x0B0C11, 0.96)), None);
            }
            neck_drawn = true;
        }
        if let Some(rim_geom) = build_retract_neck(factory, cx_fil, cx_bot, pill.y, pill.w, mag_dist, false) {
            if let Ok(fg) = brushes.get_or_create_filament_brush(
                dc,
                FilamentBrushSpec {
                    x0: cx_fil - reactive_hw, x1: cx_fil + reactive_hw, y: 1.5,
                    c1, core, c2, shift_pct: aurora_shift, opacity: 0.68,
                },
            ) {
                unsafe { dc.DrawGeometry(&rim_geom, fg, 1.1, Some(round_stroke)); }
            }
        }
    }

    // Layer B: Bezel tension droplet or post-pinch-off elastic remnant
    let bulge = droop.max(rem);
    if bulge > 0.25 && !neck_drawn {
        let b_hw = if droop > rem { 38.0 } else { 24.0 };
        if let Some(d_geom) = build_droplet(factory, cx_fil, b_hw, bulge) {
            unsafe {
                dc.FillGeometry(&d_geom, set_color(brush, ColorRgba::from_hex(0x0C0D12, 0.96)), None);
            }
            if let Ok(fg) = brushes.get_or_create_filament_brush(
                dc,
                FilamentBrushSpec {
                    x0: cx_fil - reactive_hw, x1: cx_fil + reactive_hw, y: 1.5,
                    c1, core, c2, shift_pct: aurora_shift, opacity: 0.80,
                },
            ) {
                unsafe { dc.DrawGeometry(&d_geom, fg, 1.2, Some(round_stroke)); }
            }
        }
    }

    // Layer D: Luminous OLED core filament (soft bloom pass + crisp core pass)
    if core_op > 0.02 {
        if let Some(fil_geom) = build_filament_curve(factory, cx_fil, reactive_hw, droop) {
            let clip_r = RectF::new(0.0, 0.0, model.stage_w_dip, model.stage_h_dip);
            unsafe { dc.PushAxisAlignedClip(&to_d2d_rect(clip_r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
            if let Ok(bloom_b) = brushes.get_or_create_filament_brush(
                dc,
                FilamentBrushSpec {
                    x0: cx_fil - reactive_hw, x1: cx_fil + reactive_hw, y: 1.5,
                    c1, core, c2, shift_pct: aurora_shift, opacity: core_op * 0.30,
                },
            ) {
                unsafe { dc.DrawGeometry(&fil_geom, bloom_b, 6.4, Some(round_stroke)); }
            }
            if let Ok(core_b) = brushes.get_or_create_filament_brush(
                dc,
                FilamentBrushSpec {
                    x0: cx_fil - reactive_hw, x1: cx_fil + reactive_hw, y: 1.5,
                    c1, core, c2, shift_pct: aurora_shift, opacity: core_op,
                },
            ) {
                unsafe { dc.DrawGeometry(&fil_geom, core_b, 2.8, Some(round_stroke)); }
            }
            unsafe { dc.PopAxisAlignedClip(); }
        }
    }

    if (model.express_timer.is_some() || model.live_activity.is_some()) && fil_vis > 0.05 {
        super::live_badge::paint_peek_live_dot(
            dc,
            brush,
            cx_fil - reactive_hw - 9.0,
            2.8,
            model.express_timer.is_some(),
            fil_vis.min(1.0),
        );
    }

    if model.privacy.is_any_active() && fil_vis > 0.05 {
        super::privacy::paint_peek_privacy_dot(
            dc,
            brush,
            cx_fil + reactive_hw + 12.0,
            4.5,
            &model.privacy,
            fil_vis.min(1.0),
        );
    }
}
