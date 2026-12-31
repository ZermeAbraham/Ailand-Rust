//! `Windows.UI.Composition` host owning the desktop target, rounded blur clip
//! (bound via `CompositionPropertySet` + `SpringScalarNaturalMotionAnimation`),
//! and swapchain visual.

use std::cell::RefCell;

use ailand_core::{ClipSpringSpec, RectF};
use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionGeometricClip, CompositionPropertySet,
    CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, ExpressionAnimation,
    SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};
use windows_numerics::Vector2;

use crate::backdrop::create_backdrop_brush;

const PROP_NAMES: [&str; 5] = ["x", "y", "w", "h", "r"];
const EXPR_OFFSET: &str = "Vector2(p.x, p.y)";
const EXPR_SIZE: &str = "Vector2(Max(p.w, 1.0), Max(p.h, 1.0))";
const EXPR_RADIUS: &str = "Vector2(Clamp(p.r, 0.0, Min(Max(p.w, 1.0), Max(p.h, 1.0)) * 0.5), Clamp(p.r, 0.0, Min(Max(p.w, 1.0), Max(p.h, 1.0)) * 0.5))";

thread_local! {
    static THREAD_DISPATCHER: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

pub(crate) fn ensure_thread_dispatcher() -> Result<()> {
    THREAD_DISPATCHER.with(|slot| {
        if slot.borrow().is_some() {
            return Ok(());
        }
        let dq_options = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        let dq = unsafe { CreateDispatcherQueueController(dq_options)? };
        *slot.borrow_mut() = Some(dq);
        Ok(())
    })
}

/// Property set + expression bindings connecting `(x, y, w, h, r)` scalars in physical pixels
/// to `CompositionRoundedRectangleGeometry` so DWM animates the Liquid Glass clip at native VSync.
struct ClipExprBinding {
    props: CompositionPropertySet,
    expr_offset: ExpressionAnimation,
    expr_size: ExpressionAnimation,
    expr_radius: ExpressionAnimation,
}

impl ClipExprBinding {
    fn try_bind(
        compositor: &Compositor,
        geom: &CompositionRoundedRectangleGeometry,
    ) -> Result<Self> {
        let props = compositor.CreatePropertySet()?;
        props.InsertScalar(&HSTRING::from("x"), 0.0)?;
        props.InsertScalar(&HSTRING::from("y"), 0.0)?;
        props.InsertScalar(&HSTRING::from("w"), 1.0)?;
        props.InsertScalar(&HSTRING::from("h"), 1.0)?;
        props.InsertScalar(&HSTRING::from("r"), 0.0)?;

        let p_key = HSTRING::from("p");
        let expr_offset =
            compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(EXPR_OFFSET))?;
        expr_offset.SetReferenceParameter(&p_key, &props)?;

        let expr_size =
            compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(EXPR_SIZE))?;
        expr_size.SetReferenceParameter(&p_key, &props)?;

        let expr_radius =
            compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(EXPR_RADIUS))?;
        expr_radius.SetReferenceParameter(&p_key, &props)?;

        geom.StartAnimation(&HSTRING::from("Offset"), &expr_offset)?;
        geom.StartAnimation(&HSTRING::from("Size"), &expr_size)?;
        geom.StartAnimation(&HSTRING::from("CornerRadius"), &expr_radius)?;

        Ok(Self {
            props,
            expr_offset,
            expr_size,
            expr_radius,
        })
    }

    fn stop_scalar_springs(&self) {
        for name in PROP_NAMES {
            let _ = self.props.StopAnimation(&HSTRING::from(name));
        }
    }

    fn set_scalars(&self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Result<()> {
        self.props.InsertScalar(&HSTRING::from("x"), x)?;
        self.props.InsertScalar(&HSTRING::from("y"), y)?;
        self.props.InsertScalar(&HSTRING::from("w"), w)?;
        self.props.InsertScalar(&HSTRING::from("h"), h)?;
        self.props.InsertScalar(&HSTRING::from("r"), r)?;
        Ok(())
    }

    fn close(&self) {
        self.stop_scalar_springs();
        let _ = self.expr_offset.Close();
        let _ = self.expr_size.Close();
        let _ = self.expr_radius.Close();
        let _ = self.props.Close();
    }
}

