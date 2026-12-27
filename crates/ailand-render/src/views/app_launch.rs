//! Zero-`PushLayer` Direct2D app launch animation renderer (`Full` spinning orbital ring
//! + initial badge, or crisp `Pulse` ring ripple for everyday apps).

use ailand_core::{AppLaunchKind, ColorRgba, IslandModel, RectF, ThemeSpec};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use super::{draw_text, paint_soft_spot, rounded_rect, set_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_app_launch(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    pill_radius: f32,
    model: &IslandModel,
    theme: ThemeSpec,
    translucent: bool,
    alpha: f32,
) -> Result<()> {
    let Some(launch) = model.app_launch.as_ref() else {
        return Ok(());
    };
    let prog = launch.progress();
    let acc = launch.accent;
    let fade_out = ((1.0 - prog) / 0.18).clamp(0.0, 1.0);
    let a = (alpha * fade_out).clamp(0.0, 1.0);
    if a <= 0.02 {
        return Ok(());
    }

    match launch.kind {
        AppLaunchKind::Full => {
            let glow_x = pill.x + 34.0 + prog * 14.0;
            let _ = paint_soft_spot(
                dc,
                pill,
                pill_radius,
                glow_x,
                pill.center_y(),
                96.0,
                52.0,
                acc,
                (0.32 + 0.14 * (prog * std::f32::consts::PI).sin()) * a,
            );

            let cx = pill.x + 30.0;
            let cy = pill.center_y();
            let ring_r = 16.5;

            // Orbiting segmented spinner (zero PushLayer!)
            let base_angle = prog * std::f32::consts::TAU * 2.2;
            for i in 0..10 {
                let frac = i as f32 / 10.0;
                let ang = base_angle + frac * std::f32::consts::TAU;
                let dot_a = (0.14 + frac * 0.82) * a;
                let dx = cx + ang.cos() * ring_r;
                let dy = cy + ang.sin() * ring_r;
                let dr = 1.05 + frac * 0.85;
                unsafe {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: dx, Y: dy },
                            radiusX: dr,
                            radiusY: dr,
                        },
                        set_color(brush, acc.with_alpha(dot_a)),
                    );
                }
            }

            // Inner rounded badge with app initial
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 11.5,
                        radiusY: 11.5,
                    },
                    set_color(brush, acc.with_alpha(0.28 * a)),
                );
            }
            let initial: String = launch
                .app_name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_ascii_uppercase().to_string())
                .unwrap_or_else(|| "A".into());
            draw_text(
                dc,
                scratch,
                brush,
                ColorRgba::new(1.0, 1.0, 1.0, 0.96 * a),
                false,
                &initial,
                &formats.label,
                RectF::new(cx - 11.0, cy - 11.0, 22.0, 22.0),
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;

            draw_text(
                dc,
                scratch,
                brush,
                theme.text_primary.with_alpha(theme.text_primary.a * a),
                translucent,
                &launch.app_name,
                &formats.toast_title,
                RectF::new(pill.x + 56.0, pill.y + 9.0, pill.w - 76.0, 20.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            draw_text(
                dc,
                scratch,
                brush,
                theme.text_secondary.with_alpha(theme.text_secondary.a * a),
                translucent,
                &launch.subtitle,
                &formats.toast_sub,
                RectF::new(pill.x + 56.0, pill.y + 27.0, pill.w - 76.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;

            // Liquid bottom progress bar
            let bar_w = (pill.w - 52.0) * prog;
            if bar_w > 2.0 {
                unsafe {
                    dc.FillRoundedRectangle(
                        &rounded_rect(RectF::new(pill.x + 26.0, pill.bottom() - 4.2, bar_w, 2.2), 1.1),
                        set_color(brush, acc.with_alpha(0.92 * a)),
                    );
                }
            }
        }
        AppLaunchKind::Pulse => {
            let _ = paint_soft_spot(
                dc,
                pill,
                pill_radius,
                pill.x + 24.0,
                pill.center_y(),
                68.0,
                34.0,
                acc,
                0.28 * a,
            );
            let cx = pill.x + 24.0;
            let cy = pill.center_y();
            let ripple = (prog * 1.4).fract();
            let rr = 5.0 + ripple * 10.0;
            let ra = (1.0 - ripple) * 0.55 * a;
            unsafe {
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: rr,
                        radiusY: rr,
                    },
                    set_color(brush, acc.with_alpha(ra)),
                    1.2,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 5.0,
                        radiusY: 5.0,
                    },
                    set_color(brush, acc.with_alpha(a)),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                theme.text_primary.with_alpha(theme.text_primary.a * a),
                translucent,
                &launch.app_name,
                &formats.toast_title,
                RectF::new(pill.x + 42.0, pill.y + 4.0, pill.w - 58.0, pill.h - 8.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
        }
    }
    Ok(())
}
