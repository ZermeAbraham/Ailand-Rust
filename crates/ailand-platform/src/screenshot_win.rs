//! Lazy full-screen GDI screenshot capture + lightweight annotation overlay + WinRT OCR.
//! Freed completely on close (0 MB idle).

use std::mem::size_of;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

use ailand_core::{MediaArtwork, RectF, ScreenRect};
use ailand_productivity::encode_bgra_to_png;
use ailand_render::{
    hit_test_screenshot_toolbar, RenderBackend, RenderEngine, ScreenshotViewState, ShotAction,
    ShotAnnotation, ShotTool,
};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, IDC_CROSS, SW_SHOW, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::services::recognize_pbgra_ocr;
use crate::telemetry::local_time_hhmm;

const VK_ESCAPE: usize = 0x1B;

pub enum ScreenshotEvent {
    Closed,
    OcrReady(std::result::Result<String, String>),
    SavePng { png: Vec<u8>, path: PathBuf },
    SendToShelf(Vec<u8>),
    CopyPng(Vec<u8>),
}

struct ShotState {
    hwnd: HWND,
    parent_hwnd: HWND,
    parent_msg: u32,
    tx: Sender<ScreenshotEvent>,
    scale: f32,
    width_dip: f32,
    height_dip: f32,
    render: RenderEngine,
    bg_art: MediaArtwork,
    selection: Option<RectF>,
    tool: ShotTool,
    annotations: Vec<ShotAnnotation>,
    active_ann: Option<ShotAnnotation>,
    dragging_sel: Option<(f32, f32)>,
}

impl ShotState {
    fn paint(&mut self) {
        let st = ScreenshotViewState {
            width_dip: self.width_dip,
            height_dip: self.height_dip,
            selection: self.selection,
            tool: self.tool,
            annotations: &self.annotations,
            active_ann: self.active_ann,
        };
        let _ = self.render.render_screenshot(Some(&self.bg_art), &st, false);
    }

    fn crop_pbgra(&self) -> Option<(u32, u32, Vec<u8>)> {
        let sel = self.selection?;
        let x0 = ((sel.x * self.scale).round() as i32).clamp(0, self.bg_art.width as i32 - 1) as u32;
        let y0 = ((sel.y * self.scale).round() as i32).clamp(0, self.bg_art.height as i32 - 1) as u32;
        let x1 = ((sel.right() * self.scale).round() as i32).clamp(x0 as i32 + 1, self.bg_art.width as i32) as u32;
        let y1 = ((sel.bottom() * self.scale).round() as i32).clamp(y0 as i32 + 1, self.bg_art.height as i32) as u32;
        let cw = x1 - x0;
        let ch = y1 - y0;
        let mut out = vec![0u8; (cw * ch * 4) as usize];
        let src_stride = self.bg_art.width as usize * 4;
        let dst_stride = cw as usize * 4;
        for row in 0..ch as usize {
            let s_off = (y0 as usize + row) * src_stride + x0 as usize * 4;
            let d_off = row * dst_stride;
            out[d_off..d_off + dst_stride].copy_from_slice(&self.bg_art.pbgra[s_off..s_off + dst_stride]);
        }
        Some((cw, ch, out))
    }

    fn emit(&self, ev: ScreenshotEvent) {
        let _ = self.tx.send(ev);
        unsafe { let _ = PostMessageW(Some(self.parent_hwnd), self.parent_msg, WPARAM(0), LPARAM(0)); }
    }

    fn close_self(&self) {
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

fn capture_screen_pbgra(screen: ScreenRect) -> Option<MediaArtwork> {
    let w = screen.width.max(1);
    let h = screen.height.max(1);
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return None;
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.is_invalid() {
            ReleaseDC(None, hdc_screen);
            return None;
        }
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(hdc_mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return None;
        };
        let old = SelectObject(hdc_mem, hbmp.into());
        let ok = BitBlt(hdc_mem, 0, 0, w, h, Some(hdc_screen), screen.left, screen.top, SRCCOPY).is_ok();
        let out = if ok && !bits.is_null() {
            let len = (w as usize) * (h as usize) * 4;
            let mut pbgra = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
            for px in pbgra.as_chunks_mut::<4>().0.iter_mut() {
                px[3] = 255;
            }
            Some(MediaArtwork {
                id: 777_001,
                width: w as u32,
                height: h as u32,
                pbgra,
            })
        } else {
            None
        };
        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);
        out
    }
}

pub struct ScreenshotWindow {
    hwnd: HWND,
}