pub struct CompositionHost {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    backdrop_visual: Option<SpriteVisual>,
    backdrop_geometry: Option<CompositionRoundedRectangleGeometry>,
    _backdrop_clip: Option<CompositionGeometricClip>,
    clip_binding: Option<ClipExprBinding>,
    content_visual: SpriteVisual,
    current_key: (i32, i32),
    last_visible: Option<bool>,
    last_eco: Option<bool>,
    last_clip: Option<(i32, i32, i32, i32, i32)>,
    last_spring_sig: Option<(i32, i32, i32, i32, i32, i32, i32)>,
    last_surface_size: (i32, i32),
    spring_anim_active: bool,
    composition_spring_launches: u64,
    backdrop_mode: &'static str,
    brush_cache: Vec<((i32, i32), CompositionBrush, &'static str)>,
    eco_brush: Option<CompositionBrush>,
}

fn effect_key(blur_sigma: f32, saturation: f32) -> (i32, i32) {
    ((blur_sigma * 10.0).round() as i32, (saturation * 100.0).round() as i32)
}

/// Converts a logical DIP pill rect + radius into inset physical-pixel clip coordinates.
fn clip_phys_coords(rect_dip: RectF, radius_dip: f32, dpi_scale: f32) -> (f32, f32, f32, f32, f32) {
    let s = dpi_scale.max(0.5);
    // Tight inset aligns the blurred backdrop flush behind our hairline double rim.
    let inset = 0.25;
    let ox = (rect_dip.x + inset) * s;
    let oy = (rect_dip.y + inset) * s;
    let w = (rect_dip.w - inset * 2.0).max(1.0) * s;
    let h = (rect_dip.h - inset * 2.0).max(1.0) * s;
    let r = (radius_dip - inset).clamp(0.0, rect_dip.w.min(rect_dip.h) * 0.5) * s;
    (ox, oy, w, h, r)
}

/// Maps analytical spring parameters to Windows Composition `(period_100ns_ticks, damping_ratio)`.
/// Follows Smooth's convention (`Period = 1 / omega`).
fn period_ticks_and_damping(period_sec: f32, damping_ratio: f32) -> (i64, f32) {
    let p = if period_sec.is_finite() {
        period_sec
    } else {
        0.05
    };
    let ticks = ((p as f64) * 10_000_000.0)
        .round()
        .clamp(10_000.0, 20_000_000.0) as i64;
    let z = if damping_ratio.is_finite() {
        damping_ratio.clamp(0.05, 1.0)
    } else {
        1.0
    };
    (ticks, z)
}

#[allow(clippy::too_many_arguments)]
fn start_scalar_spring(
    compositor: &Compositor,
    props: &CompositionPropertySet,
    prop_name: &str,
    initial: f32,
    initial_vel: f32,
    final_val: f32,
    period_ticks: i64,
    damping_ratio: f32,
) -> Result<()> {
    let anim = compositor.CreateSpringScalarAnimation()?;
    anim.SetPeriod(TimeSpan {
        Duration: period_ticks,
    })?;
    anim.SetDampingRatio(damping_ratio)?;
    let init_ref: IReference<f32> = PropertyValue::CreateSingle(initial)?.cast()?;
    let final_ref: IReference<f32> = PropertyValue::CreateSingle(final_val)?.cast()?;
    anim.SetInitialValue(&init_ref)?;
    anim.SetInitialVelocity(initial_vel)?;
    anim.SetFinalValue(&final_ref)?;
    props.StartAnimation(&HSTRING::from(prop_name), &anim)
}

impl CompositionHost {
    pub fn new_shared(
        compositor: &Compositor,
        hwnd: HWND,
        swap_chain: &IDXGISwapChain1,
        backdrop_params: Option<(f32, f32)>,
    ) -> Result<Self> {
        ensure_thread_dispatcher()?;
        Self::create_inner(compositor, hwnd, swap_chain, backdrop_params)
    }

