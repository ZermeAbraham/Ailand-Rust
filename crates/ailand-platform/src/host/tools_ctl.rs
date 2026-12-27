//! In-island Quick Ask controller (`IslandState::QuickAsk` — zero extra windows, 0 MB closed),
//! lazy Screenshot + WinRT OCR overlay controller, and on-demand GitHub Releases updater check.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use ailand_core::{evaluate_quick_query, HubTab, IslandState, QuickAskHit, ToastKind};
use ailand_gaming::copy_otp_excluded;
use ailand_productivity::{
    check_github_release, search_local_shortcuts, spawn_gemini_sse, GeminiStreamEvent, ShelfService,
};
use ailand_render::QuickAskHitAction;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    GWL_EXSTYLE, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
};

use crate::screenshot::{PinImageWindow, ScreenshotEvent, ScreenshotWindow};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_QUICK_ASK, WM_APP_SCREENSHOT};

const SECRET_GEMINI_KEY: &str = "gemini_api_key";
const CF_UNICODETEXT: u32 = 13;
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_UP: usize = 0x26;
const VK_DOWN: usize = 0x28;
const VK_C: usize = 0x43;
const VK_V: usize = 0x56;

fn read_clipboard_text_simple(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT).ok();
        let out = h.and_then(|handle| {
            let mem = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(mem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 512 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        out
    }
}

impl AppState {
    // ── Integrated Quick Ask (`IslandState::QuickAsk`) ───────────────────────

    pub(super) fn toggle_quick_ask(&mut self, initial_query: &str) {
        if self.model.state == IslandState::QuickAsk {
            self.close_quick_ask();
        } else {
            self.open_quick_ask(initial_query);
        }
    }

    pub(super) fn open_quick_ask(&mut self, initial_query: &str) {
        if self.model.in_game_hidden {
            self.model.in_game_hidden = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        let key = if self.demo_mode {
            None
        } else {
            self.ensure_storage()
                .and_then(|db| db.get_secret(SECRET_GEMINI_KEY))
        };
        let has_key = key.as_ref().is_some_and(|k| !k.trim().is_empty());
        self.quick_ask_api_key = key;
        self.quick_ask_was_active = false;
        self.cancel_quick_ask_stream();

        self.model.quick_ask.reset();
        self.model.quick_ask.gemini_configured = has_key;
        self.model.quick_ask.query = initial_query.to_string();
        self.model.quick_ask.status = String::from("Esc cerrar · Enter preguntar o abrir");
        self.recompute_quick_ask_local();

        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.transition_to(IslandState::QuickAsk);
    }

    pub(super) fn on_exiting_quick_ask(&mut self) {
        self.cancel_quick_ask_stream();
        self.quick_ask_api_key = None;
        self.quick_ask_was_active = false;
        self.model.release_quick_ask_resources();
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 as isize));
        }
        self.trim_idle_resources();
    }

    pub(super) fn close_quick_ask(&mut self) {
        if self.model.state != IslandState::QuickAsk {
            return;
        }
        let back = self.idle_return_state();
        self.transition_to(back);
    }

    fn cancel_quick_ask_stream(&mut self) {
        if let Some(c) = self.quick_ask_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.quick_ask_ai_rx = None;
    }

    fn recompute_quick_ask_local(&mut self) {
        let q = self.model.quick_ask.query.trim().to_string();
        self.model.quick_ask.calc = evaluate_quick_query(&q);
        self.model.quick_ask.ai_error.clear();
        self.model.quick_ask.ai_text.clear();
        self.model.quick_ask.selected_hit = 0;
        if q.len() >= 2 && self.model.quick_ask.calc.is_none() && !self.demo_mode {
            self.model.quick_ask.local_hits = search_local_shortcuts(&q, 5)
                .into_iter()
                .map(|h| QuickAskHit {
                    name: h.name,
                    subtitle: h.subtitle,
                    path: h.path,
                })
                .collect();
        } else {
            self.model.quick_ask.local_hits.clear();
        }
    }

    fn copy_quick_ask_result(&mut self) {
        let payload = if !self.model.quick_ask.ai_text.is_empty() {
            Some(self.model.quick_ask.ai_text.clone())
        } else {
            self.model.quick_ask.calc.as_ref().map(|c| c.copy_value.clone())
        };
        if let Some(txt) = payload {
            let _ = copy_otp_excluded(self.hwnd, &txt);
            self.model.quick_ask.status = String::from("Copiado al portapapeles");
            let _ = self.render.render(&self.model, false);
        }
    }

    fn start_quick_ask_gemini(&mut self) {
        let prompt = self.model.quick_ask.query.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        if self.quick_ask_api_key.as_deref().is_none_or(|k| k.trim().is_empty()) && !self.demo_mode
        {
            self.quick_ask_api_key = self
                .ensure_storage()
                .and_then(|db| db.get_secret(SECRET_GEMINI_KEY));
            self.model.quick_ask.gemini_configured = self
                .quick_ask_api_key
                .as_ref()
                .is_some_and(|k| !k.trim().is_empty());
        }
        let Some(key) = self.quick_ask_api_key.clone().filter(|k| !k.trim().is_empty()) else {
            self.model.quick_ask.ai_error =
                "Configura tu Gemini API Key en Ajustes → Integraciones.".into();
            self.model.quick_ask.status = String::from("Falta Gemini API Key");
            let _ = self.render.render(&self.model, false);
            return;
        };
        self.cancel_quick_ask_stream();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.quick_ask_cancel = Some(Arc::clone(&cancel));
        self.quick_ask_ai_rx = Some(rx);
        self.model.quick_ask.ai_loading = true;
        self.model.quick_ask.ai_text.clear();
        self.model.quick_ask.ai_error.clear();
        self.model.quick_ask.status = String::from("Consultando Gemini…");
        let _ = self.render.render(&self.model, false);

        spawn_gemini_sse(
            key,
            prompt,
            cancel,
            tx,
            self.hwnd.0 as isize,
            WM_APP_QUICK_ASK,
        );
    }

    pub(super) fn on_quick_ask_ai_events(&mut self) {
        let chunks: Vec<GeminiStreamEvent> = match self.quick_ask_ai_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        if self.model.state != IslandState::QuickAsk {
            return;
        }
        let mut dirty = false;
        for ch in chunks {
            match ch {
                GeminiStreamEvent::Chunk(t) => {
                    self.model.quick_ask.ai_text.push_str(&t);
                    dirty = true;
                }
                GeminiStreamEvent::Done => {
                    self.model.quick_ask.ai_loading = false;
                    self.model.quick_ask.status = String::from("Listo · Ctrl+C para copiar");
                    self.quick_ask_ai_rx = None;
                    self.quick_ask_cancel = None;
                    dirty = true;
                }
                GeminiStreamEvent::Error(e) => {
                    self.model.quick_ask.ai_loading = false;
                    self.model.quick_ask.ai_error = e;
                    self.model.quick_ask.status = String::from("Error de Gemini · ver detalle arriba");
                    self.quick_ask_ai_rx = None;
                    self.quick_ask_cancel = None;
                    dirty = true;
                }
            }
        }
        if dirty {
            let _ = self.render.render(&self.model, false);
        }
    }

    pub(super) fn handle_quick_ask_hit(&mut self, hit: QuickAskHitAction) {
        match hit {
            QuickAskHitAction::Close => self.close_quick_ask(),
            QuickAskHitAction::AskGemini => self.start_quick_ask_gemini(),
            QuickAskHitAction::CopyResult => self.copy_quick_ask_result(),
            QuickAskHitAction::OpenLocal(idx) => {
                if let Some(item) = self.model.quick_ask.local_hits.get(idx).cloned() {
                    ShelfService::open_item(&item.path);
                    self.close_quick_ask();
                }
            }
        }
    }

    pub(super) fn on_quick_ask_char(&mut self, ch_code: usize) {
        if let Some(c) = char::from_u32(ch_code as u32) {
            if !c.is_control() && self.model.quick_ask.query.chars().count() < 220 {
                self.cancel_quick_ask_stream();
                self.model.quick_ask.ai_loading = false;
                self.model.quick_ask.query.push(c);
                self.recompute_quick_ask_local();
                let _ = self.render.render(&self.model, false);
            }
        }
    }

    pub(super) fn on_quick_ask_key_down(&mut self, vk: usize) {
        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
        match vk {
            VK_ESCAPE => self.close_quick_ask(),
            VK_BACK => {
                self.cancel_quick_ask_stream();
                self.model.quick_ask.ai_loading = false;
                self.model.quick_ask.query.pop();
                self.recompute_quick_ask_local();
                let _ = self.render.render(&self.model, false);
            }
            VK_UP => {
                if !self.model.quick_ask.local_hits.is_empty() {
                    self.model.quick_ask.selected_hit =
                        self.model.quick_ask.selected_hit.saturating_sub(1);
                    let _ = self.render.render(&self.model, false);
                }
            }
            VK_DOWN => {
                if !self.model.quick_ask.local_hits.is_empty() {
                    let max_i = self.model.quick_ask.local_hits.len().min(5).saturating_sub(1);
                    self.model.quick_ask.selected_hit =
                        (self.model.quick_ask.selected_hit + 1).min(max_i);
                    let _ = self.render.render(&self.model, false);
                }
            }
            VK_C if ctrl => self.copy_quick_ask_result(),
            VK_V if ctrl => {
                if let Some(txt) = read_clipboard_text_simple(self.hwnd) {
                    let clean: String = txt
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(180)
                        .collect();
                    if !clean.is_empty() {
                        self.cancel_quick_ask_stream();
                        self.model.quick_ask.ai_loading = false;
                        self.model.quick_ask.query.push_str(&clean);
                        self.recompute_quick_ask_local();
                        let _ = self.render.render(&self.model, false);
                    }
                }
            }
            VK_RETURN => {
                if self.model.quick_ask.calc.is_some()
                    && self.model.quick_ask.local_hits.is_empty()
                {
                    self.copy_quick_ask_result();
                } else if !self.model.quick_ask.local_hits.is_empty()
                    && self.model.quick_ask.ai_text.is_empty()
                {
                    let idx = self.model.quick_ask.selected_hit;
                    self.handle_quick_ask_hit(QuickAskHitAction::OpenLocal(idx));
                } else {
                    self.start_quick_ask_gemini();
                }
            }
            _ => {}
        }
    }

    // ── Screenshot + WinRT OCR Overlay ───────────────────────────────────────

    pub(super) fn open_screenshot_overlay(&mut self) {
        self.open_screenshot_overlay_mode(false);
    }

    pub(super) fn open_screenshot_overlay_mode(&mut self, demo_mode: bool) {
        if self.screenshot_win.is_some() {
            return;
        }
        let monitors = crate::monitor::enumerate_monitors();
        let cur = crate::monitor::monitor_under_cursor();
        let initial_idx = monitors
            .iter()
            .position(|m| m.screen.left == cur.screen.left && m.screen.top == cur.screen.top)
            .unwrap_or(0);
        if !demo_mode {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        let (tx, rx) = mpsc::channel();
        if let Ok(sw) = ScreenshotWindow::open(
            self.hwnd,
            WM_APP_SCREENSHOT,
            tx,
            monitors,
            initial_idx,
            self.backend,
            demo_mode,
        ) {
            self.screenshot_win = Some(sw);
            self.screenshot_rx = Some(rx);
        } else {
            if !self.model.in_game_hidden {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
            self.trigger_toast("Captura", "No se pudo capturar la pantalla", 2.2);
        }
    }

    pub(super) fn on_screenshot_events(&mut self) {
        let evs: Vec<ScreenshotEvent> = match self.screenshot_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in evs {
            match ev {
                ScreenshotEvent::Closed => {
                    self.screenshot_win = None;
                    self.screenshot_rx = None;
                    if !self.model.in_game_hidden {
                        unsafe {
                            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                        }
                    }
                    self.trim_idle_resources();
                }
                ScreenshotEvent::ColorPicked { hex, rgb } => {
                    let _ = copy_otp_excluded(self.hwnd, &hex);
                    if !self.model.in_game_hidden {
                        unsafe {
                            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                        }
                    }
                    self.trigger_toast_kind(
                        "Color copiado",
                        &format!("{hex} · Copiado al portapapeles"),
                        3.0,
                        ToastKind::Info,
                        Some(ailand_core::ColorRgba::from_hex(rgb, 1.0)),
                        None,
                    );
                }
                ScreenshotEvent::OcrReady(res) => match res {
                    Ok(text) if !text.is_empty() => {
                        let _ = copy_otp_excluded(self.hwnd, &text);
                        self.trigger_toast_kind(
                            "OCR copiado",
                            &format!("{} caracteres extraídos", text.chars().count()),
                            3.2,
                            ToastKind::Info,
                            None,
                            None,
                        );
                    }
                    Ok(_) => self.trigger_toast("OCR", "No se detectó texto en el área", 2.4),
                    Err(e) => self.trigger_toast("Error OCR", &e, 3.0),
                },
                ScreenshotEvent::SendToShelf(png) => {
                    if self.shelf.add_png_image(&png, "Captura").is_some() {
                        self.demo_mode = false;
                        self.sync_shelf_items();
                        self.model.active_tab = HubTab::Shelf;
                        self.trigger_toast("Estante", "Captura añadida al Estante", 2.4);
                    }
                }
                ScreenshotEvent::CopiedImage => {
                    self.trigger_toast("Captura copiada", "Imagen lista para pegar con Ctrl+V", 2.4);
                }
                ScreenshotEvent::PinImage { width, height, pbgra } => {
                    let key = 80_000 + self.pin_windows.len() as u64;
                    if let Ok(pin) = PinImageWindow::open(
                        self.screen,
                        self.dpi,
                        self.scale,
                        self.backend,
                        width,
                        height,
                        pbgra,
                        key,
                    ) {
                        self.pin_windows.push(pin);
                        self.trigger_toast("Imagen fijada", "Arrastra · Rueda zoom · Doble clic cierra", 2.6);
                    }
                }
                ScreenshotEvent::SavePng { png, path } => {
                    if std::fs::write(&path, &png).is_ok() {
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "captura.png".into());
                        self.trigger_toast_kind(
                            "Captura guardada",
                            &format!("{name} · Clic para abrir"),
                            3.4,
                            ToastKind::Download,
                            None,
                            Some(path.to_string_lossy().into_owned()),
                        );
                    } else {
                        self.trigger_toast("Captura", "Error al guardar el archivo PNG", 2.4);
                    }
                }
            }
        }
    }

    pub(super) fn spawn_check_updates(&self) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("ailand-updater".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (title, body) = match check_github_release() {
                    Ok(info) if info.is_newer => (
                        format!("Actualización {}", info.latest_version),
                        format!("Actual: v{} · Disponible en GitHub Releases", info.current_version),
                    ),
                    Ok(info) => (
                        "Al día".into(),
                        format!("v{} (último release: {})", info.current_version, info.latest_version),
                    ),
                    Err(e) => ("Actualizaciones".into(), e),
                };
                let _ = tx.send(AsyncToast::Show {
                    title,
                    body,
                    tv_state: None,
                });
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_ASYNC_TOAST,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }
}
