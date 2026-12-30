//! Quick Ask v2 actions: system commands (`hdr`/`tv`/`monitor`/`mute`/`color`/`pin`/`clip`/`sleep`),
//! `@clip`/`@ocr` context injection, multi-turn ephemeral Gemini SSE, and graceful app-close helper
//! (used strictly after explicit user click on an `ailand-guard` RAM suggestion).

use std::sync::mpsc;
use std::sync::Arc;

use ailand_core::{
    parse_express_timer, parse_prompt_context_tags, parse_quick_command, HubTab, IslandState,
    QuickCommand,
};
use ailand_gaming::read_clipboard_text_win32;
use ailand_productivity::{spawn_gemini_sse_turns, GeminiCancel};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

use super::quick_ask_ctl::SECRET_GEMINI_KEY;
use super::{AppState, WM_APP_QUICK_ASK};

impl AppState {
    pub(super) fn try_run_quick_command_or_timer(&mut self, query: &str) -> bool {
        if let Some(cmd) = parse_quick_command(query) {
            self.execute_quick_command(cmd);
            return true;
        }
        if let Some(spec) = parse_express_timer(query) {
            let summary = format!("{} ({} s)", spec.label, spec.total_secs);
            self.close_quick_ask();
            self.start_express_timer(spec);
            self.trigger_toast("Temporizador iniciado", &summary, 2.0);
            return true;
        }
        false
    }

    pub(super) fn execute_quick_command(&mut self, cmd: QuickCommand) {
        match cmd {
            QuickCommand::Hdr => {
                self.close_quick_ask();
                self.spawn_hdr_toggle();
            }
            QuickCommand::Tv => {
                let target_id = self.model.settings.tv_profile_id.clone();
                let prof = self
                    .profiles
                    .iter()
                    .find(|p| !target_id.is_empty() && p.id == target_id)
                    .or_else(|| self.profiles.iter().find(|p| p.name.to_ascii_lowercase().contains("tv")))
                    .cloned();
                self.close_quick_ask();
                if let Some(p) = prof {
                    self.spawn_apply_profile(p, Some(true));
                } else {
                    self.trigger_toast("Perfil TV", "Configura un perfil TV en Ajustes → Pantallas", 2.6);
                }
            }
            QuickCommand::Monitor => {
                let target_id = self.model.settings.desktop_profile_id.clone();
                let prof = self
                    .profiles
                    .iter()
                    .find(|p| !target_id.is_empty() && p.id == target_id)
                    .or_else(|| {
                        self.profiles
                            .iter()
                            .find(|p| {
                                let n = p.name.to_ascii_lowercase();
                                n.contains("monitor") || n.contains("escritorio") || n.contains("pc")
                            })
                    })
                    .cloned();
                self.close_quick_ask();
                if let Some(p) = prof {
                    self.spawn_apply_profile(p, Some(false));
                } else {
                    self.trigger_toast("Perfil Monitor", "Configura tu perfil Monitor en Ajustes → Pantallas", 2.6);
                }
            }
            QuickCommand::Mute => {
                self.close_quick_ask();
                self.toggle_mic_mute_now();
                let msg = if self.model.privacy.mic_muted {
                    "Micrófono silenciado"
                } else {
                    "Micrófono activo"
                };
                self.trigger_toast("Privacidad", msg, 1.8);
            }
            QuickCommand::Color | QuickCommand::Pin => {
                self.close_quick_ask();
                self.open_screenshot_overlay();
            }
            QuickCommand::Clip => {
                self.close_quick_ask();
                self.model.active_tab = HubTab::Clipboard;
                self.transition_to(IslandState::Expanded);
            }
            QuickCommand::Sleep => {
                self.close_quick_ask();
                let _ = std::process::Command::new("rundll32.exe")
                    .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                    .spawn();
            }
            QuickCommand::ClearChat => {
                self.model.quick_ask.history.clear();
                self.model.quick_ask.pending_prompt.clear();
                self.model.quick_ask.ai_text.clear();
                self.model.quick_ask.ai_error.clear();
                self.model.quick_ask.status = String::from("Historial efímero limpiado");
                self.render_now(false);
            }
            QuickCommand::CancelTimer => {
                self.close_quick_ask();
                self.cancel_express_timer();
                self.trigger_toast("Temporizador", "Cancelado", 1.6);
            }
        }
    }

