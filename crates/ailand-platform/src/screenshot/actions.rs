//! Screenshot overlay editing actions, undoable crop (max 4 snapshots), and export routing.

use ailand_core::{RectF, ShotCmd};
use ailand_productivity::encode_bgra_to_png;
use ailand_render::ShotAction;
use windows::Win32::Foundation::HWND;

use super::capture::sample_magnifier;
use super::export::{crop_and_bake_pbgra, unique_screenshot_path, write_pbgra_to_clipboard_dib};
use super::{ScreenshotEvent, ShotOverlay};

const MAX_CROP_UNDO: usize = 4;

pub(super) enum ShotActOutcome {
    Continue,
    CloseAll,
    FocusMonitor(HWND),
}

impl ShotOverlay {
    pub(super) fn commit_text_edit(&mut self) {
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

    pub(super) fn export_current(&self) -> (u32, u32, Vec<u8>) {
        let sel = self
            .selection
            .unwrap_or(RectF::new(0.0, 0.0, self.width_dip, self.height_dip));
        crop_and_bake_pbgra(&self.bg_art, sel, self.scale, &self.editor)
    }

    pub(super) fn emit_full_monitor_save(&self, rect: RectF) {
        let (w, h, buf) = crop_and_bake_pbgra(&self.bg_art, rect, self.scale, &self.editor);
        let ocr = self.shared.borrow().ocr_mode;
        if ocr {
            self.shared.borrow().emit(ScreenshotEvent::OcrRequest { width: w, height: h, pbgra: buf });
            return;
        }
        let _ = write_pbgra_to_clipboard_dib(self.hwnd, w, h, &buf);
        if let Some(png) = encode_bgra_to_png(w, h, &buf) {
            self.shared.borrow().emit(ScreenshotEvent::SavePng { png, path: unique_screenshot_path() });
        } else {
            self.shared.borrow().emit(ScreenshotEvent::CopiedImage);
        }
    }

    /// Runs an editor or preselect action and returns how `wndproc` should proceed.
    pub(super) fn run_action(&mut self, act: ShotAction) -> ShotActOutcome {
        self.commit_text_edit();
        match act {
            ShotAction::CaptureFullScreen => {
                self.emit_full_monitor_save(RectF::new(0.0, 0.0, self.width_dip, self.height_dip));
                ShotActOutcome::CloseAll
            }
            ShotAction::PickColor => {
                let mag = self.magnifier.clone().unwrap_or_else(|| {
                    sample_magnifier(&self.bg_art, self.scale, self.width_dip * 0.5, self.height_dip * 0.5)
                });
                self.shared.borrow().emit(ScreenshotEvent::ColorPicked { hex: mag.hex, rgb: mag.center_rgb });
                ShotActOutcome::CloseAll
            }
            ShotAction::ToggleOcrMode => {
                {
                    let mut s = self.shared.borrow_mut();
                    s.ocr_mode = !s.ocr_mode;
                }
                self.paint();
                ShotActOutcome::Continue
            }
            ShotAction::NextMonitor => {
                let target = {
                    let mut s = self.shared.borrow_mut();
                    if s.hwnds.len() <= 1 {
                        return ShotActOutcome::Continue;
                    }
                    s.active_idx = (s.active_idx + 1) % s.hwnds.len();
                    s.hwnds[s.active_idx]
                };
                self.paint();
                ShotActOutcome::FocusMonitor(target)
            }
            ShotAction::Tool(t) => {
                self.editor.tool = t;
                self.status = format!("Herramienta: {t:?}");
                self.paint();
                ShotActOutcome::Continue
            }
            ShotAction::ApplyCrop => {
                if let Some(sel) = self.selection {
                    if let Some(next) = self.editor.commit_crop(sel) {
                        if self.crop_undo_stack.len() >= MAX_CROP_UNDO {
                            self.crop_undo_stack.remove(0);
                        }
                        self.crop_undo_stack.push(sel);
                        self.selection = Some(next);
                        self.status = format!(
                            "Recorte {}×{} px (Ctrl+Z deshace)",
                            next.w.round() as i32,
                            next.h.round() as i32
                        );
                    }
                }
                self.paint();
                ShotActOutcome::Continue
            }
            ShotAction::Stroke(i) => { self.editor.stroke_idx = i; self.paint(); ShotActOutcome::Continue }
            ShotAction::Color(i) => { self.editor.color_idx = i; self.paint(); ShotActOutcome::Continue }
            ShotAction::ResetZoom => { self.editor.reset_zoom(); self.paint(); ShotActOutcome::Continue }
            ShotAction::Undo => {
                if !self.editor.undo() {
                    if let Some(prev_sel) = self.crop_undo_stack.pop() {
                        self.selection = Some(prev_sel);
                        self.status = "Recorte restaurado".into();
                    }
                }
                self.paint();
                ShotActOutcome::Continue
            }
            ShotAction::Redo => { self.editor.redo(); self.paint(); ShotActOutcome::Continue }
            ShotAction::Ocr => {
                let (w, h, buf) = self.export_current();
                self.shared.borrow().emit(ScreenshotEvent::OcrRequest { width: w, height: h, pbgra: buf });
                ShotActOutcome::CloseAll
            }
            ShotAction::Pin => {
                let (w, h, buf) = self.export_current();
                self.shared.borrow().emit(ScreenshotEvent::PinImage { width: w, height: h, pbgra: buf });
                ShotActOutcome::CloseAll
            }
            ShotAction::Copy => {
                let (w, h, buf) = self.export_current();
                let _ = write_pbgra_to_clipboard_dib(self.hwnd, w, h, &buf);
                self.shared.borrow().emit(ScreenshotEvent::CopiedImage);
                ShotActOutcome::CloseAll
            }
            ShotAction::ToShelf => {
                let (w, h, buf) = self.export_current();
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    self.shared.borrow().emit(ScreenshotEvent::SendToShelf(png));
                }
                ShotActOutcome::CloseAll
            }
            ShotAction::OpenPaint => {
                let (w, h, buf) = self.export_current();
                std::thread::spawn(move || {
                    if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                        let path = unique_screenshot_path();
                        if std::fs::write(&path, &png).is_ok() {
                            let _ = std::process::Command::new("mspaint.exe").arg(&path).spawn();
                        }
                    }
                });
                ShotActOutcome::CloseAll
            }
            ShotAction::Save => {
                let (w, h, buf) = self.export_current();
                let _ = write_pbgra_to_clipboard_dib(self.hwnd, w, h, &buf);
                if let Some(png) = encode_bgra_to_png(w, h, &buf) {
                    self.shared.borrow().emit(ScreenshotEvent::SavePng { png, path: unique_screenshot_path() });
                } else {
                    self.shared.borrow().emit(ScreenshotEvent::CopiedImage);
                }
                ShotActOutcome::CloseAll
            }
            ShotAction::Cancel => ShotActOutcome::CloseAll,
        }
    }
}
