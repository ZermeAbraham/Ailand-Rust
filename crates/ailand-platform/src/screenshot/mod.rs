//! Simultaneous multi-monitor Screenshot overlay coordinator (`0 MB` when closed).
//! Moving the cursor over ANY monitor immediately activates that screen; 1 simple click
//! captures ONLY that monitor instantly (Shift+Click captures hovered window; drag opens
//! the 8-tool vector editor with zoom/pan, undoable crop, and real D2D/DWrite rasterization).

mod actions;
mod capture;
mod export;
pub mod pin;
mod wndproc;

use std::cell::RefCell;
use std::mem::size_of;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Sender;

use ailand_core::{MediaArtwork, RectF, ShotCmd, ShotEditorModel, ShotTool};
use ailand_render::{MagnifierPatch, RenderEngine, ScreenshotViewState, SharedGraphics};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW, RegisterClassExW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    HMENU, IDC_CROSS, SW_SHOW, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::monitor::MonitorMetrics;

pub use self::capture::capture_screen_pbgra;
use self::capture::enumerate_visible_windows_for_screen;
pub use pin::PinImageWindow;

pub enum ScreenshotEvent {
    Closed,
    OcrRequest { width: u32, height: u32, pbgra: Vec<u8> },
    OcrReady(std::result::Result<String, String>),
    ColorPicked { hex: String, rgb: u32 },
    SavePng { png: Vec<u8>, path: PathBuf },
    SendToShelf(Vec<u8>),
    CopiedImage,
    PinImage { width: u32, height: u32, pbgra: Vec<u8> },
    PinClosed(u64),
}

pub(super) struct SessionShared {
    pub(super) parent_hwnd: HWND,
    pub(super) parent_msg: u32,
    pub(super) tx: Sender<ScreenshotEvent>,
    pub(super) hwnds: Vec<HWND>,
    pub(super) active_idx: usize,
    pub(super) ocr_mode: bool,
    pub(super) closing: bool,
    pub(super) live_count: usize,
}

impl SessionShared {
    pub(super) fn emit(&self, ev: ScreenshotEvent) {
        let _ = self.tx.send(ev);
        unsafe { let _ = PostMessageW(Some(self.parent_hwnd), self.parent_msg, WPARAM(0), LPARAM(0)); }
    }
}

pub(super) struct ShotOverlay {
    pub(super) hwnd: HWND,
    pub(super) shared: Rc<RefCell<SessionShared>>,
    pub(super) monitor_idx: usize,
    pub(super) monitor_count: usize,
    pub(super) scale: f32,
    pub(super) width_dip: f32,
    pub(super) height_dip: f32,
    pub(super) render: RenderEngine,
    pub(super) bg_art: MediaArtwork,
    pub(super) window_rects: Vec<RectF>,
    pub(super) hovered_window: Option<RectF>,
    pub(super) magnifier: Option<MagnifierPatch>,
    pub(super) selection: Option<RectF>,
    pub(super) crop_undo_stack: Vec<RectF>,
    pub(super) drag_origin: Option<(f32, f32)>,
    pub(super) tool_drag_origin: Option<(f32, f32)>,
    pub(super) dragging_sel: Option<(f32, f32)>,
    pub(super) panning_origin: Option<(f32, f32, f32, f32)>,
    pub(super) editor: ShotEditorModel,
    pub(super) status: String,
    pub(super) last_paint: Option<std::time::Instant>,
}

impl ShotOverlay {
    pub(super) fn paint(&mut self) {
        self.last_paint = Some(std::time::Instant::now());
        let (is_active, ocr_mode) = {
            let s = self.shared.borrow();
            (s.active_idx == self.monitor_idx, s.ocr_mode)
        };
        let st = ScreenshotViewState {
            width_dip: self.width_dip,
            height_dip: self.height_dip,
            selection: self.selection,
            editor: &self.editor,
            status: &self.status,
            hovered_window: self.hovered_window,
            ocr_mode,
            monitor_idx: self.monitor_idx,
            monitor_count: self.monitor_count,
            is_active_monitor: is_active,
            magnifier: self.magnifier.as_ref(),
        };
        let _ = self.render.render_screenshot(Some(&self.bg_art), &st, false);
    }

    pub(super) fn repaint_sibling(hwnd: HWND) {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ShotOverlay;
        if !ptr.is_null() {
            unsafe { (*ptr).paint() };
        }
    }

    pub(super) fn screen_to_canvas(&self, sx: f32, sy: f32) -> (f32, f32) {
        if self.selection.is_none() {
            return (sx, sy);
        }
        let z = self.editor.zoom.clamp(0.5, 4.0);
        ((sx - self.editor.pan.0) / z, (sy - self.editor.pan.1) / z)
    }