    pub(super) fn start_quick_ask_gemini_v2(&mut self) {
        let raw_prompt = self.model.quick_ask.query.trim().to_string();
        if raw_prompt.is_empty() {
            return;
        }
        if self.quick_ask_api_key.as_deref().is_none_or(|k| k.trim().is_empty()) && !self.demo_mode {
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
            self.render_now(false);
            return;
        };

        let tags = parse_prompt_context_tags(&raw_prompt);
        let mut prompt_parts: Vec<String> = Vec::new();
        if tags.use_clip {
            if let Some(clip_txt) = read_clipboard_text_win32(self.hwnd) {
                let clipped: String = clip_txt.chars().take(3500).collect();
                if !clipped.trim().is_empty() {
                    prompt_parts.push(format!("[Portapapeles]:\n{clipped}"));
                }
            }
        }
        let user_msg = if tags.cleaned_prompt.is_empty() {
            if tags.use_ocr || tags.use_clip {
                String::from("Resume y explica brevemente este contenido en español.")
            } else {
                raw_prompt.clone()
            }
        } else {
            tags.cleaned_prompt
        };

        let cancel = Arc::new(GeminiCancel::new());
        let (tx, rx) = mpsc::channel();
        self.quick_ask_cancel = Some(Arc::clone(&cancel));
        self.quick_ask_ai_rx = Some(rx);
        self.model.quick_ask.ai_loading = true;
        self.model.quick_ask.ai_text.clear();
        self.model.quick_ask.ai_error.clear();
        self.model.quick_ask.ai_scroll = 0.0;
        self.model.quick_ask.pending_prompt = raw_prompt;
        let history = self.model.quick_ask.history.clone();
        let hwnd_raw = self.hwnd.0 as isize;

        if tags.use_ocr {
            let mon = crate::monitor::monitor_under_cursor().screen;
            self.model.quick_ask.status = String::from("Leyendo pantalla (OCR) + Gemini…");
            self.render_now(false);
            let _ = std::thread::Builder::new()
                .name("ailand-qa-ocr".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    if let Some((w, h, pbgra)) = crate::screenshot::capture_screen_pbgra(mon) {
                        if let Ok(ocr_text) = crate::services::recognize_pbgra_ocr(w, h, &pbgra) {
                            let clipped: String = ocr_text.chars().take(3500).collect();
                            if !clipped.trim().is_empty() {
                                prompt_parts.push(format!("[Texto OCR en pantalla]:\n{clipped}"));
                            }
                        }
                    }
                    if cancel.is_cancelled() {
                        return;
                    }
                    prompt_parts.push(user_msg);
                    let final_prompt = prompt_parts.join("\n\n");
                    spawn_gemini_sse_turns(key, history, final_prompt, cancel, tx, hwnd_raw, WM_APP_QUICK_ASK);
                });
        } else {
            prompt_parts.push(user_msg);
            let final_prompt = prompt_parts.join("\n\n");
            let turn_n = history.len() + 1;
            self.model.quick_ask.status = if turn_n > 1 {
                format!("Consultando Gemini (turno {turn_n}/5)…")
            } else {
                String::from("Consultando Gemini…")
            };
            self.render_now(false);
            spawn_gemini_sse_turns(key, history, final_prompt, cancel, tx, hwnd_raw, WM_APP_QUICK_ASK);
        }
    }
}

/// Sends `WM_CLOSE` gently to visible top-level windows matching `exe_name` (case-insensitive).
/// Invoked ONLY after explicit user click on an `ailand-guard` RAM suggestion banner.
pub(super) fn close_app_gracefully_by_exe(exe_name: &str) -> usize {
    let target = exe_name.trim().to_ascii_lowercase();
    if target.is_empty() || matches!(target.as_str(), "explorer.exe" | "dwm.exe" | "csrss.exe" | "ailand.exe") {
        return 0;
    }
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return 0;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let end = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..end]).to_ascii_lowercase();
                if name == target {
                    pids.push(pe.th32ProcessID);
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    if pids.is_empty() {
        return 0;
    }
    struct CloseCtx {
        pids: Vec<u32>,
        closed: usize,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut CloseCtx) };
        if unsafe { IsWindowVisible(hwnd).as_bool() } {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if ctx.pids.contains(&pid) {
                unsafe { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                ctx.closed += 1;
            }
        }
        windows::core::BOOL::from(true)
    }
    let mut ctx = CloseCtx { pids, closed: 0 };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM((&mut ctx as *mut CloseCtx) as isize));
    }
    ctx.closed
}
