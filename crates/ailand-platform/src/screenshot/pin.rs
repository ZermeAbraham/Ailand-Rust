//! Always-on-top floating Pin image window (`0 MB` when closed).
//! Draggable from anywhere, wheel-zoomable (`40%..250%`), double-click / right-click / Esc closes.

use std::cell::RefCell;
use std::sync::mpsc::Sender;

use ailand_core::{MediaArtwork, ScreenRect};
use ailand_render::{RenderEngine, SharedGraphics};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsWindow, LoadCursorW,
    PostMessageW, RegisterClassExW, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCAPTION, HWND_TOPMOST, IDC_SIZEALL,
    SWP_NOACTIVATE, SWP_NOMOVE, SW_SHOWNOACTIVATE, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::ScreenshotEvent;

const VK_ESCAPE: usize = 0x1B;

struct PinState {
    pin_id: u64,
    parent_hwnd: HWND,
    parent_msg: u32,
    tx: Sender<ScreenshotEvent>,
    scale_dpi: f32,
    zoom: f32,
    base_w: f32,
    base_h: f32,
    art: MediaArtwork,
    render: RenderEngine,
}

impl PinState {
    fn target_dims(&self) -> (f32, f32, i32, i32) {
        let w = (self.base_w * self.zoom).round().max(48.0);
        let h = (self.base_h * self.zoom).round().max(48.0);
        let pw = (w * self.scale_dpi).round() as i32;
        let ph = (h * self.scale_dpi).round() as i32;
        (w, h, pw, ph)
    }

    fn paint_current(&mut self) {
        let (w, h, pw, ph) = self.target_dims();
        let _ = self.render.resize(pw as u32, ph as u32, self.scale_dpi * 96.0);
        let _ = self.render.render_pin_image(Some(&self.art), w, h);
    }
}

pub struct PinImageWindow {
    id: u64,
    hwnd: HWND,
}

impl PinImageWindow {
    pub fn id(&self) -> u64 {
        self.id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        pin_id: u64,
        parent_hwnd: HWND,
        parent_msg: u32,
        tx: Sender<ScreenshotEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        shared_gpu: &SharedGraphics,
        width: u32,
        height: u32,
        pbgra: Vec<u8>,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativePinWin");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(pin_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_SIZEALL).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        // Uniform aspect-preserving clamp into [80..900] × [60..700] DIP.
        let inv_s = 1.0 / scale.max(0.5);
        let raw_w = (width as f32 * inv_s).max(1.0);
        let raw_h = (height as f32 * inv_s).max(1.0);
        let down = (900.0 / raw_w).min(700.0 / raw_h).min(1.0);
        let up = (80.0 / (raw_w * down)).max(60.0 / (raw_h * down)).max(1.0);
        let factor = down * up;
        let base_w = (raw_w * factor).round().max(48.0);
        let base_h = (raw_h * factor).round().max(48.0);
        let pw = (base_w * scale).round() as i32;
        let ph = (base_h * scale).round() as i32;
        let x = screen.left + (screen.width - pw) / 2;
        let y = screen.top + (screen.height - ph) / 2;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand Pin"),
                WS_POPUP,
                x,
                y,
                pw,
                ph,
                None,
                Some(HMENU::default()),
                Some(hinstance.into()),
                None,
            )?
        };
        let render = match RenderEngine::new_shared(
            shared_gpu, hwnd, pw as u32, ph as u32, dpi, ailand_core::ThemeId::OledPure, false,
        ) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let art = MediaArtwork { id: pin_id, width, height, pbgra };
        let mut st = PinState {
            pin_id,
            parent_hwnd,
            parent_msg,
            tx,
            scale_dpi: scale.max(0.5),
            zoom: 1.0,
            base_w,
            base_h,
            art,
            render,
        };
        let _ = st.render.render_pin_image(Some(&st.art), base_w, base_h);
        let raw = Box::into_raw(Box::new(RefCell::new(st)));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(Self { id: pin_id, hwnd })
    }

    pub fn recreate_graphics(&self, shared: &SharedGraphics, theme: ailand_core::ThemeId) {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } as *const RefCell<PinState>;
        if !ptr.is_null() {
            if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                if st.render.recreate_shared(shared, theme).is_ok() {
                    st.paint_current();
                }
            }
        }
    }

    pub fn close(self) {
        drop(self);
    }
}

impl Drop for PinImageWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle WM_DESTROY BEFORE taking `RefCell` borrow.
    if msg == WM_DESTROY {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut RefCell<PinState>;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        if !ptr.is_null() {
            let boxed = unsafe { Box::from_raw(ptr) };
            let st = boxed.borrow();
            let _ = st.tx.send(ScreenshotEvent::PinClosed(st.pin_id));
            unsafe {
                let _ = PostMessageW(Some(st.parent_hwnd), st.parent_msg, WPARAM(0), LPARAM(0));
            }
            drop(st);
            drop(boxed);
        }
        return LRESULT(0);
    }

    enum PostAct {
        None,
        Destroy,
        StartCaptionDrag,
        ResizeAndPaint { pos: Option<(i32, i32)>, pw: i32, ph: i32 },
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<PinState>;
    if !ptr.is_null() {
        let Ok(mut st_guard) = (unsafe { (*ptr).try_borrow_mut() }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let st = &mut *st_guard;
        let (handled, post_act) = match msg {
            WM_DPICHANGED => {
                let new_dpi = ((wparam.0 & 0xFFFF) as f32).max(48.0);
                st.scale_dpi = (new_dpi / 96.0).max(0.5);
                let suggested = (lparam.0 != 0).then(|| unsafe { *(lparam.0 as *const RECT) });
                let (_w, _h, pw, ph) = st.target_dims();
                (true, PostAct::ResizeAndPaint { pos: suggested.map(|r| (r.left, r.top)), pw, ph })
            }
            WM_LBUTTONDOWN => (true, PostAct::StartCaptionDrag),
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                let factor = if delta > 0 { 1.12 } else { 1.0 / 1.12 };
                st.zoom = (st.zoom * factor).clamp(0.4, 2.5);
                let (_w, _h, pw, ph) = st.target_dims();
                (true, PostAct::ResizeAndPaint { pos: None, pw, ph })
            }
            WM_LBUTTONDBLCLK | WM_RBUTTONUP => (true, PostAct::Destroy),
            WM_KEYDOWN if wparam.0 == VK_ESCAPE => (true, PostAct::Destroy),
            _ => (false, PostAct::None),
        };
        drop(st_guard);
        match post_act {
            PostAct::Destroy => unsafe { let _ = DestroyWindow(hwnd); },
            PostAct::StartCaptionDrag => unsafe {
                let _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
            },
            PostAct::ResizeAndPaint { pos, pw, ph } => {
                unsafe {
                    if let Some((x, y)) = pos {
                        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE);
                    } else {
                        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, pw, ph, SWP_NOMOVE | SWP_NOACTIVATE);
                    }
                }
                if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                    st.paint_current();
                }
            }
            PostAct::None => {}
        }
        if handled {
            return LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
