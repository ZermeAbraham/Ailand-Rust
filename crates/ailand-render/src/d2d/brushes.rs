//! Cached Direct2D linear/radial gradient brushes and bitmap brushes.
//! Eliminates per-frame COM resource allocations under WARP with zero `dc.PushLayer` calls.

use ailand_core::{ColorRgba, RectF};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1BitmapBrush, ID2D1DeviceContext, ID2D1LinearGradientBrush,
    ID2D1RadialGradientBrush, ID2D1RenderTarget, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BRUSH_PROPERTIES, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::draw::{rounded_rect, to_d2d_color};

const MAX_RADIAL_SLOTS: usize = 6;

#[inline]
fn quantize_rgba(c: ColorRgba) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 24) | (g << 16) | (b << 8) | a
}

pub(crate) struct LinearGradSpec {
    pub slot: LinearSlot,
    pub rect: RectF,
    pub radius: f32,
    pub top: ColorRgba,
    pub mid: ColorRgba,
    pub bottom: ColorRgba,
    pub opacity: f32,
    pub stroke_only: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum LinearSlot {
    Sheen = 0,
    Veil = 1,
    Rim = 2,
}

type LinearKey = (u32, u32, u32);
type FilamentKey = (u32, u32, u32, i32);

#[derive(Clone, Copy)]
pub(crate) struct FilamentBrushSpec {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub c1: ColorRgba,
    pub core: ColorRgba,
    pub c2: ColorRgba,
    pub shift_pct: f32,
    pub opacity: f32,
}

#[inline]
fn mix_white(c: ColorRgba, t: f32, alpha: f32) -> ColorRgba {
    let k = t.clamp(0.0, 1.0);
    ColorRgba::new(
        c.r + (1.0 - c.r) * k,
        c.g + (1.0 - c.g) * k,
        c.b + (1.0 - c.b) * k,
        alpha,
    )
}

#[derive(Clone, Copy)]
struct HorizSpan {
    x0: f32,
    x1: f32,
    y: f32,
    opacity: f32,
}

fn get_or_create_horiz_brush<'a>(
    slot: &'a mut Option<(u32, ID2D1LinearGradientBrush)>,
    dc: &ID2D1DeviceContext,
    key: u32,
    stops: &[D2D1_GRADIENT_STOP],
    span: HorizSpan,
) -> Result<&'a ID2D1LinearGradientBrush> {
    let end_x = span.x1.max(span.x0 + 1.0);
    if !matches!(slot, Some((k, _)) if *k == key) {
        let coll = unsafe {
            ID2D1RenderTarget::CreateGradientStopCollection(
                dc, stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
            )?
        };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { X: span.x0, Y: span.y },
            endPoint: Vector2 { X: end_x, Y: span.y },
        };
        let brush = unsafe { dc.CreateLinearGradientBrush(&props, None, &coll)? };
        *slot = Some((key, brush));
    }
    let (_, brush) = slot.as_ref().unwrap();
    unsafe {
        brush.SetStartPoint(Vector2 { X: span.x0, Y: span.y });
        brush.SetEndPoint(Vector2 { X: end_x, Y: span.y });
        brush.SetOpacity(span.opacity.clamp(0.0, 1.0));
    }
    Ok(brush)
}

pub(crate) struct BrushCache {
    linears: [Option<(LinearKey, ID2D1LinearGradientBrush)>; 3],
    filament: Option<(FilamentKey, ID2D1LinearGradientBrush)>,
    coloros_fill: Option<(u32, ID2D1LinearGradientBrush)>,
    coloros_glow: Option<(u32, ID2D1RadialGradientBrush)>,
    lyric_sweep: Option<(u32, ID2D1LinearGradientBrush)>,
    radials: Vec<(u32, ID2D1RadialGradientBrush)>,
}

impl BrushCache {
    pub fn new() -> Self {
        Self {
            linears: [None, None, None],
            filament: None,
            coloros_fill: None,
            coloros_glow: None,
            lyric_sweep: None,
            radials: Vec::with_capacity(MAX_RADIAL_SLOTS),
        }
    }

