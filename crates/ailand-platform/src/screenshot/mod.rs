//! Lazy multi-monitor Screenshot capture + 1-click monitor/window capture + 11×11 magnifier &
//! `#RRGGBB` eyedropper + OCR mode (`T`) + 8-tool vector editor + `CF_DIB` copy + floating Pin.

mod capture;
pub mod pin;

use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;
use std::sync::mpsc::Sender;

use ailand_core::{
    bake_commands_into_pbgra, MediaArtwork, RectF, ShotCmd, ShotEditorModel, ShotTool,
};
use ailand_productivity::encode_bgra_to_png;
use ailand_render::{
    hit_test_screenshot_preselect, hit_test_screenshot_toolbar, MagnifierPatch, RenderBackend,
    RenderEngine, ScreenshotViewState, ShotAction,
};
use windows::core::{w, Result};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HWND_TOPMOST, IDC_CROSS, SWP_SHOWWINDOW,
    SW_SHOW, WM_CHAR, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::monitor::MonitorMetrics;
use crate::services::recognize_pbgra_ocr;
use crate::telemetry::local_time_hhmm;

use self::capture::{capture_screen_pbgra, enumerate_visible_windows_for_screen, sample_magnifier};
pub use pin::PinImageWindow;

const CF_DIB: u32 = 8;
const VK_BACK: usize = 0x08;
const VK_TAB: usize = 0x09;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_0: usize = 0x30;
const VK_C: usize = 0x43;
const VK_E: usize = 0x45;
const VK_F: usize = 0x46;
const VK_S: usize = 0x53;
const VK_T: usize = 0x54;
const VK_Y: usize = 0x59;
const VK_Z: usize = 0x5A;

pub enum ScreenshotEvent {
    Closed,
    OcrReady(std::result::Result<String, String>),
    ColorPicked { hex: String, rgb: u32 },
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
    monitors: Vec<MonitorMetrics>,
    monitor_idx: usize,
    scale: f32,
    width_dip: f32,
    height_dip: f32,
    render: RenderEngine,
    bg_art: MediaArtwork,
    window_rects: Vec<RectF>,
    hovered_window: Option<RectF>,
    magnifier: Option<MagnifierPatch>,
    ocr_mode: bool,
    selection: Option<RectF>,
    drag_origin: Option<(f32, f32)>,
    dragging_sel: Option<(f32, f32)>,
    editor: ShotEditorModel,
    status: String,
    capture_seq: u64,
}

