//! Lazy frameless floating Quick Ask window (0 MB when closed).
//! Combines instant offline converter/math, zero-RAM local shortcut search,
//! and streaming Gemini SSE via `winhttp.dll` with DPAPI-protected API key.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use ailand_core::{evaluate_quick_query, QuickCalcResult, ScreenRect, ThemeId};
use ailand_productivity::{
    search_local_shortcuts, spawn_gemini_sse, ClipboardService, GeminiStreamEvent, ShelfPasteData,
    ShelfService,
};
use ailand_render::{
    hit_test_quick_ask, QuickAskAction, QuickAskHitItem, QuickAskViewState, RenderBackend,
    RenderEngine, QUICK_ASK_H, QUICK_ASK_W,
};
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, IDC_ARROW, SW_SHOW, WM_APP, WM_CHAR, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

const WM_QA_STREAM: u32 = WM_APP + 41;
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_UP: usize = 0x26;
const VK_DOWN: usize = 0x28;
const VK_C: usize = 0x43;
const VK_V: usize = 0x56;

pub enum QuickAskEvent {
    Closed,
    CopyText(String),
}

struct QuickAskState {
    hwnd: HWND,
    parent_hwnd: HWND,
    parent_msg: u32,
    tx: Sender<QuickAskEvent>,
    scale: f32,
    theme: ThemeId,
    render: RenderEngine,
    query: String,
    calc: Option<QuickCalcResult>,
    local_hits: Vec<QuickAskHitItem>,
    selected_hit: usize,
    gemini_key: Option<String>,
    ai_text: String,
    ai_loading: bool,
    ai_error: String,
    status: String,
    sse_rx: Option<Receiver<GeminiStreamEvent>>,
    sse_cancel: Arc<AtomicBool>,
}

impl QuickAskState {
    fn recompute(&mut self) {
        self.calc = evaluate_quick_query(&self.query);
        self.local_hits = search_local_shortcuts(&self.query, 4)
            .into_iter()
            .map(|h| QuickAskHitItem {
                name: h.name,
                subtitle: h.subtitle,
                path: h.path,
            })
            .collect();
        self.selected_hit = 0;
        self.ai_text.clear();
        self.ai_error.clear();
        self.ai_loading = false;
        self.cancel_stream();
    }

    fn cancel_stream(&mut self) {
        self.sse_cancel.store(true, Ordering::Relaxed);
        self.sse_rx = None;
    }

    fn trigger_gemini(&mut self) {
        let prompt = self.query.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let Some(key) = self.gemini_key.clone().filter(|k| !k.trim().is_empty()) else {
            self.ai_error = "Configura tu Gemini API Key en Configuración → Integraciones.".into();
            self.ai_loading = false;
            self.paint();
            return;
        };
        self.cancel_stream();
        self.sse_cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.sse_rx = Some(rx);
        self.ai_text.clear();
        self.ai_error.clear();
        self.ai_loading = true;
        self.status = "Streaming desde Gemini…".into();
        spawn_gemini_sse(
            key,
            prompt,
            Arc::clone(&self.sse_cancel),
            tx,
            self.hwnd.0 as isize,
            WM_QA_STREAM,
        );
        self.paint();
    }

    fn on_stream_event(&mut self) {
        let evs: Vec<GeminiStreamEvent> = match self.sse_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in evs {
            match ev {
                GeminiStreamEvent::Chunk(s) => {
                    self.ai_text.push_str(&s);
                    if self.ai_text.len() > 2400 {
                        self.ai_text.truncate(2400);
                    }
                }
                GeminiStreamEvent::Done => {
                    self.ai_loading = false;
                    self.sse_rx = None;
                    self.status = "Listo · Ctrl+C para copiar".into();
                }
                GeminiStreamEvent::Error(e) => {
                    self.ai_loading = false;
                    self.sse_rx = None;
                    self.ai_error = e;
                    self.status.clear();
                }
            }
        }
        self.paint();
    }

    fn copy_best(&mut self) {
        let text = if !self.ai_text.is_empty() {
            self.ai_text.clone()
        } else if let Some(ref c) = self.calc {
            c.copy_value.clone()
        } else {
            return;
        };
        let _ = self.tx.send(QuickAskEvent::CopyText(text));
        unsafe {
            let _ = PostMessageW(Some(self.parent_hwnd), self.parent_msg, WPARAM(0), LPARAM(0));
        }
        self.status = "Copiado al portapapeles".into();
        self.paint();
    }

    fn paint(&mut self) {
        let view = QuickAskViewState {
            theme: self.theme,
            query: &self.query,
            calc: self.calc.as_ref(),
            local_hits: &self.local_hits,
            selected_hit: self.selected_hit,
            ai_text: &self.ai_text,
            ai_loading: self.ai_loading,
            ai_error: &self.ai_error,
            status: &self.status,
            gemini_configured: self.gemini_key.is_some(),
        };
        let _ = self.render.render_quick_ask(&view, false);
    }

