//! In-island Quick Ask controller (`IslandState::QuickAsk` — zero extra windows, 0 MB closed).

use ailand_core::{
    evaluate_quick_query, parse_express_timer, parse_quick_command, IslandState, QuickAskHit,
    QuickCalcResult,
};
use ailand_gaming::{read_clipboard_text_win32, write_clipboard_text_plain};
use ailand_productivity::{
    search_local_shortcuts, spawn_prefetch_local_index, GeminiStreamEvent, ShelfService,
};
use ailand_render::QuickAskHitAction;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, RegisterHotKey, SetFocus, UnregisterHotKey, HOT_KEY_MODIFIERS,
    VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, KillTimer, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
};

use super::timers::TIMER_QUICK_ASK_ESC;
use super::AppState;

pub(super) const SECRET_GEMINI_KEY: &str = "gemini_api_key";
pub(super) const HOTKEY_QUICK_ASK_ESC: i32 = 9901;
const MOD_NOREPEAT: u32 = 0x4000;
const QUICK_ASK_ESC_POLL_MS: u32 = 50; // Active ONLY while IslandState::QuickAsk is open (0 polling at idle).

pub(super) fn force_foreground_hwnd(hwnd: HWND) {
    unsafe {
        let _ = AllowSetForegroundWindow(u32::MAX);
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = GetWindowThreadProcessId(fg, None);
        let attach = fg_tid != 0 && fg_tid != cur_tid;
        if attach {
            let _ = AttachThreadInput(cur_tid, fg_tid, true);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attach {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_UP: usize = 0x26;
const VK_DOWN: usize = 0x28;
const VK_C: usize = 0x43;
const VK_V: usize = 0x56;

impl AppState {
    pub(super) fn toggle_quick_ask(&mut self, initial_query: &str) {
        if self.model.state == IslandState::QuickAsk {
            self.close_quick_ask();
        } else {
            self.open_quick_ask(initial_query);
        }
    }

    pub(super) fn open_quick_ask_and_submit(&mut self, query: &str) {
        self.open_quick_ask(query);
        if self
            .quick_ask_api_key
            .as_ref()
            .is_some_and(|k| !k.trim().is_empty())
            && self.model.quick_ask.calc.is_none()
        {
            self.start_quick_ask_gemini();
        }
    }

    pub(super) fn open_quick_ask(&mut self, initial_query: &str) {
        if self.model.in_game_hidden {
            self.model.in_game_hidden = false;
            unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
        }
        let key = if self.demo_mode {
            None
        } else {
            self.ensure_storage().and_then(|db| db.get_secret(SECRET_GEMINI_KEY))
        };
        let has_key = key.as_ref().is_some_and(|k| !k.trim().is_empty());
        self.quick_ask_api_key = key;
        self.quick_ask_was_active = false;
        self.quick_ask_opened_at = Some(std::time::Instant::now());
        self.cancel_quick_ask_stream();

        self.model.quick_ask.reset();
        self.model.quick_ask.gemini_configured = has_key;
        self.model.quick_ask.query = initial_query.to_string();
        self.model.quick_ask.status = String::from("Esc cerrar · Enter preguntar o abrir");
        spawn_prefetch_local_index();
        self.recompute_quick_ask_local();

        // Transition/resize FIRST so SWP_NOACTIVATE never races foreground activation.
        self.transition_to(IslandState::QuickAsk);
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            self.quick_ask_esc_hotkey_ok = RegisterHotKey(
                Some(self.hwnd),
                HOTKEY_QUICK_ASK_ESC,
                HOT_KEY_MODIFIERS(MOD_NOREPEAT),
                VK_ESCAPE as u32,
            )
            .is_ok();
        }
        force_foreground_hwnd(self.hwnd);
        // Clear any stale Esc press edge and arm fallback timer ONLY if RegisterHotKey(Esc) failed.
        let esc_st = unsafe { GetAsyncKeyState(VK_ESCAPE as i32) as u16 };
        self.quick_ask_esc_prev_down = (esc_st & 0x8000) != 0;
        self.set_quick_ask_esc_timer(!self.quick_ask_esc_hotkey_ok);
    }

    pub(super) fn set_quick_ask_esc_timer(&mut self, active: bool) {
        if active && !self.quick_ask_esc_timer_active {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_QUICK_ASK_ESC, QUICK_ASK_ESC_POLL_MS, None);
            }
            self.quick_ask_esc_timer_active = true;
        } else if !active && self.quick_ask_esc_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_QUICK_ASK_ESC);
            }
            self.quick_ask_esc_timer_active = false;
        }
    }

    pub(super) fn on_quick_ask_esc_tick(&mut self) {
        if self.model.state != IslandState::QuickAsk {
            self.set_quick_ask_esc_timer(false);
            return;
        }
        let st = unsafe { GetAsyncKeyState(VK_ESCAPE as i32) as u16 };
        let down = (st & 0x8000) != 0;
        if down && !self.quick_ask_esc_prev_down {
            self.close_quick_ask();
            return;
        }
        self.quick_ask_esc_prev_down = down;
    }

    pub(super) fn on_exiting_quick_ask(&mut self) {
        self.set_quick_ask_esc_timer(false);
        self.cancel_quick_ask_stream();
        self.quick_ask_api_key = None;
        self.quick_ask_was_active = false;
        self.quick_ask_opened_at = None;
        self.quick_ask_esc_hotkey_ok = false;
        self.quick_ask_esc_prev_down = false;
        self.model.release_quick_ask_resources();
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_QUICK_ASK_ESC);
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.render.trim_idle();
        crate::memory::compact_heaps();
        self.pending_post_lazy_trim = true;
    }

    pub(super) fn close_quick_ask(&mut self) {
        if self.model.state != IslandState::QuickAsk {
            return;
        }
        let back = self.idle_return_state();
        self.transition_to(back);
        let in_game = self.game_tracker.as_ref().is_some_and(|gt| {
            matches!(gt.current_state(), ailand_gaming::ForegroundKind::Game(_))
        });
        if in_game && self.model.settings.game_mode_hide_island {
            self.hide_island_for_game();
        }
    }

    fn cancel_quick_ask_stream(&mut self) {
        if let Some(c) = self.quick_ask_cancel.take() {
            c.cancel();
        }
        self.quick_ask_ai_rx = None;
    }

    fn recompute_quick_ask_local(&mut self) {
        let q = self.model.quick_ask.query.trim().to_string();
        if let Some(cmd) = parse_quick_command(&q) {
            self.model.quick_ask.calc = Some(QuickCalcResult {
                headline: cmd.headline().to_string(),
                detail: cmd.detail().to_string(),
                copy_value: String::new(),
            });
            self.model.quick_ask.local_hits.clear();
            self.model.quick_ask.ai_error.clear();
            self.model.quick_ask.ai_scroll = 0.0;
            self.model.quick_ask.selected_hit = 0;
            return;
        }
        if let Some(spec) = parse_express_timer(&q) {
            let mins = spec.total_secs / 60;
            let secs = spec.total_secs % 60;
            self.model.quick_ask.calc = Some(QuickCalcResult {
                headline: format!("Temporizador · {mins:02}:{secs:02}"),
                detail: format!("{} · Enter para iniciar cuenta regresiva", spec.label),
                copy_value: String::new(),
            });
            self.model.quick_ask.local_hits.clear();
            self.model.quick_ask.ai_error.clear();
            self.model.quick_ask.ai_scroll = 0.0;
            self.model.quick_ask.selected_hit = 0;
            return;
        }
        self.model.quick_ask.calc = evaluate_quick_query(&q);
        self.model.quick_ask.ai_error.clear();
        self.model.quick_ask.ai_scroll = 0.0;
        self.model.quick_ask.selected_hit = 0;
        if q.len() >= 2 && self.model.quick_ask.calc.is_none() && !self.demo_mode {
            self.model.quick_ask.local_hits = search_local_shortcuts(&q, 5)
                .into_iter()
                .map(|h| QuickAskHit { name: h.name, subtitle: h.subtitle, path: h.path })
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
            let _ = write_clipboard_text_plain(self.hwnd, &txt);
            self.model.quick_ask.status = String::from("Copiado al portapapeles");
            self.render_now(false);
        }
    }

    fn start_quick_ask_gemini(&mut self) {
        self.cancel_quick_ask_stream();
        self.start_quick_ask_gemini_v2();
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
                    let pending = std::mem::take(&mut self.model.quick_ask.pending_prompt);
                    if !pending.is_empty() && !self.model.quick_ask.ai_text.trim().is_empty() {
                        if self.model.quick_ask.history.len() >= 5 {
                            self.model.quick_ask.history.remove(0);
                        }
                        self.model
                            .quick_ask
                            .history
                            .push((pending, self.model.quick_ask.ai_text.clone()));
                    }
                    let turns = self.model.quick_ask.history.len();
                    self.model.quick_ask.status = if turns > 0 {
                        format!("Turno {turns}/5 · Sigue escribiendo o Ctrl+C copiar")
                    } else {
                        String::from("Listo · Rueda scroll · Ctrl+C copiar")
                    };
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
            self.render_now(false);
        }
    }

    pub(super) fn handle_quick_ask_hit(&mut self, hit: QuickAskHitAction) {
        match hit {
            QuickAskHitAction::Close => self.close_quick_ask(),
            QuickAskHitAction::AskGemini => {
                self.start_quick_ask_gemini();
                force_foreground_hwnd(self.hwnd);
            }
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
                self.render_now(false);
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
                self.render_now(false);
            }
            VK_UP => {
                if !self.model.quick_ask.local_hits.is_empty() {
                    self.model.quick_ask.selected_hit =
                        self.model.quick_ask.selected_hit.saturating_sub(1);
                    self.render_now(false);
                } else if !self.model.quick_ask.ai_text.is_empty() {
                    self.model.quick_ask.ai_scroll = (self.model.quick_ask.ai_scroll - 28.0).max(0.0);
                    self.render_now(false);
                }
            }
            VK_DOWN => {
                if !self.model.quick_ask.local_hits.is_empty() {
                    let max_i = self.model.quick_ask.local_hits.len().min(5).saturating_sub(1);
                    self.model.quick_ask.selected_hit =
                        (self.model.quick_ask.selected_hit + 1).min(max_i);
                    self.render_now(false);
                } else if !self.model.quick_ask.ai_text.is_empty() {
                    let pill = self.model.current_pill().rect;
                    let top_y = if self.model.quick_ask.calc.is_some() { pill.y + 116.0 } else { pill.y + 59.0 };
                    let inner_w = (pill.w - 32.0 - 34.0).max(16.0);
                    let inner_h = (pill.bottom() - top_y - 44.0 - 20.0).max(16.0);
                    let max_scroll = self.render.measure_quick_ask_max_scroll(
                        &self.model.quick_ask.ai_text,
                        inner_w,
                        inner_h,
                    );
                    self.model.quick_ask.ai_scroll = (self.model.quick_ask.ai_scroll + 28.0).min(max_scroll);
                    self.render_now(false);
                }
            }
            VK_C if ctrl => self.copy_quick_ask_result(),
            VK_V if ctrl => {
                if let Some(txt) = read_clipboard_text_win32(self.hwnd) {
                    let clean: String = txt.chars().filter(|c| !c.is_control()).take(180).collect();
                    if !clean.is_empty() {
                        self.cancel_quick_ask_stream();
                        self.model.quick_ask.ai_loading = false;
                        self.model.quick_ask.query.push_str(&clean);
                        self.recompute_quick_ask_local();
                        self.render_now(false);
                    }
                }
            }
            VK_RETURN => {
                let q = self.model.quick_ask.query.trim().to_string();
                if self.try_run_quick_command_or_timer(&q) {
                    return;
                }
                let q_has_tag = {
                    let t = ailand_core::parse_prompt_context_tags(&q);
                    t.use_clip || t.use_ocr
                };
                if q_has_tag {
                    self.start_quick_ask_gemini();
                } else if self.model.quick_ask.calc.is_some() && self.model.quick_ask.local_hits.is_empty() {
                    self.copy_quick_ask_result();
                } else if !self.model.quick_ask.local_hits.is_empty() && self.model.quick_ask.ai_text.is_empty() {
                    let idx = self.model.quick_ask.selected_hit;
                    self.handle_quick_ask_hit(QuickAskHitAction::OpenLocal(idx));
                } else {
                    self.start_quick_ask_gemini();
                }
            }
            _ => {}
        }
    }
}
