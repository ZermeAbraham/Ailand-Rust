//! Custom `IGraphicsEffect` wrapping `CLSID_D2D1GaussianBlur` for Windows.UI.Composition.

use std::sync::Mutex;

use windows::core::{implement, Interface, Ref, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffect_Impl, IGraphicsEffectSource_Impl,
};
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, Compositor,
};
use windows::Win32::Graphics::Direct2D::CLSID_D2D1GaussianBlur;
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
        Ok(self.name.lock().unwrap().clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.lock().unwrap() = name.clone();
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

// Keep unused Ref import out of warnings by verifying we don't need it.
#[allow(dead_code)]
type _CheckRef<'a, T> = Ref<'a, T>;

/// Attempts to build a GPU `HostBackdropBrush` wrapped in a Direct2D Gaussian Blur.
/// Falls back gracefully to a translucent solid brush if DWM backdrop blur is unavailable.
pub fn create_backdrop_brush(compositor: &Compositor, blur_sigma: f32) -> Result<(CompositionBrush, &'static str)> {
    match try_create_host_backdrop_blur(compositor, blur_sigma) {
        Ok(brush) => Ok((brush, "HostBackdropGaussianBlur")),
        Err(_) => {
            let fallback = compositor.CreateColorBrushWithColor(Color {
                A: 170,
                R: 16,
                G: 20,
                B: 30,
            })?;
            Ok((fallback.cast()?, "FallbackColorBrush"))
        }
    }
}

fn try_create_host_backdrop_blur(compositor: &Compositor, blur_sigma: f32) -> Result<CompositionBrush> {
    let host_backdrop = compositor.CreateHostBackdropBrush()?;
    let effect_impl = GaussianBlurEffect::new("AilandGlassBlur", blur_sigma)?;
    let effect: IGraphicsEffect = effect_impl.into();
    let factory = compositor.CreateEffectFactory(&effect)?;
    let brush = factory.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("source"), &host_backdrop)?;
    brush.cast()
}