impl ScreenshotWindow {
    pub fn open(
        parent_hwnd: HWND,
        parent_msg: u32,
        tx: Sender<ScreenshotEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
    ) -> Result<Self> {
        let Some(bg_art) = capture_screen_pbgra(screen) else {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        };
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandScreenshotOverlay");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(shot_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_CROSS).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand Captura"),
                WS_POPUP,
                screen.left,
                screen.top,
                screen.width,
                screen.height,
                None,
                Some(HMENU::default()),
                Some(hinstance.into()),
                None,
            )?
        };
        let render = RenderEngine::new(
            hwnd,
            screen.width as u32,
            screen.height as u32,
            dpi,
            ailand_core::ThemeId::OledPure,
            backend,
        )?;
        let mut st = Box::new(ShotState {
            hwnd,
            parent_hwnd,
            parent_msg,
            tx,
            scale,
            width_dip: screen.width as f32 / scale,
            height_dip: screen.height as f32 / scale,
            render,
            bg_art,
            selection: None,
            tool: ShotTool::Select,
            annotations: Vec::new(),
            active_ann: None,
            dragging_sel: None,
        });
        st.paint();
        let ptr: *mut ShotState = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn close(self) {
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

fn pictures_save_path() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Pictures")
        .join("Ailand");
    let _ = std::fs::create_dir_all(&base);
    let stamp = local_time_hhmm().0.replace(':', "");
    let ts = ailand_storage::unix_now_sec();
    base.join(format!("Captura_{stamp}_{ts}.png"))
}

unsafe extern "system" fn shot_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ShotState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_KEYDOWN if wparam.0 == VK_ESCAPE => {
                st.close_self();
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                st.close_self();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let view = ScreenshotViewState {
                    width_dip: st.width_dip,
                    height_dip: st.height_dip,
                    selection: st.selection,
                    tool: st.tool,
                    annotations: &st.annotations,
                    active_ann: st.active_ann,
                };
                if hit_test_screenshot_toolbar(&view, px, py).is_some() {
                    return LRESULT(0);
                }
                if st.tool == ShotTool::Select || st.selection.is_none() {
                    st.annotations.clear();
                    st.dragging_sel = Some((px, py));
                    st.selection = Some(RectF::new(px, py, 1.0, 1.0));
                } else {
                    st.active_ann = Some(ShotAnnotation {
                        tool: st.tool,
                        x0: px,
                        y0: py,
                        x1: px,
                        y1: py,
                    });
                }
                st.paint();
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if let Some((sx, sy)) = st.dragging_sel {
                    st.selection = Some(RectF::new(
                        sx.min(px),
                        sy.min(py),
                        (px - sx).abs(),
                        (py - sy).abs(),
                    ));
                    st.paint();
                } else if let Some(ref mut ann) = st.active_ann {
                    ann.x1 = px;
                    ann.y1 = py;
                    st.paint();
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if st.dragging_sel.take().is_some() {
                    st.paint();
                    return LRESULT(0);
                }
                if let Some(ann) = st.active_ann.take() {
                    st.annotations.push(ann);
                    st.paint();
                    return LRESULT(0);
                }
                let view = ScreenshotViewState {
                    width_dip: st.width_dip,
                    height_dip: st.height_dip,
                    selection: st.selection,
                    tool: st.tool,
                    annotations: &st.annotations,
                    active_ann: st.active_ann,
                };
                if let Some(act) = hit_test_screenshot_toolbar(&view, px, py) {
                    match act {
                        ShotAction::Tool(t) => {
                            st.tool = t;
                            st.paint();
                        }
                        ShotAction::Cancel => st.close_self(),
                        ShotAction::Ocr => {
                            if let Some((cw, ch, pbgra)) = st.crop_pbgra() {
                                let tx = st.tx.clone();
                                let parent = st.parent_hwnd.0 as isize;
                                let pmsg = st.parent_msg;
                                let _ = std::thread::Builder::new()
                                    .name("ailand-ocr".into())
                                    .stack_size(256 * 1024)
                                    .spawn(move || {
                                        let res = recognize_pbgra_ocr(cw, ch, &pbgra);
                                        let _ = tx.send(ScreenshotEvent::OcrReady(res));
                                        unsafe {
                                            let _ = PostMessageW(
                                                Some(HWND(parent as *mut _)),
                                                pmsg,
                                                WPARAM(0),
                                                LPARAM(0),
                                            );
                                        }
                                    });
                            }
                            st.close_self();
                        }
                        ShotAction::ToShelf => {
                            if let Some((cw, ch, pbgra)) = st.crop_pbgra() {
                                if let Some(png) = encode_bgra_to_png(cw, ch, &pbgra) {
                                    st.emit(ScreenshotEvent::SendToShelf(png));
                                }
                            }
                            st.close_self();
                        }
                        ShotAction::Copy => {
                            if let Some((cw, ch, pbgra)) = st.crop_pbgra() {
                                if let Some(png) = encode_bgra_to_png(cw, ch, &pbgra) {
                                    st.emit(ScreenshotEvent::CopyPng(png));
                                }
                            }
                            st.close_self();
                        }
                        ShotAction::Save => {
                            if let Some((cw, ch, pbgra)) = st.crop_pbgra() {
                                if let Some(png) = encode_bgra_to_png(cw, ch, &pbgra) {
                                    st.emit(ScreenshotEvent::SavePng {
                                        png,
                                        path: pictures_save_path(),
                                    });
                                }
                            }
                            st.close_self();
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let boxed = unsafe { Box::from_raw(ptr) };
                let parent = boxed.parent_hwnd;
                let pmsg = boxed.parent_msg;
                let _ = boxed.tx.send(ScreenshotEvent::Closed);
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = PostMessageW(Some(parent), pmsg, WPARAM(0), LPARAM(0));
                }
                drop(boxed);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