/// Writes a 32bpp top-down PBGRA image to the Windows clipboard as standard `CF_DIB`.
pub fn write_pbgra_to_clipboard_dib(hwnd: HWND, width: u32, height: u32, pbgra: &[u8]) -> bool {
    let pixel_bytes = (width * height * 4) as usize;
    if width == 0 || height == 0 || pbgra.len() < pixel_bytes { return false; }
    let hdr = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };
    let total = size_of::<BITMAPINFOHEADER>() + pixel_bytes;
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return false; }
        let ok = if EmptyClipboard().is_ok() {
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) {
                let dst = GlobalLock(hmem).cast::<u8>();
                if !dst.is_null() {
                    ptr::copy_nonoverlapping((&hdr as *const BITMAPINFOHEADER).cast::<u8>(), dst, size_of::<BITMAPINFOHEADER>());
                    ptr::copy_nonoverlapping(pbgra.as_ptr(), dst.add(size_of::<BITMAPINFOHEADER>()), pixel_bytes);
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_DIB, Some(HANDLE(hmem.0))).is_ok() { true } else { let _ = GlobalFree(Some(hmem)); false }
                } else { let _ = GlobalFree(Some(hmem)); false }
            } else { false }
        } else { false };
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
            hovered_window: self.hovered_window,
            ocr_mode: self.ocr_mode,
            monitor_idx: self.monitor_idx,
            monitor_count: self.monitors.len(),
            magnifier: self.magnifier.as_ref(),
        };
        let _ = self.render.render_screenshot(Some(&self.bg_art), &st, false);
    }

    fn emit(&self, ev: ScreenshotEvent) {
        let _ = self.tx.send(ev);
        unsafe { let _ = PostMessageW(Some(self.parent_hwnd), self.parent_msg, WPARAM(0), LPARAM(0)); }
    }

    fn switch_monitor(&mut self, next_idx: usize) {
        if self.monitors.len() <= 1 { return; }
        let idx = next_idx % self.monitors.len();
        let mon = self.monitors[idx];
        self.monitor_idx = idx;
        self.scale = mon.scale.max(0.5);
        self.width_dip = mon.screen.width as f32 / self.scale;
        self.height_dip = mon.screen.height as f32 / self.scale;
        self.selection = None;
        self.hovered_window = None;
        self.magnifier = None;
        self.editor = ShotEditorModel::new();
        self.capture_seq += 1;
        let (cw, ch, pbgra) = capture_screen_pbgra(mon.screen)
            .unwrap_or_else(|| (mon.screen.width.max(1) as u32, mon.screen.height.max(1) as u32, vec![20u8; (mon.screen.width.max(1) * mon.screen.height.max(1) * 4) as usize]));
        self.bg_art = MediaArtwork { id: 99_900 + self.capture_seq, width: cw, height: ch, pbgra };
        self.window_rects = enumerate_visible_windows_for_screen(mon.screen, self.scale);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), mon.screen.left, mon.screen.top, mon.screen.width, mon.screen.height, SWP_SHOWWINDOW);
        }
        let _ = self.render.resize(mon.screen.width as u32, mon.screen.height as u32, mon.dpi);
        self.paint();
    }

    fn commit_text_edit(&mut self) {
        if let Some((x, y, txt)) = self.editor.text_editing.take() {
            let clean = txt.trim();
            if !clean.is_empty() {
                self.editor.push_cmd(ShotCmd::Text { x, y, text: clean.to_string(), color: self.editor.active_color_hex(), size: 14.0 + self.editor.stroke_idx as f32 * 3.0 });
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
            if copy_len > 0 { out[dst_off..dst_off + copy_len].copy_from_slice(&self.bg_art.pbgra[src_off..src_off + copy_len]); }
        }
        let s = self.scale;
        let shifted: Vec<ShotCmd> = self.editor.undo_stack.iter().map(|c| match c {
            ShotCmd::Pen { points, color, width } => ShotCmd::Pen { points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(), color: *color, width: width * s },
            ShotCmd::Highlight { points, color, width } => ShotCmd::Highlight { points: points.iter().map(|&(px, py)| ((px - sel.x) * s, (py - sel.y) * s)).collect(), color: *color, width: width * s },
            ShotCmd::Arrow { x0, y0, x1, y1, color, width } => ShotCmd::Arrow { x0: (x0 - sel.x) * s, y0: (y0 - sel.y) * s, x1: (x1 - sel.x) * s, y1: (y1 - sel.y) * s, color: *color, width: width * s },
            ShotCmd::Rect { rect, color, width } => ShotCmd::Rect { rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s), color: *color, width: width * s },
            ShotCmd::Blur { rect, block_size } => ShotCmd::Blur { rect: RectF::new((rect.x - sel.x) * s, (rect.y - sel.y) * s, rect.w * s, rect.h * s), block_size: (*block_size as f32 * s).round().max(6.0) as u32 },
            ShotCmd::Step { x, y, number, color, radius } => ShotCmd::Step { x: (x - sel.x) * s, y: (y - sel.y) * s, number: *number, color: *color, radius: radius * s },
            ShotCmd::Text { .. } => c.clone(),
        }).collect();
        bake_commands_into_pbgra(cw, ch, &mut out, &shifted);
        (cw, ch, out)
    }

    fn save_path(&self) -> PathBuf {
        let base = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let pics = base.join("Pictures").join("Screenshots");
        let dir = if pics.is_dir() { pics } else { base.join("Pictures") };
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("Ailand_{}.png", local_time_hhmm().0.replace(':', "")))
    }

    fn pick_color_at_cursor(&mut self) {
        let mag = self.magnifier.clone().unwrap_or_else(|| sample_magnifier(&self.bg_art, self.scale, self.width_dip * 0.5, self.height_dip * 0.5));
        self.emit(ScreenshotEvent::ColorPicked { hex: mag.hex, rgb: mag.center_rgb });
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }

    fn run_action(&mut self, act: ShotAction) {
        self.commit_text_edit();
        match act {
            ShotAction::CaptureFullScreen => {
                self.selection = Some(RectF::new(0.0, 0.0, self.width_dip, self.height_dip));
                if self.ocr_mode { self.run_action(ShotAction::Ocr); } else { self.paint(); }
            }
            ShotAction::PickColor => self.pick_color_at_cursor(),
            ShotAction::ToggleOcrMode => {
                self.ocr_mode = !self.ocr_mode;
                self.paint();
            }
            ShotAction::NextMonitor => self.switch_monitor(self.monitor_idx + 1),
            ShotAction::Tool(t) => { self.editor.tool = t; self.status = format!("Herramienta: {t:?}"); self.paint(); }
            ShotAction::ApplyCrop => {
                if let Some(sel) = self.selection {
                    if let Some(next) = self.editor.commit_crop(sel) {
                        self.selection = Some(next);
                        self.status = format!("Recorte {}×{} px", next.w.round() as i32, next.h.round() as i32);
                    }
                }
                self.paint();
            }
            ShotAction::Stroke(i) => { self.editor.stroke_idx = i; self.paint(); }
            ShotAction::Color(i) => { self.editor.color_idx = i; self.paint(); }
            ShotAction::ResetZoom => { self.editor.reset_zoom(); self.paint(); }
            ShotAction::Undo => { self.editor.undo(); self.paint(); }
            ShotAction::Redo => { self.editor.redo(); self.paint(); }
            ShotAction::Ocr => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                self.emit(ScreenshotEvent::OcrReady(recognize_pbgra_ocr(w, h, &buf)));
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
                if let Some(png) = encode_bgra_to_png(w, h, &buf) { self.emit(ScreenshotEvent::SendToShelf(png)); }
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
            ShotAction::OpenPaint => {
                let (w, h, buf) = self.crop_and_bake_pbgra();
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    let path = self.save_path();
                    if std::fs::write(&path, &png).is_ok() { let _ = std::process::Command::new("mspaint.exe").arg(&path).spawn(); }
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
            ShotAction::Cancel => unsafe { let _ = DestroyWindow(self.hwnd); },
        }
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
        monitors: Vec<MonitorMetrics>,
        initial_idx: usize,
        backend: RenderBackend,
        demo_mode: bool,
    ) -> Result<Self> {
        let idx = initial_idx.min(monitors.len().saturating_sub(1));
        let mon = monitors[idx];
        let screen = mon.screen;
        let scale = mon.scale.max(0.5);
        let (cw, ch, pbgra) = capture_screen_pbgra(screen).unwrap_or_else(|| {
            let w = screen.width.max(1) as u32;
            let h = screen.height.max(1) as u32;
            (w, h, vec![20u8; (w * h * 4) as usize])
        });
        let window_rects = enumerate_visible_windows_for_screen(screen, scale);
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
                class_name, w!("Ailand Captura"), WS_POPUP,
                screen.left, screen.top, screen.width, screen.height,
                None, Some(HMENU::default()), Some(hinstance.into()), None,
            )?
        };
        let render = match RenderEngine::new(hwnd, screen.width as u32, screen.height as u32, mon.dpi, ailand_core::ThemeId::OledPure, backend) {
            Ok(r) => r,
            Err(e) => { unsafe { let _ = DestroyWindow(hwnd); } return Err(e); }
        };
        let width_dip = screen.width as f32 / scale;
        let height_dip = screen.height as f32 / scale;
        let mut editor = ShotEditorModel::new();
        let selection = if demo_mode {
            editor.tool = ShotTool::Arrow;
            editor.push_cmd(ShotCmd::Rect { rect: RectF::new(width_dip * 0.34, height_dip * 0.30, 220.0, 96.0), color: 0x38BDF8, width: 3.4 });
            editor.push_cmd(ShotCmd::Step { x: width_dip * 0.34, y: height_dip * 0.30, number: 1, color: 0xE0526D, radius: 13.0 });
            editor.push_cmd(ShotCmd::Blur { rect: RectF::new(width_dip * 0.48, height_dip * 0.38, 120.0, 38.0), block_size: 12 });
            Some(RectF::new(width_dip * 0.25, height_dip * 0.22, width_dip * 0.50, height_dip * 0.42))
        } else { None };
        let mut st = Box::new(ShotState {
            hwnd, parent_hwnd, parent_msg, tx, monitors, monitor_idx: idx, scale, width_dip, height_dip, render,
            bg_art: MediaArtwork { id: 99_900, width: cw, height: ch, pbgra },
            window_rects, hovered_window: None, magnifier: None, ocr_mode: false, selection,
            drag_origin: None, dragging_sel: None, editor,
            status: String::from("1-8 herramientas · C gotero · T OCR · F pantalla · Tab monitor · Esc cerrar"),
            capture_seq: 0,
        });
        st.paint();
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn close(self) { unsafe { let _ = DestroyWindow(self.hwnd); } }
}

