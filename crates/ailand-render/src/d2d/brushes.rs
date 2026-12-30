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

pub(crate) struct BrushCache {
    sheen: Option<((u32, u32), ID2D1LinearGradientBrush)>,
    rim: Option<((u32, u32), ID2D1LinearGradientBrush)>,
    radials: Vec<(u32, ID2D1RadialGradientBrush)>,
}

impl BrushCache {
    pub fn new() -> Self {
        Self {
            sheen: None,
            rim: None,
            radials: Vec::with_capacity(MAX_RADIAL_SLOTS),
        }
    }

    pub fn clear(&mut self) {
        self.sheen = None;
        self.rim = None;
        self.radials.clear();
    }

    pub fn fill_linear_vertical(
        &mut self,
        dc: &ID2D1DeviceContext,
        slot_is_rim: bool,
        pill: RectF,
        radius: f32,
        top: ColorRgba,
        mid: ColorRgba,
        bottom: ColorRgba,
        stroke_only: bool,
    ) -> Result<()> {
        let key = (quantize_rgba(top), quantize_rgba(bottom));
        let slot = if slot_is_rim { &mut self.rim } else { &mut self.sheen };
        let needs_create = !matches!(slot, Some((k, _)) if *k == key);
        if needs_create {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(top) },
                D2D1_GRADIENT_STOP { position: 0.45, color: to_d2d_color(mid) },
                D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(bottom) },
            ];
            let coll = unsafe {
                ID2D1RenderTarget::CreateGradientStopCollection(
                    dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
                )?
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: pill.center_x(), Y: pill.y },
                endPoint: Vector2 { X: pill.center_x(), Y: pill.bottom() },
            };
            let brush = unsafe { dc.CreateLinearGradientBrush(&props, None, &coll)? };
            *slot = Some((key, brush));
        }
        if let Some((_, brush)) = slot.as_ref() {
            unsafe {
                brush.SetStartPoint(Vector2 { X: pill.center_x(), Y: pill.y });
                brush.SetEndPoint(Vector2 { X: pill.center_x(), Y: pill.bottom() });
                if stroke_only {
                    dc.DrawRoundedRectangle(&rounded_rect(pill, radius), brush, 1.0, None);
                } else {
                    dc.FillRoundedRectangle(&rounded_rect(pill, radius), brush);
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