    fn view_snapshot(&self) -> QuickAskViewState<'_> {
        QuickAskViewState {
            theme: self.theme,
            query: &self.query,
            calc: self.calc.as_ref(),
            local_hits: &self.local_hits,
            selected_hit: self.selected_hit,
            ai_text: &self.ai_text,
            ai_loading: self.ai_loading,
            ai_error: &self.ai_error,
            status: &self.status,
            gemini_configured: self.gemini_key.is_some(),
        }
    }

    fn close_self(&mut self) {
        self.cancel_stream();
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

pub struct QuickAskWindow {
    hwnd: HWND,
}

impl QuickAskWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        parent_hwnd: HWND,
        parent_msg: u32,
        tx: Sender<QuickAskEvent>,
        screen: ScreenRect,
        dpi: f32,
        scale: f32,
        backend: RenderBackend,
        theme: ThemeId,
        gemini_key: Option<String>,
        initial_query: &str,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("AilandQuickAskWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(qa_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }

        let phys_w = (QUICK_ASK_W * scale).round() as i32;
        let phys_h = (QUICK_ASK_H * scale).round() as i32;
        let x = screen.left + (screen.width - phys_w) / 2;
        let y = screen.top + (screen.height / 5);

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("Ailand Quick Ask"),
                WS_POPUP,
                x,
                y,
                phys_w,
                phys_h,
                None,
                Some(HMENU::default()),
                Some(hinstance.into()),
                None,
            )?
        };
        let use_backdrop = BOOL::from(true);
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&use_backdrop as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
        }
        let render = RenderEngine::new(hwnd, phys_w as u32, phys_h as u32, dpi, theme, backend)?;
        let mut st = Box::new(QuickAskState {
            hwnd,
            parent_hwnd,
            parent_msg,
            tx,
            scale,
            theme,
            render,
            query: initial_query.to_string(),
            calc: None,
            local_hits: Vec::new(),
            selected_hit: 0,
            gemini_key,
            ai_text: String::new(),
            ai_loading: false,
            ai_error: String::new(),
            status: String::from("Esc cerrar · Enter preguntar o abrir"),
            sse_rx: None,
            sse_cancel: Arc::new(AtomicBool::new(false)),
        });
        if !st.query.is_empty() {
            st.recompute();
        }
        st.paint();
        let ptr: *mut QuickAskState = Box::into_raw(st);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { hwnd })
    }

    pub fn focus(&self) {
        unsafe { let _ = SetForegroundWindow(self.hwnd); }
    }

    pub fn close(self) {
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

unsafe extern "system" fn qa_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut QuickAskState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_QA_STREAM => {
                st.on_stream_event();
                return LRESULT(0);
            }
            WM_CHAR => {
                let ch = wparam.0 as u16;
                if ch >= 0x20 && ch != 0x7F {
                    if let Some(c) = char::from_u32(ch as u32) {
                        if st.query.len() < 180 {
                            st.query.push(c);
                            st.recompute();
                            st.paint();
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                match wparam.0 {
                    VK_ESCAPE => {
                        st.close_self();
                        return LRESULT(0);
                    }
                    VK_BACK => {
                        st.query.pop();
                        st.recompute();
                        st.paint();
                        return LRESULT(0);
                    }
                    VK_UP if !st.local_hits.is_empty() => {
                        st.selected_hit = st.selected_hit.saturating_sub(1);
                        st.paint();
                        return LRESULT(0);
                    }
                    VK_DOWN if !st.local_hits.is_empty() => {
                        st.selected_hit = (st.selected_hit + 1).min(st.local_hits.len().saturating_sub(1));
                        st.paint();
                        return LRESULT(0);
                    }
                    VK_C if ctrl => {
                        st.copy_best();
                        return LRESULT(0);
                    }
                    VK_V if ctrl => {
                        if let Some(ShelfPasteData::Text(t)) = ClipboardService::read_clipboard_for_shelf(hwnd) {
                            let clean = t.trim().chars().take(160).collect::<String>();
                            st.query.push_str(&clean);
                            st.recompute();
                            st.paint();
                        }
                        return LRESULT(0);
                    }
                    VK_RETURN => {
                        if st.calc.is_some() {
                            st.copy_best();
                        } else if !st.local_hits.is_empty() && st.ai_text.is_empty() {
                            let path = st.local_hits[st.selected_hit].path.clone();
                            ShelfService::open_item(&path);
                            st.close_self();
                        } else {
                            st.trigger_gemini();
                        }
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            WM_LBUTTONUP => {
                let px = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let act = hit_test_quick_ask(&st.view_snapshot(), px, py);
                if let Some(a) = act {
                    match a {
                        QuickAskAction::Close => st.close_self(),
                        QuickAskAction::AskGemini => st.trigger_gemini(),
                        QuickAskAction::CopyResult => st.copy_best(),
                        QuickAskAction::OpenLocal(i) => {
                            if let Some(h) = st.local_hits.get(i) {
                                ShelfService::open_item(&h.path);
                                st.close_self();
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let mut boxed = unsafe { Box::from_raw(ptr) };
                boxed.cancel_stream();
                let parent = boxed.parent_hwnd;
                let pmsg = boxed.parent_msg;
                let _ = boxed.tx.send(QuickAskEvent::Closed);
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