    fn create_inner(
        compositor: &Compositor,
        hwnd: HWND,
        swap_chain: &IDXGISwapChain1,
        backdrop_params: Option<(f32, f32)>,
    ) -> Result<Self> {
        let compositor = compositor.clone();
        let desktop_interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { desktop_interop.CreateDesktopWindowTarget(hwnd, true)? };

        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let children = root.Children()?;

        let (
            backdrop_visual,
            backdrop_geometry,
            backdrop_clip,
            clip_binding,
            key,
            backdrop_mode,
            brush_cache,
        ) = if let Some((blur_sigma, saturation)) = backdrop_params {
            let bv = compositor.CreateSpriteVisual()?;
            let (brush, mode) = create_backdrop_brush(&compositor, blur_sigma, saturation)?;
            bv.SetBrush(&brush)?;
            let k = effect_key(blur_sigma, saturation);
            let geom = compositor.CreateRoundedRectangleGeometry()?;
            let binding = ClipExprBinding::try_bind(&compositor, &geom).ok();
            let clip = compositor.CreateGeometricClipWithGeometry(&geom)?;
            bv.SetClip(&clip)?;
            children.InsertAtTop(&bv)?;
            (
                Some(bv),
                Some(geom),
                Some(clip),
                binding,
                k,
                mode,
                vec![(k, brush, mode)],
            )
        } else {
            (None, None, None, None, (0, 0), "None", Vec::new())
        };

        // Content visual displaying the premultiplied Direct2D flip-sequential swapchain.
        let content_visual = compositor.CreateSpriteVisual()?;
        let interop: ICompositorInterop = compositor.cast()?;
        let surface = unsafe { interop.CreateCompositionSurfaceForSwapChain(swap_chain)? };
        let surface_brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        content_visual.SetBrush(&surface_brush)?;
        children.InsertAtTop(&content_visual)?;

        Ok(Self {
            compositor,
            _target: target,
            root,
            backdrop_visual,
            backdrop_geometry,
            _backdrop_clip: backdrop_clip,
            clip_binding,
            content_visual,
            current_key: key,
            last_visible: None,
            last_eco: Some(false),
            last_clip: None,
            last_spring_sig: None,
            last_surface_size: (0, 0),
            spring_anim_active: false,
            composition_spring_launches: 0,
            backdrop_mode,
            brush_cache,
            eco_brush: None,
        })
    }

    pub fn backdrop_mode(&self) -> &'static str {
        self.backdrop_mode
    }

