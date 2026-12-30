//! Custom `IGraphicsEffect` chain (`HostBackdrop -> GaussianBlur -> Saturation`) for Liquid Glass.

use std::sync::Mutex;

use windows::core::{implement, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffect_Impl, IGraphicsEffectSource_Impl,
};
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, Compositor,
};
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlurEffect {
    name: Mutex<HSTRING>,
    blur_sigma: f32,
    source: IGraphicsEffectSource,
}

impl GaussianBlurEffect {
    fn new(name: &str, blur_sigma: f32) -> Result<Self> {
        let param = CompositionEffectSourceParameter::Create(&HSTRING::from("source"))?;
        Ok(Self {
            name: Mutex::new(HSTRING::from(name)),
            blur_sigma,
            source: param.cast()?,
        })
    }
}

impl IGraphicsEffectSource_Impl for GaussianBlurEffect_Impl {}

impl IGraphicsEffect_Impl for GaussianBlurEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.lock().unwrap_or_else(|e| e.into_inner()) = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlurEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        let wide = unsafe { name.to_string() }.unwrap_or_default();
        if wide.eq_ignore_ascii_case("BlurAmount") {
            unsafe {
                if !index.is_null() {
                    *index = 0;
                }
                if !mapping.is_null() {
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
            }
            Ok(())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let inspectable = match index {
            // D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION
            0 => PropertyValue::CreateSingle(self.blur_sigma)?,
            // D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION = Balanced (1)
            1 => PropertyValue::CreateUInt32(1)?,
            // D2D1_GAUSSIANBLUR_PROP_BORDER_MODE = Hard (1)
            2 => PropertyValue::CreateUInt32(1)?,
            _ => {
                return Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_INVALIDARG,
                ));
            }
        };
        inspectable.cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct SaturationEffect {
    name: Mutex<HSTRING>,
    saturation: f32,
    source: IGraphicsEffectSource,
}

impl SaturationEffect {
    fn new(name: &str, saturation: f32, source: IGraphicsEffectSource) -> Self {
        Self {
            name: Mutex::new(HSTRING::from(name)),
            saturation,
            source,
        }
    }
}

impl IGraphicsEffectSource_Impl for SaturationEffect_Impl {}

impl IGraphicsEffect_Impl for SaturationEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.lock().unwrap_or_else(|e| e.into_inner()) = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for SaturationEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1Saturation)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        let wide = unsafe { name.to_string() }.unwrap_or_default();
        if wide.eq_ignore_ascii_case("Saturation") {
            unsafe {
                if !index.is_null() {
                    *index = 0;
                }
                if !mapping.is_null() {
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
            }
            Ok(())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(1)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        if index == 0 {
            PropertyValue::CreateSingle(self.saturation)?.cast()
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// Builds a vibrant GPU Liquid Glass brush (`HostBackdrop -> GaussianBlur -> Saturation`),
/// falling back cleanly to GaussianBlur-only or a translucent color brush if unsupported.
pub fn create_backdrop_brush(
    compositor: &Compositor,
    blur_sigma: f32,
    saturation: f32,
) -> Result<(CompositionBrush, &'static str)> {
    if let Ok(brush) = try_create_liquid_glass_brush(compositor, blur_sigma, saturation) {
        return Ok((brush, "HostBackdropLiquidGlass"));
    }
    if let Ok(brush) = try_create_blur_only_brush(compositor, blur_sigma) {
        return Ok((brush, "HostBackdropGaussianBlur"));
    }
    let fallback = compositor.CreateColorBrushWithColor(Color {
        A: 120,
        R: 20,
        G: 26,
        B: 38,
    })?;
    Ok((fallback.cast()?, "FallbackColorBrush"))
}

fn try_create_liquid_glass_brush(
    compositor: &Compositor,
    blur_sigma: f32,
    saturation: f32,
) -> Result<CompositionBrush> {
    let host_backdrop = compositor.CreateHostBackdropBrush()?;
    let blur_source: IGraphicsEffectSource =
        GaussianBlurEffect::new("AilandGlassBlur", blur_sigma)?.into();
    let sat_effect: IGraphicsEffect =
        SaturationEffect::new("AilandGlassSat", saturation, blur_source).into();
    let factory = compositor.CreateEffectFactory(&sat_effect)?;
    let brush = factory.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("source"), &host_backdrop)?;
    brush.cast()
}

fn try_create_blur_only_brush(
    compositor: &Compositor,
    blur_sigma: f32,
) -> Result<CompositionBrush> {
    let host_backdrop = compositor.CreateHostBackdropBrush()?;
    let blur_effect: IGraphicsEffect =
        GaussianBlurEffect::new("AilandGlassBlur", blur_sigma)?.into();
    let factory = compositor.CreateEffectFactory(&blur_effect)?;
    let brush = factory.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("source"), &host_backdrop)?;
    brush.cast()
}