unsafe extern "system" fn shot_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ShotState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_LBUTTONDOWN => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let view = ScreenshotViewState {
                    width_dip: st.width_dip, height_dip: st.height_dip, selection: st.selection,
                    editor: &st.editor, status: &st.status, hovered_window: st.hovered_window,
                    ocr_mode: st.ocr_mode, monitor_idx: st.monitor_idx, monitor_count: st.monitors.len(),
                    magnifier: st.magnifier.as_ref(),
                };
                if let Some(act) = hit_test_screenshot_preselect(&view, px, py).or_else(|| hit_test_screenshot_toolbar(&view, px, py)) {
                    st.run_action(act);
                    return LRESULT(0);
                }
                match st.editor.tool {
                    ShotTool::Select => {
                        st.drag_origin = Some((px, py));
                        st.dragging_sel = Some((px, py));
                        st.selection = Some(RectF::new(px, py, 0.0, 0.0));
                    }
                    ShotTool::Step => st.editor.push_cmd(ShotCmd::Step { x: px, y: py, number: st.editor.next_step, color: st.editor.active_color_hex(), radius: 11.0 + st.editor.stroke_idx as f32 * 2.0 }),
                    ShotTool::Text => { st.commit_text_edit(); st.editor.text_editing = Some((px, py, String::new())); }
                    ShotTool::Pen => st.editor.active_cmd = Some(ShotCmd::Pen { points: vec![(px, py)], color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() }),
                    ShotTool::Highlight => st.editor.active_cmd = Some(ShotCmd::Highlight { points: vec![(px, py)], color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() }),
                    ShotTool::Arrow => st.editor.active_cmd = Some(ShotCmd::Arrow { x0: px, y0: py, x1: px, y1: py, color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() }),
                    ShotTool::Rect => st.editor.active_cmd = Some(ShotCmd::Rect { rect: RectF::new(px, py, 0.0, 0.0), color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() }),
                    ShotTool::Blur => st.editor.active_cmd = Some(ShotCmd::Blur { rect: RectF::new(px, py, 0.0, 0.0), block_size: 12 }),
                    ShotTool::Crop => { st.dragging_sel = Some((px, py)); st.editor.crop_rect = Some(RectF::new(px, py, 0.0, 0.0)); }
                }
                st.paint();
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                st.magnifier = Some(sample_magnifier(&st.bg_art, st.scale, px, py));
                if let Some((sx, sy)) = st.dragging_sel {
                    let r = RectF::new(sx.min(px), sy.min(py), (px - sx).abs(), (py - sy).abs());
                    if st.editor.tool == ShotTool::Crop { st.editor.crop_rect = Some(r); } else { st.selection = Some(r); }
                } else if let Some(ref mut cmd) = st.editor.active_cmd {
                    match cmd {
                        ShotCmd::Pen { points, .. } | ShotCmd::Highlight { points, .. } => points.push((px, py)),
                        ShotCmd::Arrow { x1, y1, .. } => { *x1 = px; *y1 = py; }
                        ShotCmd::Rect { rect, .. } | ShotCmd::Blur { rect, .. } => { let (sx, sy) = (rect.x, rect.y); *rect = RectF::new(sx.min(px), sy.min(py), (px - sx).abs(), (py - sy).abs()); }
                        _ => {}
                    }
                } else if st.selection.is_none() {
                    st.hovered_window = st.window_rects.iter().copied().find(|r| r.contains(px, py));
                }
                st.paint();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let had_drag_origin = st.drag_origin.take();
                st.dragging_sel = None;
                if let Some(cmd) = st.editor.active_cmd.take() {
                    st.editor.push_cmd(cmd);
                } else if let Some((ox, oy)) = had_drag_origin {
                    let sel = st.selection.unwrap_or(RectF::empty());
                    if sel.w < 10.0 && sel.h < 10.0 {
                        // 1-click capture: detected window if hovered, otherwise entire monitor!
                        let chosen = st.window_rects.iter().copied().find(|r| r.contains(ox, oy))
                            .unwrap_or_else(|| RectF::new(0.0, 0.0, st.width_dip, st.height_dip));
                        st.selection = Some(chosen);
                    }
                    if st.ocr_mode { st.run_action(ShotAction::Ocr); return LRESULT(0); }
                }
                st.paint();
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                if unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 } {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                    st.editor.adjust_zoom(delta > 0);
                    st.paint();
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                if let Some((_, _, ref mut txt)) = st.editor.text_editing {
                    if let Some(c) = char::from_u32(wparam.0 as u32) {
                        if !c.is_control() && txt.chars().count() < 120 { txt.push(c); st.paint(); }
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
                        VK_BACK => { if let Some((_, _, ref mut t)) = st.editor.text_editing { t.pop(); } st.paint(); }
                        _ => {}
                    }
                    return LRESULT(0);
                }
                match wparam.0 {
                    VK_ESCAPE => { let _ = unsafe { DestroyWindow(hwnd) }; }
                    VK_TAB => st.run_action(ShotAction::NextMonitor),
                    VK_F if !ctrl => st.run_action(ShotAction::CaptureFullScreen),
                    VK_T if !ctrl => st.run_action(ShotAction::ToggleOcrMode),
                    VK_C if !ctrl && st.selection.is_none() => st.run_action(ShotAction::PickColor),
                    VK_RETURN if st.editor.crop_rect.is_some() => st.run_action(ShotAction::ApplyCrop),
                    VK_Z if ctrl && shift => st.run_action(ShotAction::Redo),
                    VK_Z if ctrl => st.run_action(ShotAction::Undo),
                    VK_Y if ctrl => st.run_action(ShotAction::Redo),
                    VK_E if ctrl => st.run_action(ShotAction::Ocr),
                    VK_C if ctrl => st.run_action(ShotAction::Copy),
                    VK_S if ctrl => st.run_action(ShotAction::Save),
                    VK_0 if ctrl => st.run_action(ShotAction::ResetZoom),
                    vk => { if let Some(t) = ShotTool::from_digit_key(vk) { st.run_action(ShotAction::Tool(t)); } }
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => { let _ = unsafe { DestroyWindow(hwnd) }; return LRESULT(0); }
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