    pub fn clip_animation_mode(&self) -> &'static str {
        if self.clip_binding.is_some() {
            "CompositionSpring"
        } else {
            "Direct"
        }
    }

    pub fn composition_spring_launches(&self) -> u64 {
        self.composition_spring_launches
    }

    fn stop_clip_spring(&mut self) {
        if self.spring_anim_active {
            if let Some(ref binding) = self.clip_binding {
                binding.stop_scalar_springs();
            }
            self.spring_anim_active = false;
            self.last_spring_sig = None;
        }
    }

    pub fn resize_surface(&mut self, phys_w: f32, phys_h: f32) -> Result<()> {
        let w = phys_w.max(1.0);
        let h = phys_h.max(1.0);
        let size = Vector2 { X: w, Y: h };
        self.root.SetSize(size)?;
        if let Some(ref bv) = self.backdrop_visual {
            bv.SetSize(size)?;
        }
        self.content_visual.SetSize(size)?;
        let key = (w.round() as i32, h.round() as i32);
        if self.last_surface_size != key {
            self.last_surface_size = key;
            self.last_clip = None;
            self.last_spring_sig = None;
        }
        Ok(())
    }

    /// Updates the rounded GPU backdrop clip directly in physical pixels (`rect * dpi_scale`).
    pub fn update_clip(&mut self, rect_dip: RectF, radius_dip: f32, dpi_scale: f32) -> Result<()> {
        if self.backdrop_geometry.is_none() {
            return Ok(());
        }
        let (ox, oy, w, h, r) = clip_phys_coords(rect_dip, radius_dip, dpi_scale);
        let key = (
            (ox * 10.0).round() as i32,
            (oy * 10.0).round() as i32,
            (w * 10.0).round() as i32,
            (h * 10.0).round() as i32,
            (r * 10.0).round() as i32,
        );
        if !self.spring_anim_active && self.last_clip == Some(key) {
            return Ok(());
        }
        self.stop_clip_spring();
        if let Some(ref binding) = self.clip_binding {
            binding.set_scalars(ox, oy, w, h, r)?;
        } else if let Some(ref geom) = self.backdrop_geometry {
            geom.SetOffset(Vector2 { X: ox, Y: oy })?;
            geom.SetSize(Vector2 { X: w, Y: h })?;
            geom.SetCornerRadius(Vector2 { X: r, Y: r })?;
        }
        self.last_clip = Some(key);
        Ok(())
    }

    /// Animates the backdrop clip `(x, y, w, h, r)` on the compositor thread using
    /// `SpringScalarNaturalMotionAnimation` (`Period = 1 / omega`), deduplicating identical
    /// targets so only a single COM batch is issued per morph or interruption.
    pub fn animate_clip_spring(&mut self, spec: ClipSpringSpec, dpi_scale: f32) -> Result<()> {
        if self.backdrop_geometry.is_none() {
            return Ok(());
        }
        let Some(ref binding) = self.clip_binding else {
            return self.update_clip(spec.current_rect, spec.current_radius, dpi_scale);
        };
        let s = dpi_scale.max(0.5);
        let (x0, y0, w0, h0, r0) = clip_phys_coords(spec.current_rect, spec.current_radius, s);
        let (xt, yt, wt, ht, rt) = clip_phys_coords(spec.target_rect, spec.target_radius, s);
        let (period_ticks, damping_ratio) =
            period_ticks_and_damping(spec.params.period_sec(), spec.params.damping_ratio());
        let sig = (
            (xt * 10.0).round() as i32,
            (yt * 10.0).round() as i32,
            (wt * 10.0).round() as i32,
            (ht * 10.0).round() as i32,
            (rt * 10.0).round() as i32,
            (period_ticks / 100) as i32,
            (damping_ratio * 1000.0).round() as i32,
        );
        if self.spring_anim_active && self.last_spring_sig == Some(sig) {
            return Ok(());
        }

        let props = &binding.props;
        let launched = start_scalar_spring(
            &self.compositor,
            props,
            "x",
            x0,
            spec.vel_x * s,
            xt,
            period_ticks,
            damping_ratio,
        )
        .and_then(|_| {
            start_scalar_spring(
                &self.compositor,
                props,
                "y",
                y0,
                spec.vel_y * s,
                yt,
                period_ticks,
                damping_ratio,
            )
        })
        .and_then(|_| {
            start_scalar_spring(
                &self.compositor,
                props,
                "w",
                w0,
                spec.vel_w * s,
                wt,
                period_ticks,
                damping_ratio,
            )
        })
        .and_then(|_| {
            start_scalar_spring(
                &self.compositor,
                props,
                "h",
                h0,
                spec.vel_h * s,
                ht,
                period_ticks,
                damping_ratio,
            )
        })
        .and_then(|_| {
            start_scalar_spring(
                &self.compositor,
                props,
                "r",
                r0,
                spec.vel_r * s,
                rt,
                period_ticks,
                damping_ratio,
            )
        });

        if launched.is_ok() {
            self.spring_anim_active = true;
            self.last_spring_sig = Some(sig);
            self.last_clip = None;
            self.composition_spring_launches = self.composition_spring_launches.saturating_add(1);
            Ok(())
        } else {
            self.stop_clip_spring();
            self.update_clip(spec.current_rect, spec.current_radius, dpi_scale)
        }
    }

    pub fn close_visuals(&mut self) {
        if let Some(binding) = self.clip_binding.take() {
            if let Some(ref geom) = self.backdrop_geometry {
                let _ = geom.StopAnimation(&HSTRING::from("Offset"));
                let _ = geom.StopAnimation(&HSTRING::from("Size"));
                let _ = geom.StopAnimation(&HSTRING::from("CornerRadius"));
            }
            binding.close();
        }
        if let Some(ref clip) = self._backdrop_clip {
            let _ = clip.Close();
        }
        self._backdrop_clip = None;
        self.spring_anim_active = false;
        self.last_spring_sig = None;
        self.last_visible = None;
        self.last_eco = None;
        self.last_clip = None;
        let _ = self._target.Close();
    }

    pub fn trim_eco_backdrop_cache(&mut self) {
        if self.last_eco == Some(true) {
            self.brush_cache.clear();
            self.brush_cache.shrink_to_fit();
            self.current_key = (-1, -1);
        }
    }

    pub fn set_backdrop_theme(
        &mut self,
        visible: bool,
        eco_mode: bool,
        blur_sigma: f32,
        saturation: f32,
    ) -> Result<()> {
        if self.backdrop_visual.is_none() {
            return Ok(());
        }
        if !visible || eco_mode {
            self.stop_clip_spring();
        }
        let Some(ref bv) = self.backdrop_visual else {
            return Ok(());
        };
        if !visible {
            if self.last_visible != Some(false) {
                bv.SetIsVisible(false)?;
                self.last_visible = Some(false);
            }
            return Ok(());
        }
        if eco_mode {
            if self.eco_brush.is_none() {
                let solid = self.compositor.CreateColorBrushWithColor(Color {
                    A: 242,
                    R: 16,
                    G: 18,
                    B: 24,
                })?;
                self.eco_brush = Some(solid.cast()?);
            }
            if self.last_eco != Some(true) || self.last_visible != Some(true) {
                if let Some(ref eb) = self.eco_brush {
                    bv.SetBrush(eb)?;
                }
                bv.SetIsVisible(true)?;
                self.backdrop_mode = "EcoStaticSolid";
                self.last_eco = Some(true);
                self.last_visible = Some(true);
            }
            return Ok(());
        }
        let was_eco = self.last_eco == Some(true);
        if self.last_visible != Some(true) {
            bv.SetIsVisible(true)?;
            self.last_visible = Some(true);
        }
        let key = effect_key(blur_sigma, saturation);
        if key != self.current_key || was_eco {
            if let Some((_k, cached_brush, mode)) =
                self.brush_cache.iter().find(|(k, _, _)| *k == key)
            {
                bv.SetBrush(cached_brush)?;
                self.backdrop_mode = mode;
            } else {
                let (brush, mode) =
                    create_backdrop_brush(&self.compositor, blur_sigma, saturation)?;
                bv.SetBrush(&brush)?;
                self.brush_cache.push((key, brush, mode));
                self.backdrop_mode = mode;
            }
            self.current_key = key;
        }
        self.last_eco = Some(false);
        Ok(())
    }
}

