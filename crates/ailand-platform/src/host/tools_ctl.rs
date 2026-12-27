//! Lazy Phase D tool controllers: Quick Ask (0 MB closed), Screenshot + WinRT OCR (0 MB closed),
//! and on-demand GitHub Releases auto-updater check.

use std::sync::mpsc;

use ailand_core::{HubTab, ToastKind};
use ailand_gaming::copy_otp_excluded;
use ailand_productivity::check_github_release;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::quick_ask_win::{QuickAskEvent, QuickAskWindow};
use crate::screenshot_win::{ScreenshotEvent, ScreenshotWindow};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_QUICK_ASK, WM_APP_SCREENSHOT};

const SECRET_GEMINI_KEY: &str = "gemini_api_key";

impl AppState {
    pub(super) fn open_quick_ask(&mut self, initial_query: &str) {
        if let Some(ref qa) = self.quick_ask_win {
            qa.focus();
            return;
        }
        let gemini_key = self
            .ensure_storage()
            .and_then(|db| db.get_secret(SECRET_GEMINI_KEY));
        let (tx, rx) = mpsc::channel();
        if let Ok(qa) = QuickAskWindow::open(
            self.hwnd,
            WM_APP_QUICK_ASK,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
            self.model.theme,
            gemini_key,
            initial_query,
        ) {
            self.quick_ask_win = Some(qa);
            self.quick_ask_rx = Some(rx);
        }
    }

    pub(super) fn on_quick_ask_events(&mut self) {
        let evs: Vec<QuickAskEvent> = match self.quick_ask_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in evs {
            match ev {
                QuickAskEvent::Closed => {
                    self.quick_ask_win = None;
                    self.quick_ask_rx = None;
                    self.trim_idle_resources();
                }
                QuickAskEvent::CopyText(txt) => {
                    let _ = copy_otp_excluded(self.hwnd, &txt);
                }
            }
        }
    }

    pub(super) fn open_screenshot_overlay(&mut self) {
        if self.screenshot_win.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        if let Ok(sw) = ScreenshotWindow::open(
            self.hwnd,
            WM_APP_SCREENSHOT,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
        ) {
            self.screenshot_win = Some(sw);
            self.screenshot_rx = Some(rx);
        } else {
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
                    self.trim_idle_resources();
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
                ScreenshotEvent::CopyPng(png) => {
                    if let Some(item) = self.shelf.add_png_image(&png, "CapturaTmp") {
                        self.sync_shelf_items();
                        self.trigger_toast_kind(
                            "Captura lista",
                            "Guardada en Estante para arrastrar",
                            2.4,
                            ToastKind::Info,
                            None,
                            Some(item.path),
                        );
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
