//! Clipboard timed incognito, inline search focus (`WS_EX_NOACTIVATE` toggle),
//! and background safe ZIP extraction (`ailand-shelf-unzip`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ailand_core::{HubTab, IslandState};
use ailand_productivity::extract_zip_safely_with_progress;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    GWL_EXSTYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    WS_EX_NOACTIVATE,
};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST};

impl AppState {
    pub(super) fn check_incognito_expiry(&mut self) {
        if (self.clipboard_incognito_mode == 1 || self.clipboard_incognito_mode == 2)
            && self
                .clipboard_incognito_until
                .is_some_and(|t| Instant::now() >= t)
        {
            self.clipboard_incognito_mode = 0;
            self.clipboard_incognito_until = None;
            if self.clipboard.is_incognito() {
                self.clipboard.toggle_incognito();
            }
            self.model.clipboard_incognito = false;
            self.model.clipboard_incognito_label = String::from("Incógnito");
        }
    }

    pub(super) fn cycle_clipboard_incognito(&mut self) {
        self.clipboard_incognito_mode = (self.clipboard_incognito_mode + 1) % 4;
        let (on, dur, label) = match self.clipboard_incognito_mode {
            1 => (true, Some(Duration::from_secs(15 * 60)), "Inc. 15m"),
            2 => (true, Some(Duration::from_secs(30 * 60)), "Inc. 30m"),
            3 => (true, None, "Siempre"),
            _ => (false, None, "Incógnito"),
        };
        if self.clipboard.is_incognito() != on {
            self.clipboard.toggle_incognito();
        }
        self.clipboard_incognito_until = dur.map(|d| Instant::now() + d);
        self.model.clipboard_incognito = on;
        self.model.clipboard_incognito_label = String::from(label);
    }

    pub(super) fn set_clipboard_search_focus(&mut self, active: bool) {
        self.model.clipboard_search_active = active;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if active {
                ex & !(WS_EX_NOACTIVATE.0 as isize)
            } else {
                ex | (WS_EX_NOACTIVATE.0 as isize)
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            if active {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub(super) fn toggle_clipboard_search(&mut self) {
        if self.model.clipboard_search_active {
            self.set_clipboard_search_focus(false);
        } else {
            self.set_clipboard_search_focus(true);
        }
    }

    pub(super) fn on_clipboard_search_char(&mut self, ch_raw: usize) {
        if self.model.state != IslandState::Expanded || self.model.active_tab != HubTab::Clipboard {
            return;
        }
        let Some(ch) = char::from_u32(ch_raw as u32) else { return };
        if ch.is_control() {
            return;
        }
        if self.model.clipboard_search.chars().count() < 32 {
            self.model.clipboard_search.push(ch);
            self.model.clipboard_scroll = 0;
            self.reload_clipboard_list();
            self.render_now(false);
        }
    }

    pub(super) fn on_clipboard_search_key(&mut self, vk: usize) {
        match vk {
            0x1B => {
                // Esc: clear query or exit search
                if !self.model.clipboard_search.is_empty() {
                    self.model.clipboard_search.clear();
                    self.model.clipboard_scroll = 0;
                    self.reload_clipboard_list();
                }
                self.set_clipboard_search_focus(false);
                self.render_now(false);
            }
            0x0D => {
                // Enter: finish typing and keep filter applied
                self.set_clipboard_search_focus(false);
                self.render_now(false);
            }
            0x08 => {
                // Backspace
                self.model.clipboard_search.pop();
                self.model.clipboard_scroll = 0;
                self.reload_clipboard_list();
                self.render_now(false);
            }
            _ => {}
        }
    }

    pub(super) fn spawn_shelf_unzip(&mut self, vis_idx: usize) {
        let abs_idx = self.model.shelf_scroll + vis_idx;
        let Some(item) = self.model.shelf_items.get(abs_idx).cloned() else {
            return;
        };
        let zip_path = PathBuf::from(&item.path);
        if !zip_path.is_file() {
            self.trigger_toast("Estante", "Archivo ZIP no encontrado", 2.4);
            return;
        }
        if self
            .zip_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            self.trigger_toast("Estante", "Ya hay una operación ZIP en curso", 2.0);
            return;
        }
        let busy = std::sync::Arc::clone(&self.zip_in_flight);
        let busy_err = std::sync::Arc::clone(&self.zip_in_flight);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        self.set_internal_live_activity("Extrayendo ZIP", Some(0), 120);
        self.trigger_toast("Estante", "Extrayendo ZIP de forma segura…", 2.0);
        let spawned = std::thread::Builder::new()
            .name("ailand-shelf-unzip".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                struct ResetGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);
                impl Drop for ResetGuard {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::Release);
                    }
                }
                let _g = ResetGuard(busy);
                let tx_prog = tx.clone();
                let mut on_prog = |pct: u8| {
                    let _ = tx_prog.send(AsyncToast::LiveProgress {
                        title: "Extrayendo ZIP".into(),
                        progress: Some(pct),
                        ttl_secs: 60,
                    });
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                        );
                    }
                };
                let res = extract_zip_safely_with_progress(&zip_path, None, &mut on_prog);
                let _ = tx.send(AsyncToast::LiveClear);
                let msg = match res {
                    Ok((dir, n)) => {
                        ailand_productivity::ShelfService::open_item(&dir.to_string_lossy());
                        AsyncToast::Show {
                            title: "ZIP extraído".into(),
                            body: format!("{n} archivo(s) en {}", dir.file_name().and_then(|s| s.to_str()).unwrap_or("carpeta")),
                            tv_state: None,
                        }
                    }
                    Err(e) => AsyncToast::Show {
                        title: "Error al extraer".into(),
                        body: e,
                        tv_state: None,
                    },
                };
                let _ = tx.send(msg);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                    );
                }
            });
        if spawned.is_err() {
            busy_err.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}