    pub(super) fn clamp_pan(&mut self) {
        let z = self.editor.zoom.clamp(0.5, 4.0);
        self.editor.zoom = z;
        if (z - 1.0).abs() < 0.02 {
            self.editor.zoom = 1.0;
            self.editor.pan = (0.0, 0.0);
            return;
        }
        let span_x = self.width_dip * (1.0 - z);
        let span_y = self.height_dip * (1.0 - z);
        let lo_x = span_x.min(0.0) - 48.0;
        let hi_x = span_x.max(0.0) + 48.0;
        let lo_y = span_y.min(0.0) - 48.0;
        let hi_y = span_y.max(0.0) + 48.0;
        self.editor.pan.0 = self.editor.pan.0.clamp(lo_x, hi_x);
        self.editor.pan.1 = self.editor.pan.1.clamp(lo_y, hi_y);
    }
}

/// Manages one simultaneous overlay HWND per monitor (0 MB once dismissed).
pub struct ScreenshotWindow {
    shared: Rc<RefCell<SessionShared>>,
}

impl ScreenshotWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        parent_hwnd: HWND,
        parent_msg: u32,
        tx: Sender<ScreenshotEvent>,
        monitors: Vec<MonitorMetrics>,
        initial_idx: usize,
        shared_gpu: &SharedGraphics,
        demo_mode: bool,
    ) -> Result<Self> {
        if monitors.is_empty() {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        }
        let count = monitors.len();
        let active_idx = initial_idx.min(count.saturating_sub(1));
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandNativeScreenshotWin");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc::shot_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_CROSS).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        let shared = Rc::new(RefCell::new(SessionShared {
            parent_hwnd,
            parent_msg,
            tx,
            hwnds: Vec::with_capacity(count),
            active_idx,
            ocr_mode: false,
            closing: false,
            live_count: 0,
        }));

        let target_monitors: Vec<(usize, MonitorMetrics)> = if demo_mode {
            vec![(active_idx, monitors[active_idx])]
        } else {
            monitors.into_iter().enumerate().collect()
        };

        let mut focus_hwnd = HWND::default();
        for (idx, mon) in target_monitors {
            let screen = mon.screen;
            let scale = mon.scale.max(0.5);
            let (cw, ch, pbgra) = capture_screen_pbgra(screen).unwrap_or_else(|| {
                let w = screen.width.max(1) as u32;
                let h = screen.height.max(1) as u32;
                (w, h, vec![20u8; (w * h * 4) as usize])
            });
            let window_rects = enumerate_visible_windows_for_screen(screen, scale);
            let hwnd = match unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                    class_name,
                    w!("Ailand Captura"),
                    WS_POPUP,
                    screen.left, screen.top, screen.width, screen.height,
                    None, Some(HMENU::default()), Some(hinstance.into()), None,
                )
            } {
                Ok(h) => h,
                Err(e) => {
                    dismiss_all_overlays(&shared);
                    return Err(e);
                }
            };
            let render = match RenderEngine::new_shared(
                shared_gpu, hwnd, screen.width as u32, screen.height as u32, mon.dpi, ailand_core::ThemeId::OledPure, false,
            ) {
                Ok(r) => r,
                Err(e) => {
                    unsafe { let _ = DestroyWindow(hwnd); }
                    dismiss_all_overlays(&shared);
                    return Err(e);
                }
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
            } else {
                None
            };
            {
                let mut s = shared.borrow_mut();
                s.hwnds.push(hwnd);
                s.live_count += 1;
            }
            let mut ov = Box::new(ShotOverlay {
                hwnd,
                shared: Rc::clone(&shared),
                monitor_idx: idx,
                monitor_count: count,
                scale,
                width_dip,
                height_dip,
                render,
                bg_art: MediaArtwork { id: 99_900 + idx as u64, width: cw, height: ch, pbgra },
                window_rects,
                hovered_window: None,
                magnifier: None,
                selection,
                crop_undo_stack: Vec::new(),
                drag_origin: None,
                tool_drag_origin: None,
                dragging_sel: None,
                panning_origin: None,
                editor,
                status: String::from("Clic: capturar pantalla · Arrastra: región · Ctrl+Rueda: zoom · C: gotero"),
                last_paint: None,
            });
            ov.paint();
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(ov) as isize);
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            if idx == active_idx || focus_hwnd.0.is_null() {
                focus_hwnd = hwnd;
            }
        }
        if !focus_hwnd.0.is_null() {
            unsafe { let _ = SetForegroundWindow(focus_hwnd); }
        }
        Ok(Self { shared })
    }

    pub fn close(self) {
        dismiss_all_overlays(&self.shared);
    }
}

pub(super) fn dismiss_all_overlays(shared: &Rc<RefCell<SessionShared>>) {
    let hwnds: Vec<HWND> = {
        let mut s = shared.borrow_mut();
        if s.closing {
            return;
        }
        s.closing = true;
        s.hwnds.clone()
    };
    for h in hwnds {
        unsafe { let _ = DestroyWindow(h); }
    }
}

pub(super) fn dismiss_sibling_overlays(shared: &Rc<RefCell<SessionShared>>, keep_hwnd: HWND) {
    let siblings: Vec<HWND> = {
        let mut s = shared.borrow_mut();
        let out: Vec<HWND> = s.hwnds.iter().copied().filter(|&h| h != keep_hwnd).collect();
        s.hwnds.retain(|&h| h == keep_hwnd);
        out
    };
    for h in siblings {
        unsafe { let _ = DestroyWindow(h); }
    }
}