impl Drop for CompositionHost {
    fn drop(&mut self) {
        self.close_visuals();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ailand_core::{SPRING_COLLAPSE, SPRING_EXPAND};

    #[test]
    fn period_and_damping_match_analytical_spring_presets() {
        let (exp_ticks, exp_zeta) =
            period_ticks_and_damping(SPRING_EXPAND.period_sec(), SPRING_EXPAND.damping_ratio());
        let exp_ms = exp_ticks as f64 / 10_000.0;
        assert!((exp_ms - 51.30).abs() < 0.1, "expected ~51.30 ms, got {exp_ms}");
        assert!((exp_zeta - 0.5386).abs() < 0.002, "expected ~0.5386, got {exp_zeta}");

        let (col_ticks, col_zeta) =
            period_ticks_and_damping(SPRING_COLLAPSE.period_sec(), SPRING_COLLAPSE.damping_ratio());
        let col_ms = col_ticks as f64 / 10_000.0;
        assert!((col_ms - 48.22).abs() < 0.1, "expected ~48.22 ms, got {col_ms}");
        assert!((col_zeta - 0.6751).abs() < 0.002, "expected ~0.6751, got {col_zeta}");

        // Edge clamping keeps WinRT setters strictly within valid bounds.
        let (min_t, min_z) = period_ticks_and_damping(0.0, -5.0);
        assert_eq!(min_t, 10_000);
        assert_eq!(min_z, 0.05);
        let (nan_t, nan_z) = period_ticks_and_damping(f32::NAN, f32::INFINITY);
        assert_eq!(nan_t, 500_000);
        assert_eq!(nan_z, 1.0);
    }

    #[test]
    fn clip_phys_coords_applies_hairline_inset_and_dpi() {
        let r = RectF::new(10.0, 12.0, 200.0, 40.0);
        let (ox, oy, w, h, rad) = clip_phys_coords(r, 20.0, 1.5);
        assert!((ox - 10.25 * 1.5).abs() < 1e-4);
        assert!((oy - 12.25 * 1.5).abs() < 1e-4);
        assert!((w - 199.5 * 1.5).abs() < 1e-4);
        assert!((h - 39.5 * 1.5).abs() < 1e-4);
        assert!((rad - 19.75 * 1.5).abs() < 1e-4);
    }
}
