//! Non-reentrant deferred modal focus controller for `GameBar` and `QuickAsk`.
//!
//! Calling `force_foreground_hwnd()` synchronously inside `cell.try_borrow_mut()` causes Win32
//! to dispatch `WM_ACTIVATE (WA_ACTIVE)` while `RefCell` is borrowed, dropping the activation
//! event so `was_activated` stays `false` and outside-click dismissal breaks permanently.
//! Deferring focus via `PostMessageW(WM_APP_MODAL_FOCUS)` keeps the borrow released.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SetFocus, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WS_EX_NOACTIVATE,
};

pub(super) const HOTKEY_MODAL_ESC: i32 = 9901;
const MOD_NOREPEAT: u32 = 0x4000;
const VK_ESCAPE_U32: u32 = 0x1B;
const MAX_FOCUS_RETRIES: u8 = 2;
const DEACTIVATE_GRACE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ModalKind {
    GameBar,
    QuickAsk,
}

/// Pure, unit-testable focus state machine for in-island modal surfaces.
#[derive(Debug, Default)]
pub(crate) struct ModalFocusState {
    active: Option<ModalKind>,
    was_activated: bool,
    opened_at: Option<Instant>,
    ignore_deactivate_until: Option<Instant>,
    focus_retries: u8,
}

impl ModalFocusState {
    pub(super) fn begin(&mut self, kind: ModalKind, now: Instant) {
        self.active = Some(kind);
        self.was_activated = false;
        self.opened_at = Some(now);
        self.ignore_deactivate_until = None;
        self.focus_retries = 0;
    }

    pub(super) fn mark_activated(&mut self, kind: ModalKind) {
        if self.active == Some(kind) {
            self.was_activated = true;
        }
    }

    pub(super) fn set_ignore_deactivate_until(&mut self, until: Instant) {
        self.ignore_deactivate_until = Some(until);
    }

    pub(super) fn should_dismiss_on_deactivate(&self, current_kind: ModalKind, now: Instant) -> bool {
        if self.active != Some(current_kind) || !self.was_activated {
            return false;
        }
        if self.ignore_deactivate_until.is_some_and(|until| now < until) {
            return false;
        }
        let grace = match current_kind {
            ModalKind::QuickAsk => Duration::from_millis(250),
            ModalKind::GameBar => DEACTIVATE_GRACE,
        };
        self.opened_at.is_none_or(|opened| now.saturating_duration_since(opened) >= grace)
    }

    pub(super) fn can_retry_focus(&self) -> bool {
        self.active.is_some() && !self.was_activated && self.focus_retries < MAX_FOCUS_RETRIES
    }

    pub(super) fn record_retry(&mut self) {
        self.focus_retries = self.focus_retries.saturating_add(1);
    }

    pub(super) fn reset(&mut self) {
        self.active = None;
        self.was_activated = false;
        self.opened_at = None;
        self.ignore_deactivate_until = None;
        self.focus_retries = 0;
    }
}

/// Toggles `WS_EX_NOACTIVATE` without triggering a re-entrant `WM_ACTIVATE`.
pub(super) fn set_modal_activatable(hwnd: HWND, activatable: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if activatable {
            ex & !(WS_EX_NOACTIVATE.0 as isize)
        } else {
            ex | (WS_EX_NOACTIVATE.0 as isize)
        };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        let (insert_after, flags) = if activatable {
            (Some(HWND_TOPMOST), SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED)
        } else {
            (None, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)
        };
        let _ = SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, flags);
    }
}

/// Schedules foreground activation strictly outside any `RefCell` borrow.
pub(super) fn request_deferred_foreground(hwnd: HWND, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
    }
}

pub(super) fn is_foreground_hwnd(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

/// Forces `hwnd` to the foreground and returns `GetForegroundWindow() == hwnd`.
/// MUST only be called when no `RefCell` borrow of `AppState` is held on the current thread.
pub(super) fn force_foreground_hwnd(hwnd: HWND) -> bool {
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
        GetForegroundWindow() == hwnd
    }
}

pub(super) fn register_modal_esc_hotkey(hwnd: HWND) -> bool {
    unsafe {
        RegisterHotKey(
            Some(hwnd),
            HOTKEY_MODAL_ESC,
            HOT_KEY_MODIFIERS(MOD_NOREPEAT),
            VK_ESCAPE_U32,
        )
        .is_ok()
    }
}

pub(super) fn unregister_modal_esc_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_MODAL_ESC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_focus_tracks_activation_grace_ignore_and_retries() {
        let t0 = Instant::now();
        let mut st = ModalFocusState::default();
        st.begin(ModalKind::GameBar, t0);
        assert!(!st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_secs(1)));
        assert!(st.can_retry_focus());
        st.record_retry();
        st.record_retry();
        assert!(!st.can_retry_focus());

        st.mark_activated(ModalKind::GameBar);
        assert!(!st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_millis(50)));
        assert!(st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_millis(200)));

        st.set_ignore_deactivate_until(t0 + Duration::from_secs(3));
        assert!(!st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_secs(2)));
        assert!(st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_secs(4)));

        assert!(!st.should_dismiss_on_deactivate(ModalKind::QuickAsk, t0 + Duration::from_secs(4)));
        st.reset();
        assert!(!st.should_dismiss_on_deactivate(ModalKind::GameBar, t0 + Duration::from_secs(5)));
    }
}
