//! Lazy 1:1 Screenshot capture + 8-tool vector editor + WinRT OCR + `CF_DIB` copy +
//! Paint launcher + floating Pin windows. Freed completely on close (0 MB idle).

pub mod pin;

use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;
use std::sync::mpsc::Sender;

use ailand_core::{
    bake_commands_into_pbgra, MediaArtwork, RectF, ScreenRect, ShotCmd, ShotEditorModel, ShotTool,
};
use ailand_productivity::encode_bgra_to_png;
use ailand_render::{
    hit_test_screenshot_toolbar, RenderBackend, RenderEngine, ScreenshotViewState, ShotAction,
};
use windows::core::{w, Result};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, IDC_CROSS, SW_SHOW, WM_CHAR, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::services::recognize_pbgra_ocr;
use crate::telemetry::local_time_hhmm;

pub use pin::PinImageWindow;

const CF_DIB: u32 = 8;
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_0: usize = 0x30;
const VK_C: usize = 0x43;
const VK_E: usize = 0x45;
const VK_S: usize = 0x53;
const VK_Y: usize = 0x59;
const VK_Z: usize = 0x5A;

pub enum ScreenshotEvent {
    Closed,
    OcrReady(std::result::Result<String, String>),
    SavePng { png: Vec<u8>, path: PathBuf },
    SendToShelf(Vec<u8>),
    CopiedImage,
    PinImage { width: u32, height: u32, pbgra: Vec<u8> },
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
    editor: ShotEditorModel,
    dragging_sel: Option<(f32, f32)>,
    status: String,
}

/// Writes a 32bpp top-down PBGRA image to the Windows clipboard as standard `CF_DIB`.
pub fn write_pbgra_to_clipboard_dib(hwnd: HWND, width: u32, height: u32, pbgra: &[u8]) -> bool {
    let pixel_bytes = (width * height * 4) as usize;
    if width == 0 || height == 0 || pbgra.len() < pixel_bytes {
        return false;
    }
    let hdr = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: -(height as i32), // top-down DIB
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };
    let total = size_of::<BITMAPINFOHEADER>() + pixel_bytes;
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let ok = if EmptyClipboard().is_ok() {
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) {
                let dst = GlobalLock(hmem).cast::<u8>();
                if !dst.is_null() {
                    ptr::copy_nonoverlapping(
                        (&hdr as *const BITMAPINFOHEADER).cast::<u8>(),
                        dst,
                        size_of::<BITMAPINFOHEADER>(),
                    );
                    ptr::copy_nonoverlapping(
                        pbgra.as_ptr(),
                        dst.add(size_of::<BITMAPINFOHEADER>()),
                        pixel_bytes,
                    );
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_DIB, Some(HANDLE(hmem.0))).is_ok() {
                        true
                    } else {
                        let _ = GlobalFree(Some(hmem));
                        false
                    }
                } else {
                    let _ = GlobalFree(Some(hmem));
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        let _ = CloseClipboard();
        ok
    }
}

impl ShotState {
    fn paint(&mut self) {
        let st = ScreenshotViewState {
            width_dip: self.width_dip,
            height_dip: self.height_dip,
            selection: self.selection,
            editor: &self.editor,
            status: &self.status,
        };
        let _ = self.render.render_screenshot(Some(&self.bg_art), &st, false);
    }

    fn emit(&self, ev: ScreenshotEvent) {
        let _ = self.tx.send(ev);
        unsafe {
            let _ = PostMessageW(Some(self.parent_hwnd), self.parent_msg, WPARAM(0), LPARAM(0));
        }
    }

    fn commit_text_edit(&mut self) {
        if let Some((x, y, txt)) = self.editor.text_editing.take() {
            let clean = txt.trim();
            if !clean.is_empty() {
                self.editor.push_cmd(ShotCmd::Text {
                    x,
                    y,
                    text: clean.to_string(),
                    color: self.editor.active_color_hex(),
                    size: 14.0 + self.editor.stroke_idx as f32 * 3.0,
                });
            }
        }
    }

