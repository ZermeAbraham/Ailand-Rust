//! Lazy Screenshot + WinRT OCR overlay controller and on-demand GitHub Releases updater check.

use std::sync::mpsc;

use ailand_core::{HubTab, ToastKind};
use ailand_gaming::write_clipboard_text_plain;
use ailand_productivity::check_github_release;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};

use crate::screenshot::{PinImageWindow, ScreenshotEvent, ScreenshotWindow};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_SCREENSHOT};

impl AppState {
    pub(super) fn open_screenshot_overlay(&mut self) {
        self.open_screenshot_overlay_mode(false);
    }

    pub(super) fn open_screenshot_overlay_mode(&mut self, demo_mode: bool) {
        if self.screenshot_win.is_some() || self.shot_delay_armed {
            return;
        }
        if demo_mode {
            self.launch_screenshot_overlays_now(true);
            return;
        }
        // Hide the island and wait 150 ms so DWM finishes compositing before BitBlt.
        unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
        self.arm_shot_delay();
    }

    pub(super) fn launch_screenshot_overlays_now(&mut self, demo_mode: bool) {
        if self.screenshot_win.is_some() {
            return;
        }
        let monitors = crate::monitor::enumerate_monitors();
        let cur = crate::monitor::monitor_under_cursor();
        let initial_idx = monitors
            .iter()
            .position(|m| m.screen.left == cur.screen.left && m.screen.top == cur.screen.top)
            .unwrap_or(0);
        if self.screenshot_tx.is_none() || self.screenshot_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.screenshot_tx = Some(tx);
            self.screenshot_rx = Some(rx);
        }
        let Some(tx) = self.screenshot_tx.clone() else {
            return;
        };
        let shared_gpu = self.render.shared_graphics();
        if let Ok(sw) = ScreenshotWindow::open(
            self.hwnd, WM_APP_SCREENSHOT, tx, monitors, initial_idx, &shared_gpu, demo_mode,
        ) {
            self.screenshot_win = Some(sw);
        } else {
            self.maybe_drop_screenshot_channel();
            if !self.model.in_game_hidden {
                unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
            }
            self.trigger_toast("Captura", "No se pudo capturar la pantalla", 2.2);
        }
    }

    fn maybe_drop_screenshot_channel(&mut self) {
        if self.screenshot_win.is_none() && self.pin_windows.is_empty() && self.ocr_in_flight == 0 {
            self.screenshot_tx = None;
            self.screenshot_rx = None;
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
                    if !self.model.in_game_hidden {
                        unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
                    }
                    self.maybe_drop_screenshot_channel();
                    if !self.anim_timer_active {
                        let empty_ws = !(self.model.media.has_media && self.model.media.is_playing);
                        self.trim_idle_resources_with_ws(empty_ws);
                    } else {
                        crate::memory::compact_heaps();
                        self.pending_post_lazy_trim = true;
                    }
                }
                ScreenshotEvent::PinClosed(id) => {
                    self.pin_windows.retain(|p| p.id() != id);
                    self.maybe_drop_screenshot_channel();
                    if self.pin_windows.is_empty() && self.screenshot_win.is_none() {
                        if !self.anim_timer_active {
                            let empty_ws = !(self.model.media.has_media && self.model.media.is_playing);
                            self.trim_idle_resources_with_ws(empty_ws);
                        } else {
                            crate::memory::compact_heaps();
                            self.pending_post_lazy_trim = true;
                        }
                    }
                }
                ScreenshotEvent::ColorPicked { hex, rgb } => {
                    let _ = write_clipboard_text_plain(self.hwnd, &hex);
                    if !self.model.in_game_hidden {
                        unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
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
                ScreenshotEvent::OcrRequest { width, height, pbgra } => {
                    if self.ocr_in_flight >= 1 {
                        self.trigger_toast("OCR", "Procesando OCR anterior…", 1.8);
                        continue;
                    }
                    if let Some(tx) = self.screenshot_tx.clone() {
                        let hwnd_raw = self.hwnd.0 as isize;
                        let spawned = std::thread::Builder::new()
                            .name("ailand-ocr".into())
                            .stack_size(256 * 1024)
                            .spawn(move || {
                                let res = crate::services::recognize_pbgra_ocr(width, height, &pbgra);
                                let _ = tx.send(ScreenshotEvent::OcrReady(res));
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(HWND(hwnd_raw as *mut _)), WM_APP_SCREENSHOT, WPARAM(0), LPARAM(0),
                                    );
                                }
                            });
                        if spawned.is_ok() {
                            self.ocr_in_flight = self.ocr_in_flight.saturating_add(1);
                        } else {
                            self.trigger_toast("Error OCR", "No se pudo iniciar el hilo OCR", 2.4);
                        }
                    }
                }
                ScreenshotEvent::OcrReady(res) => {
                    self.ocr_in_flight = self.ocr_in_flight.saturating_sub(1);
                    self.maybe_drop_screenshot_channel();
                    match res {
                        Ok(text) if !text.is_empty() => {
                            let _ = write_clipboard_text_plain(self.hwnd, &text);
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
                    }
                }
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
                    if self.pin_windows.len() >= 8 {
                        let oldest = self.pin_windows.remove(0);
                        oldest.close();
                    }
                    let pin_id = self.next_pin_id;
                    self.next_pin_id = self.next_pin_id.wrapping_add(1);
                    if let Some(tx) = self.screenshot_tx.clone() {
                        let mon = crate::monitor::monitor_under_cursor();
                        let shared_gpu = self.render.shared_graphics();
                        if let Ok(pin) = PinImageWindow::open(
                            pin_id, self.hwnd, WM_APP_SCREENSHOT, tx, mon.screen, mon.dpi,
                            mon.scale, &shared_gpu, width, height, pbgra,
                        ) {
                            self.pin_windows.push(pin);
                            self.trigger_toast("Imagen fijada", "Arrastra · Rueda zoom · Doble clic cierra", 2.6);
                        }
                    }
                }
                ScreenshotEvent::SavePng { png, path } => {
                    let tx = self.async_tx.clone();
                    let hwnd_raw = self.hwnd.0 as isize;
                    let _ = std::thread::Builder::new()
                        .name("ailand-shot-save".into())
                        .stack_size(256 * 1024)
                        .spawn(move || {
                            let name = path
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "captura.png".into());
                            let (title, body) = if std::fs::write(&path, &png).is_ok() {
                                ("Captura guardada".into(), format!("{name} · Copiada al portapapeles"))
                            } else {
                                ("Captura".into(), "Error al guardar el archivo PNG".into())
                            };
                            let _ = tx.send(AsyncToast::Show { title, body, tv_state: None });
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                                );
                            }
                        });
                }
            }
        }
    }

    pub(super) fn spawn_check_updates(&self) {
        if self
            .update_check_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let busy = std::sync::Arc::clone(&self.update_check_in_flight);
        let busy_err = std::sync::Arc::clone(&self.update_check_in_flight);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-updater".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                struct ResetGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);
                impl Drop for ResetGuard {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::Release);
                    }
                }
                let _g = ResetGuard(busy);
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
                let _ = tx.send(AsyncToast::Show { title, body, tv_state: None });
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
