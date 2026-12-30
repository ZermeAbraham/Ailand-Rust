//! Zero-`PushLayer` Direct2D app launch animation renderer with 4-phase morph:
//! `Spin` (circle + 360° native exe icon + orbiting arc) -> `Expand` -> `Hold` sweep -> `SmoothOut`.

use ailand_core::{AppLaunchKind, AppLaunchStage, ColorRgba, IslandModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::BrushCache;
use super::{draw_text, rounded_rect, set_color, to_d2d_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
fn draw_rotated_icon_bitmap(
    dc: &ID2D1DeviceContext,
    bmp: &ID2D1Bitmap1,
    cx: f32,
    cy: f32,
    size: f32,
    angle_deg: f32,
    scale: f32,
    opacity: f32,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.01 {
        return;
    }
    let rad = angle_deg.to_radians();
    let (s, c) = rad.sin_cos();
    let sc = scale.max(0.1);
    let m = Matrix3x2 {
        M11: c * sc,
        M12: s * sc,
        M21: -s * sc,
        M22: c * sc,
        M31: cx,
        M32: cy,
    };
    let half = size * 0.5;
    let dst = to_d2d_rect(RectF::new(-half, -half, size, size));
    unsafe {
        dc.SetTransform(&m);
        dc.DrawBitmap(
            bmp,
            Some(&dst),
            op,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
        dc.SetTransform(&Matrix3x2::identity());
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_app_launch(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    icon_bmp: Option<&ID2D1Bitmap1>,
) -> Result<()> {
    let Some(launch) = model.app_launch.as_ref() else {
        return Ok(());
    };
    let f = launch.frame();
    let a = f.launch_opacity.clamp(0.0, 1.0);
    if a <= 0.01 {
        return Ok(());
    }
    let acc = launch.accent;
    let is_full = launch.kind == AppLaunchKind::Full;
    let is_centered = f.stage == AppLaunchStage::Spin || pill.w <= 72.0;

    // Expanding outer pulse ring on entry
    if f.pulse_ring > 0.02 {
        let spread = (1.0 - f.pulse_ring) * 8.0;
        let pr = RectF::new(
            pill.x - spread,
            pill.y - spread * 0.55,
            pill.w + spread * 2.0,
            pill.h + spread * 1.1,
        );
        unsafe {
            dc.DrawRoundedRectangle(
                &rounded_rect(pr, pill_radius + spread * 0.5),
                set_color(brush, acc.with_alpha(0.65 * f.pulse_ring * a)),
                1.6 * f.pulse_ring + 0.5,
                None,
            );
        }
    }

    // Soft radial brand aura inside pill
    let glow_x = if is_centered {
        pill.center_x()
    } else {
        pill.x + 28.0
    };
    let _ = brushes.fill_soft_spot(
        dc,
        pill,
        pill_radius,
        glow_x,
        pill.center_y(),
        (pill.w * (if is_centered { 0.78 } else { 0.52 })).max(38.0),
        (pill.h * 0.95).max(32.0),
        acc,
        (0.38 * f.glow_alpha * a).clamp(0.0, 0.58),
    );

    // Sweeping shimmer bar along bottom in Expand/Hold
    if is_full && matches!(f.stage, AppLaunchStage::Expand | AppLaunchStage::Hold) && pill.w > 120.0 {
        let bar_w = (pill.w - 40.0) * 0.34;
        let bar_x = pill.x + 20.0 + f.sweep_phase.clamp(0.0, 1.0) * (pill.w - 40.0 - bar_w).max(0.0);
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(acc.with_alpha(0.0)) },
            D2D1_GRADIENT_STOP { position: 0.5, color: to_d2d_color(acc.with_alpha(0.88 * a)) },
            D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(acc.with_alpha(0.0)) },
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
                startPoint: Vector2 { X: bar_x, Y: pill.bottom() },
                endPoint: Vector2 { X: bar_x + bar_w, Y: pill.bottom() },
            };
            if let Ok(grad) = unsafe { dc.CreateLinearGradientBrush(&lg, None, &col) } {
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(RectF::new(bar_x, pill.bottom() - 2.8, bar_w, 2.0), 1.0),
                        &grad,
                    );
                }
            }
        }
    }

    // Native app icon (360° spinning in circle -> sliding smoothly to left badge)
    if f.logo_alpha > 0.02 {
        let ico_cx = if is_centered {
            pill.center_x()
        } else {
            pill.x + (if is_full { 26.0 } else { 22.0 })
        };
        let ico_cy = pill.center_y();

        // Orbiting dot arc during Spin phase (zero PushLayer!)
        if f.orbit_alpha > 0.02 {
            let orbit_r = (pill.w.min(pill.h) * 0.5 - 3.6).max(16.0);
            let base_rad = f.orbit_deg.to_radians();
            for i in 0..9 {
                let frac = i as f32 / 8.0;
                let ang = base_rad + frac * 1.9;
                let dot_a = (0.14 + frac * 0.86) * f.orbit_alpha * a;
                unsafe {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: ico_cx + ang.cos() * orbit_r,
                                Y: ico_cy + ang.sin() * orbit_r,
                            },
                            radiusX: 1.0 + frac * 0.9,
                            radiusY: 1.0 + frac * 0.9,
                        },
                        set_color(brush, acc.with_alpha(dot_a)),
                    );
                }
            }
        }

        if !is_centered {
            let br = if is_full { 15.0 } else { 12.5 };
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: ico_cx, Y: ico_cy }, radiusX: br, radiusY: br },
                    set_color(brush, acc.with_alpha(0.20 * a)),
                );
                dc.DrawEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: ico_cx, Y: ico_cy }, radiusX: br, radiusY: br },
                    set_color(brush, acc.with_alpha(0.42 * a)),
                    0.9,
                    None,
                );
            }
        }

        let ico_sz = if is_centered {
            28.0
        } else if is_full {
            21.0
        } else {
            17.0
        };
        if let Some(bmp) = icon_bmp {
            draw_rotated_icon_bitmap(
                dc,
                bmp,
                ico_cx,
                ico_cy,
                ico_sz,
                f.logo_angle_deg,
                f.logo_scale,
                a * f.logo_alpha,
            );
        } else {
            // Crisp initial fallback when an executable has no shell icon
            let initial: String = launch
                .app_name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_ascii_uppercase().to_string())
                .unwrap_or_else(|| "A".into());
            let fallback_r = ico_sz * 0.48 * f.logo_scale;
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: ico_cx, Y: ico_cy },
                        radiusX: fallback_r,
                        radiusY: fallback_r,
                    },
                    set_color(brush, acc.with_alpha(0.32 * a * f.logo_alpha)),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                ColorRgba::new(1.0, 1.0, 1.0, 0.96 * a * f.logo_alpha),
                false,
                &initial,
                &formats.label,
                RectF::new(ico_cx - 13.0, ico_cy - 13.0, 26.0, 26.0),
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }
    }

    // App name + subtitle with horizontal entry slide
    if f.text_alpha > 0.02 && pill.w > 110.0 {
        let tx = pill.x + (if is_full { 50.0 } else { 42.0 }) + f.text_slide_x;
        let tw = (pill.right() - tx - 14.0).max(20.0);
        let ta = a * f.text_alpha;
        if is_full {
            draw_text(
                dc,
                scratch,
                brush,
                theme.text_primary.with_alpha(theme.text_primary.a * ta),
                translucent,
                &launch.app_name,
                &formats.toast_title,
                RectF::new(tx, pill.y + 8.0, tw, 19.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc,
                scratch,
                brush,
                theme.text_secondary.with_alpha(theme.text_secondary.a * ta),
                translucent,
                &launch.subtitle,
                &formats.toast_sub,
                RectF::new(tx, pill.y + 25.0, tw, 17.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        } else {
            draw_text(
                dc,
                scratch,
                brush,
                theme.text_primary.with_alpha(theme.text_primary.a * ta),
                translucent,
                &launch.app_name,
                &formats.toast_title,
                RectF::new(tx, pill.y + 4.0, tw, pill.h - 8.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
    }

    // Subtle tinted specular rim around the morphing capsule
    unsafe {
        dc.DrawRoundedRectangle(
            &rounded_rect(RectF::new(pill.x + 0.5, pill.y + 0.5, pill.w - 1.0, pill.h - 1.0), (pill_radius - 0.5).max(1.0)),
            set_color(brush, acc.with_alpha(0.55 * a)),
            1.1,
            None,
        );
    }
    Ok(())
}