    fn crop_and_bake_pbgra(&self) -> (u32, u32, Vec<u8>) {
        let sel = self.selection.unwrap_or(RectF::new(0.0, 0.0, self.width_dip, self.height_dip));
        let x0 = (sel.x * self.scale).round().max(0.0) as u32;
        let y0 = (sel.y * self.scale).round().max(0.0) as u32;
        let cw = ((sel.w * self.scale).round() as u32).clamp(1, self.bg_art.width.saturating_sub(x0).max(1));
        let ch = ((sel.h * self.scale).round() as u32).clamp(1, self.bg_art.height.saturating_sub(y0).max(1));
        let mut out = vec![0u8; (cw * ch * 4) as usize];
        for row in 0..ch {
            let sy = (y0 + row).min(self.bg_art.height - 1) as usize;
            let src_off = (sy * self.bg_art.width as usize + x0 as usize) * 4;
            let dst_off = (row * cw * 4) as usize;
            let copy_len = (cw as usize * 4).min(self.bg_art.pbgra.len().saturating_sub(src_off));
            if copy_len > 0 {
                out[dst_off..dst_off + copy_len].copy_from_slice(&self.bg_art.pbgra[src_off..src_off + copy_len]);
            }
        }
        // Transform annotations into cropped pixel coordinates & bake them in.
        let s = self.scale;
        let shifted: Vec<ShotCmd> = self
            .editor
            .undo_stack
            .iter()
            .map(|c| match c {
                ShotCmd::Pen { points, color, width } => ShotCmd::Pen {
                    points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(),
                    color: *color,
                    width: width * s,
                },
                ShotCmd::Highlight { points, color, width } => ShotCmd::Highlight {
                    points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(),
                    color: *color,
                    width: width * s,
                },
                ShotCmd::Arrow { x0, y0, x1, y1, color, width } => ShotCmd::Arrow {
                    x0: (x0 - sel.x) * s,
                    y0: (y0 - sel.y) * s,
                    x1: (x1 - sel.x) * s,
                    y1: (y1 - sel.y) * s,
                    color: *color,
                    width: width * s,
                },
                ShotCmd::Rect { rect, color, width } => ShotCmd::Rect {
                    rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s),
                    color: *color,
                    width: width * s,
                },
                ShotCmd::Blur { rect, block_size } => ShotCmd::Blur {
                    rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s),
                    block_size: (*block_size as f32 * s).round().max(6.0) as u32,
                },
                ShotCmd::Step { x, y, number, color, radius } => ShotCmd::Step {
                    x: (x - sel.x) * s,
                    y: (y - sel.y) * s,
                    number: *number,
                    color: *color,
                    radius: radius * s,
                },
                ShotCmd::Text { .. } => c.clone(),
            })
            .collect();
        bake_commands_into_pbgra(cw, ch, &mut out, &shifted);
        (cw, ch, out)
    }

    fn save_path(&self) -> PathBuf {
        let base = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let pics = base.join("Pictures").join("Screenshots");
        let dir = if pics.is_dir() { pics } else { base.join("Pictures") };
        let _ = std::fs::create_dir_all(&dir);
        let stamp = local_time_hhmm().0.replace(':', "");
        dir.join(format!("Ailand_{stamp}.png"))
    }

    fn run_action(&mut self, act: ShotAction) {
        self.commit_text_edit();
        match act {
            ShotAction::Tool(t) => {
                self.editor.tool = t;
                self.status = format!("Herramienta: {t:?}");
                self.paint();
            }
            ShotAction::ApplyCrop => {
                if let Some(sel) = self.selection {
                    if let Some(next) = self.editor.commit_crop(sel) {
                        self.selection = Some(next);
                        self.status = format!("Recorte {}×{} px", next.w.round() as i32, next.h.round() as i32);
                    }
                }
                self.paint();
            }
            ShotAction::Stroke(i) => {
                self.editor.stroke_idx = i;
                self.paint();
            }
            ShotAction::Color(i) => {
                self.editor.color_idx = i;
                self.paint();
            }
            ShotAction::ResetZoom => {
                self.editor.reset_zoom();
                self.paint();
            }
            ShotAction::Undo => {
                self.editor.undo();
                self.paint();
            }
            ShotAction::Redo => {
                self.editor.redo();
                self.paint();
            }
            ShotAction::Ocr => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                let res = recognize_pbgra_ocr(w, h, &buf);
                self.emit(ScreenshotEvent::OcrReady(res));
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::Pin => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                self.emit(ScreenshotEvent::PinImage { width: w, height: h, pbgra: buf });
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::Copy => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                let _ = write_pbgra_to_clipboard_dib(self.hwnd, w, h, &buf);
                self.emit(ScreenshotEvent::CopiedImage);
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::ToShelf => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    self.emit(ScreenshotEvent::SendToShelf(png));
                }
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::OpenPaint => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    let path = self.save_path();
                    if std::fs::write(&path, &png).is_ok() {
                        let _ = std::process::Command::new("mspaint.exe").arg(&path).spawn();
                    }
                }
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::Save => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    let _ = write_pbgra_to_clipboard_dib(self.hwnd, w, h, &buf);
                    self.emit(ScreenshotEvent::SavePng { png, path: self.save_path() });
                }
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::Cancel => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
        }
    }
}

