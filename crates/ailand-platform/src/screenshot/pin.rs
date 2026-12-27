//! Always-on-top floating Pin image window (`0 MB` when closed).
//! Draggable from anywhere, wheel-zoomable (`40%..250%`), double-click / right-click / Esc closes.

use ailand_core::{MediaArtwork, ScreenRect};
use ailand_render::{RenderBackend, RenderEngine};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCAPTION, HWND_TOPMOST, IDC_SIZEALL,
    SWP_NOACTIVATE, SWP_NOMOVE, SW_SHOWNOACTIVATE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const VK_ESCAPE: usize = 0x1B;

struct PinState {
    hwnd: HWND,
    scale_dpi: f32,
    zoom: f32,
    base_w: f32,
    base_h: f32,
    art: MediaArtwork,
    render: RenderEngine,
}

impl PinState {
    fn redraw(&mut self) {
        let w = (self.base_w * self.zoom).round().max(48.0);
        let h = (self.base_h * self.zoom).round().max(48.0);
        let pw = (w * self.scale_dpi).round() as i32;
        let ph = (h * self.scale_dpi).round() as i32;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                pw,
                ph,
                SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
        let _ = self.render.resize(pw as u32, ph as u32, self.scale_dpi * 96.0);
        let _ = self.render.render_pin_image(Some(&self.art), w, h);
    }
}

pub struct PinImageWindow {
    hwnd: HWND,
}

impl PinImageWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        width: u32,
        height: u32,
        pbgra: Vec<u8>,
        key: u64,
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

        let base_w = (width as f32 / scale.max(0.5)).clamp(80.0, 900.0);
        let base_h = (height as f32 / scale.max(0.5)).clamp(60.0, 700.0);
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
        let render = match RenderEngine::new(hwnd, pw as u32, ph as u32, dpi, ailand_core::ThemeId::OledPure, backend) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let art = MediaArtwork { id: key, width, height, pbgra };
        let mut st = Box::new(PinState {
            hwnd,
            scale_dpi: scale.max(0.5),
            zoom: 1.0,
            base_w,
            base_h,
            art,
            render,
        });
        let _ = st.render.render_pin_image(Some(&st.art), base_w, base_h);
        let raw = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(Self { hwnd })
    }

    pub fn close(self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PinState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_LBUTTONDOWN => {
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                let factor = if delta > 0 { 1.12 } else { 1.0 / 1.12 };
                st.zoom = (st.zoom * factor).clamp(0.4, 2.5);
                st.redraw();
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                let boxed = unsafe { Box::from_raw(ptr) };
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                drop(boxed);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