    pub fn clear(&mut self) {
        self.linears = [None, None, None];
        self.filament = None;
        self.coloros_fill = None;
        self.coloros_glow = None;
        self.lyric_sweep = None;
        self.radials.clear();
    }

    /// Cached 4-stop ColorOS active pill gradient (pastel accent -> pure white tip).
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_create_coloros_fill_brush(
        &mut self,
        dc: &ID2D1DeviceContext,
        accent_rgb: (f32, f32, f32),
        x0: f32,
        x1: f32,
        cy: f32,
        opacity: f32,
    ) -> Result<&ID2D1LinearGradientBrush> {
        let (r, g, b) = accent_rgb;
        let key = quantize_rgba(ColorRgba::new(r, g, b, 1.0));
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.00, color: to_d2d_color(ColorRgba::new(r, g, b, 0.90)) },
            D2D1_GRADIENT_STOP {
                position: 0.68,
                color: to_d2d_color(ColorRgba::new(
                    r + (1.0 - r) * 0.35,
                    g + (1.0 - g) * 0.35,
                    b + (1.0 - b) * 0.35,
                    0.98,
                )),
            },
            D2D1_GRADIENT_STOP { position: 0.91, color: to_d2d_color(ColorRgba::new(0.96, 0.98, 1.0, 1.0)) },
            D2D1_GRADIENT_STOP { position: 1.00, color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 1.0)) },
        ];
        get_or_create_horiz_brush(&mut self.coloros_fill, dc, key, &stops, HorizSpan { x0, x1, y: cy, opacity })
    }

    /// Cached 6-stop Gaussian asymmetric radial mist brush (0 banding, same RGB at alpha 0.0).
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_create_coloros_glow_brush(
        &mut self,
        dc: &ID2D1DeviceContext,
        accent_rgb: (f32, f32, f32),
        center: Vector2,
        rx: f32,
        ry: f32,
        origin_offset: Vector2,
        opacity: f32,
    ) -> Result<&ID2D1RadialGradientBrush> {
        let (r, g, b) = accent_rgb;
        let key = quantize_rgba(ColorRgba::new(r, g, b, 1.0));
        if !matches!(&self.coloros_glow, Some((k, _)) if *k == key) {
            let (gr, gg, gb) = (
                r + (1.0 - r) * 0.45,
                g + (1.0 - g) * 0.45,
                b + (1.0 - b) * 0.45,
            );
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.00, color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.44)) },
                D2D1_GRADIENT_STOP { position: 0.22, color: to_d2d_color(ColorRgba::new(gr, gg, gb, 0.30)) },
                D2D1_GRADIENT_STOP { position: 0.45, color: to_d2d_color(ColorRgba::new(gr, gg, gb, 0.15)) },
                D2D1_GRADIENT_STOP { position: 0.68, color: to_d2d_color(ColorRgba::new(gr, gg, gb, 0.05)) },
                D2D1_GRADIENT_STOP { position: 0.86, color: to_d2d_color(ColorRgba::new(gr, gg, gb, 0.012)) },
                D2D1_GRADIENT_STOP { position: 1.00, color: to_d2d_color(ColorRgba::new(gr, gg, gb, 0.0)) },
            ];
            let coll = unsafe {
                ID2D1RenderTarget::CreateGradientStopCollection(
                    dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
                )?
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center,
                gradientOriginOffset: origin_offset,
                radiusX: rx.max(1.0),
                radiusY: ry.max(1.0),
            };
            let brush = unsafe { dc.CreateRadialGradientBrush(&props, None, &coll)? };
            self.coloros_glow = Some((key, brush));
        }
        let (_, brush) = self.coloros_glow.as_ref().unwrap();
        unsafe {
            brush.SetCenter(center);
            brush.SetRadiusX(rx.max(1.0));
            brush.SetRadiusY(ry.max(1.0));
            brush.SetGradientOriginOffset(origin_offset);
            brush.SetOpacity(opacity.clamp(0.0, 1.0));
        }
        Ok(brush)
    }

    /// Cached 4-stop horizontal word-sweep brush for Aeri-style karaoke lyric illumination.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_create_lyric_sweep_brush(
        &mut self,
        dc: &ID2D1DeviceContext,
        accent: ColorRgba,
        x0: f32,
        x1: f32,
        y: f32,
        opacity: f32,
    ) -> Result<&ID2D1LinearGradientBrush> {
        let key = quantize_rgba(accent.with_alpha(1.0));
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.00, color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.99)) },
            D2D1_GRADIENT_STOP { position: 0.42, color: to_d2d_color(mix_white(accent, 0.78, 1.0)) },
            D2D1_GRADIENT_STOP { position: 0.78, color: to_d2d_color(ColorRgba::new(0.92, 0.94, 1.0, 0.56)) },
            D2D1_GRADIENT_STOP { position: 1.00, color: to_d2d_color(ColorRgba::new(0.86, 0.89, 0.96, 0.36)) },
        ];
        get_or_create_horiz_brush(&mut self.lyric_sweep, dc, key, &stops, HorizSpan { x0, x1, y, opacity })
    }

    /// Cached 5-stop horizontal aurora gradient for the OLED filament & ferrofluid neck rims.
    pub fn get_or_create_filament_brush(
        &mut self,
        dc: &ID2D1DeviceContext,
        spec: FilamentBrushSpec,
    ) -> Result<&ID2D1LinearGradientBrush> {
        let shift_i = (spec.shift_pct * 2.0).round() as i32;
        let key = (
            quantize_rgba(spec.c1.with_alpha(1.0)),
            quantize_rgba(spec.core.with_alpha(1.0)),
            quantize_rgba(spec.c2.with_alpha(1.0)),
            shift_i,
        );
        let needs_create = !matches!(&self.filament, Some((k, _)) if *k == key);
        if needs_create {
            let s = shift_i as f32 * 0.005;
            let p1 = (0.22 + s * 0.45).clamp(0.05, 0.42);
            let p2 = (0.50 + s * 0.85).clamp(p1 + 0.06, 0.72);
            let p3 = (0.78 + s * 0.45).clamp(p2 + 0.06, 0.95);
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(spec.c1.with_alpha(0.0)) },
                D2D1_GRADIENT_STOP { position: p1, color: to_d2d_color(spec.c1.with_alpha(0.85)) },
                D2D1_GRADIENT_STOP { position: p2, color: to_d2d_color(spec.core.with_alpha(1.0)) },
                D2D1_GRADIENT_STOP { position: p3, color: to_d2d_color(spec.c2.with_alpha(0.85)) },
                D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(spec.c2.with_alpha(0.0)) },
            ];
            let coll = unsafe {
                ID2D1RenderTarget::CreateGradientStopCollection(
                    dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
                )?
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: spec.x0, Y: spec.y },
                endPoint: Vector2 { X: spec.x1, Y: spec.y },
            };
            let brush = unsafe { dc.CreateLinearGradientBrush(&props, None, &coll)? };
            self.filament = Some((key, brush));
        }
        let (_, brush) = self.filament.as_ref().unwrap();
        unsafe {
            brush.SetStartPoint(Vector2 { X: spec.x0, Y: spec.y });
            brush.SetEndPoint(Vector2 { X: spec.x1, Y: spec.y });
            brush.SetOpacity(spec.opacity.clamp(0.0, 1.0));
        }
        Ok(brush)
    }

    pub fn fill_linear_vertical(
        &mut self,
        dc: &ID2D1DeviceContext,
        spec: LinearGradSpec,
    ) -> Result<()> {
        let opacity = spec.opacity.clamp(0.0, 1.0);
        if opacity <= 0.002 {
            return Ok(());
        }
        let key = (
            quantize_rgba(spec.top),
            quantize_rgba(spec.mid),
            quantize_rgba(spec.bottom),
        );
        let slot = &mut self.linears[spec.slot as usize];
        let needs_create = !matches!(slot, Some((k, _)) if *k == key);
        if needs_create {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(spec.top) },
                D2D1_GRADIENT_STOP { position: 0.45, color: to_d2d_color(spec.mid) },
                D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(spec.bottom) },
            ];
            let coll = unsafe {
                ID2D1RenderTarget::CreateGradientStopCollection(
                    dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
                )?
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: spec.rect.center_x(), Y: spec.rect.y },
                endPoint: Vector2 { X: spec.rect.center_x(), Y: spec.rect.bottom() },
            };
            let brush = unsafe { dc.CreateLinearGradientBrush(&props, None, &coll)? };
            *slot = Some((key, brush));
        }
        if let Some((_, brush)) = slot.as_ref() {
            unsafe {
                brush.SetStartPoint(Vector2 { X: spec.rect.center_x(), Y: spec.rect.y });
                brush.SetEndPoint(Vector2 { X: spec.rect.center_x(), Y: spec.rect.bottom() });
                brush.SetOpacity(opacity);
                if spec.stroke_only {
                    dc.DrawRoundedRectangle(&rounded_rect(spec.rect, spec.radius), brush, 1.0, None);
                } else {
                    dc.FillRoundedRectangle(&rounded_rect(spec.rect, spec.radius), brush);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_soft_spot(
        &mut self,
        dc: &ID2D1DeviceContext,
        pill: RectF,
        radius: f32,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        color: ColorRgba,
        peak_alpha: f32,
    ) -> Result<()> {
        let peak = peak_alpha.clamp(0.0, 0.85);
        if peak <= 0.004 || rx <= 1.0 || ry <= 1.0 {
            return Ok(());
        }
        // Quantize RGB only and modulate peak opacity via `SetOpacity` for high cache hit rate!
        let rgb_key = quantize_rgba(color.with_alpha(1.0));
        let pos = self.radials.iter().position(|(k, _)| *k == rgb_key);
        let idx = if let Some(i) = pos {
            let entry = self.radials.remove(i);
            self.radials.push(entry);
            self.radials.len() - 1
        } else {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(color.with_alpha(1.0)) },
                D2D1_GRADIENT_STOP { position: 0.36, color: to_d2d_color(color.with_alpha(0.56)) },
                D2D1_GRADIENT_STOP { position: 0.72, color: to_d2d_color(color.with_alpha(0.16)) },
                D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(color.with_alpha(0.0)) },
            ];
            let coll = unsafe {
                ID2D1RenderTarget::CreateGradientStopCollection(
                    dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
                )?
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            let bprops = D2D1_BRUSH_PROPERTIES { opacity: peak, transform: Matrix3x2::identity() };
            let brush = unsafe { dc.CreateRadialGradientBrush(&props, Some(&bprops), &coll)? };
            if self.radials.len() >= MAX_RADIAL_SLOTS {
                self.radials.remove(0);
            }
            self.radials.push((rgb_key, brush));
            self.radials.len() - 1
        };

        let (_, brush) = &self.radials[idx];
        unsafe {
            brush.SetCenter(Vector2 { X: cx, Y: cy });
            brush.SetRadiusX(rx);
            brush.SetRadiusY(ry);
            brush.SetOpacity(peak);
            dc.FillRoundedRectangle(&rounded_rect(pill, radius), brush);
        }
        Ok(())
    }
}

pub(crate) fn create_bitmap_brush(
    dc: &ID2D1DeviceContext,
    bmp: &ID2D1Bitmap1,
) -> Option<ID2D1BitmapBrush> {
    let base: ID2D1Bitmap = bmp.cast().ok()?;
    let bb_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    let b_props = D2D1_BRUSH_PROPERTIES {
        opacity: 1.0,
        transform: Matrix3x2::identity(),
    };
    unsafe {
        dc.CreateBitmapBrush(&base, Some(&bb_props), Some(&b_props))
            .ok()
            .and_then(|b| b.cast().ok())
    }
}