fn capture_screen_pbgra(screen: ScreenRect) -> Option<(u32, u32, Vec<u8>)> {
    let w = screen.width.max(1) as u32;
    let h = screen.height.max(1) as u32;
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.0.is_null() {
            return None;
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return None;
        };
        let old = SelectObject(hdc_mem, hbmp.into());
        let ok = BitBlt(hdc_mem, 0, 0, w as i32, h as i32, Some(hdc_screen), screen.left, screen.top, SRCCOPY).is_ok();
        let out = if ok && !bits.is_null() {
            let len = (w * h * 4) as usize;
            let mut buf = vec![0u8; len];
            ptr::copy_nonoverlapping(bits.cast::<u8>(), buf.as_mut_ptr(), len);
            for px in buf.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            Some((w, h, buf))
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
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        parent_hwnd: HWND,
        parent_msg: u32,
        tx: Sender<ScreenshotEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        demo_mode: bool,
    ) -> Result<Self> {
        let (cw, ch, pbgra) = capture_screen_pbgra(screen).unwrap_or_else(|| {
            let w = screen.width.max(1) as u32;
            let h = screen.height.max(1) as u32;
            (w, h, vec![20u8; (w * h * 4) as usize])
        });
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativeScreenshotWin");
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
        let render = match RenderEngine::new(hwnd, screen.width as u32, screen.height as u32, dpi, ailand_core::ThemeId::OledPure, backend) {
            Ok(r) => r,
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                return Err(e);
            }
        };
        let width_dip = screen.width as f32 / scale.max(0.5);
        let height_dip = screen.height as f32 / scale.max(0.5);
        let mut editor = ShotEditorModel::new();
        let selection = if demo_mode {
            editor.tool = ShotTool::Arrow;
            editor.push_cmd(ShotCmd::Rect { rect: RectF::new(width_dip * 0.34, height_dip * 0.30, 220.0, 96.0), color: 0x38BDF8, width: 3.4 });
            editor.push_cmd(ShotCmd::Step { x: width_dip * 0.34, y: height_dip * 0.30, number: 1, color: 0xE0526D, radius: 13.0 });
            editor.push_cmd(ShotCmd::Blur { rect: RectF::new(width_dip * 0.48, height_dip * 0.38, 120.0, 38.0), block_size: 12 });
            Some(RectF::new(width_dip * 0.25, height_dip * 0.22, width_dip * 0.50, height_dip * 0.42))
        } else {
            None
        };
        let mut st = Box::new(ShotState {
            hwnd,
            parent_hwnd,
            parent_msg,
            tx,
            scale: scale.max(0.5),
            width_dip,
            height_dip,
            render,
            bg_art: MediaArtwork { id: 99_999, width: cw, height: ch, pbgra },
            selection,
            editor,
            dragging_sel: None,
            status: String::from("1-8 herramientas · Ctrl+Z/Y · Ctrl+E OCR · Ctrl+C copiar · Esc cerrar"),
        });
        st.paint();
        let raw = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn close(self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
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
            WM_LBUTTONDOWN => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let view = ScreenshotViewState {
                    width_dip: st.width_dip,
                    height_dip: st.height_dip,
                    selection: st.selection,
                    editor: &st.editor,
                    status: &st.status,
                };
                if let Some(act) = hit_test_screenshot_toolbar(&view, px, py) {
                    st.run_action(act);
                    return LRESULT(0);
                }
                match st.editor.tool {
                    ShotTool::Select => {
                        st.dragging_sel = Some((px, py));
                        st.selection = Some(RectF::new(px, py, 0.0, 0.0));
                    }
                    ShotTool::Step => {
                        st.editor.push_cmd(ShotCmd::Step {
                            x: px,
                            y: py,
                            number: st.editor.next_step,
                            color: st.editor.active_color_hex(),
                            radius: 11.0 + st.editor.stroke_idx as f32 * 2.0,
                        });
                    }
                    ShotTool::Text => {
                        st.commit_text_edit();
                        st.editor.text_editing = Some((px, py, String::new()));
                    }
                    ShotTool::Pen => {
                        st.editor.active_cmd = Some(ShotCmd::Pen {
                            points: vec![(px, py)],
                            color: st.editor.active_color_hex(),
                            width: st.editor.active_stroke_w(),
                        });
                    }
                    ShotTool::Highlight => {
                        st.editor.active_cmd = Some(ShotCmd::Highlight {
                            points: vec![(px, py)],
                            color: st.editor.active_color_hex(),
                            width: st.editor.active_stroke_w(),
                        });
                    }
                    ShotTool::Arrow => {
                        st.editor.active_cmd = Some(ShotCmd::Arrow {
                            x0: px,
                            y0: py,
                            x1: px,
                            y1: py,
                            color: st.editor.active_color_hex(),
                            width: st.editor.active_stroke_w(),
                        });
                    }
                    ShotTool::Rect => {
                        st.editor.active_cmd = Some(ShotCmd::Rect {
                            rect: RectF::new(px, py, 0.0, 0.0),
                            color: st.editor.active_color_hex(),
                            width: st.editor.active_stroke_w(),
                        });
                    }
                    ShotTool::Blur => {
                        st.editor.active_cmd = Some(ShotCmd::Blur {
                            rect: RectF::new(px, py, 0.0, 0.0),
                            block_size: 12,
                        });
                    }
                    ShotTool::Crop => {
                        st.dragging_sel = Some((px, py));
                        st.editor.crop_rect = Some(RectF::new(px, py, 0.0, 0.0));
                    }
                }
                st.paint();
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if let Some((sx, sy)) = st.dragging_sel {
                    let r = RectF::new(sx.min(px), sy.min(py), (px - sx).abs(), (py - sy).abs());
                    if st.editor.tool == ShotTool::Crop {
                        st.editor.crop_rect = Some(r);
                    } else {
                        st.selection = Some(r);
                    }
                    st.paint();
                } else if let Some(ref mut cmd) = st.editor.active_cmd {
                    match cmd {
                        ShotCmd::Pen { points, .. } | ShotCmd::Highlight { points, .. } => {
                            points.push((px, py));
                        }
                        ShotCmd::Arrow { x1, y1, .. } => {
                            *x1 = px;
                            *y1 = py;
                        }
                        ShotCmd::Rect { rect, .. } | ShotCmd::Blur { rect, .. } => {
                            let sx = rect.x;
                            let sy = rect.y;
                            *rect = RectF::new(sx.min(px), sy.min(py), (px - sx).abs(), (py - sy).abs());
                        }
                        ShotCmd::Step { .. } | ShotCmd::Text { .. } => {}
                    }
                    st.paint();
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                st.dragging_sel = None;
                if let Some(cmd) = st.editor.active_cmd.take() {
                    st.editor.push_cmd(cmd);
                }
                st.paint();
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
                if ctrl {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                    st.editor.adjust_zoom(delta > 0);
                    st.paint();
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                if let Some((_, _, ref mut txt)) = st.editor.text_editing {
                    if let Some(c) = char::from_u32(wparam.0 as u32) {
                        if !c.is_control() && txt.chars().count() < 120 {
                            txt.push(c);
                            st.paint();
                        }
                    }
                    return LRESULT(0);
                }
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
                let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0 };
                if st.editor.text_editing.is_some() {
                    match wparam.0 {
                        VK_ESCAPE => { st.editor.text_editing = None; st.paint(); }
                        VK_RETURN => { st.commit_text_edit(); st.paint(); }
                        VK_BACK => {
                            if let Some((_, _, ref mut t)) = st.editor.text_editing { t.pop(); }
                            st.paint();
                        }
                        _ => {}
                    }
                    return LRESULT(0);
                }
                match wparam.0 {
                    VK_ESCAPE => { let _ = unsafe { DestroyWindow(hwnd) }; }
                    VK_RETURN if st.editor.crop_rect.is_some() => st.run_action(ShotAction::ApplyCrop),
                    VK_Z if ctrl && shift => st.run_action(ShotAction::Redo),
                    VK_Z if ctrl => st.run_action(ShotAction::Undo),
                    VK_Y if ctrl => st.run_action(ShotAction::Redo),
                    VK_E if ctrl => st.run_action(ShotAction::Ocr),
                    VK_C if ctrl => st.run_action(ShotAction::Copy),
                    VK_S if ctrl => st.run_action(ShotAction::Save),
                    VK_0 if ctrl => st.run_action(ShotAction::ResetZoom),
                    vk => {
                        if let Some(t) = ShotTool::from_digit_key(vk) {
                            st.run_action(ShotAction::Tool(t));
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                let boxed = unsafe { Box::from_raw(ptr) };
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                boxed.emit(ScreenshotEvent::Closed);
                drop(boxed);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
