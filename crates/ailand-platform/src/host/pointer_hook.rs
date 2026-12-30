//! Dynamic cross-process click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) and low-level
//! `WH_MOUSE_LL` pointer proximity tracking for the OLED filament ferrofluid pull.
//! Zero polling at idle: the OS invokes `mouse_ll_proc` only on real cursor movement.

use std::cell::{Cell, RefCell};

use ailand_core::{FerroPhase, FerrofluidState, IslandState};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowsHookExW,
    UnhookWindowsHookEx, GWL_EXSTYLE, HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE,
    WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

use super::AppState;

const HALO_PAD_DIP: f32 = 96.0;

thread_local! {
    static HOOK_STATE: Cell<*const RefCell<AppState>> = const { Cell::new(std::ptr::null()) };
}

pub(super) struct PointerHookGuard {
    hook: HHOOK,
}

impl PointerHookGuard {
    pub(super) fn install(state_ptr: *const RefCell<AppState>) -> Self {
        HOOK_STATE.with(|s| s.set(state_ptr));
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), None, 0) }
            .unwrap_or_default();
        Self { hook }
    }
}

impl Drop for PointerHookGuard {
    fn drop(&mut self) {
        clear_hook_state_ptr();
        if !self.hook.is_invalid() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.hook);
            }
        }
    }
}

pub(super) fn clear_hook_state_ptr() {
    HOOK_STATE.with(|s| s.set(std::ptr::null()));
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEMOVE && lparam.0 != 0 {
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let ptr = HOOK_STATE.with(|s| s.get());
        if !ptr.is_null() {
            let cell = unsafe { &*ptr };
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.on_global_mouse_move(info.pt.x, info.pt.y);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

impl AppState {
    /// Toggles `WS_EX_LAYERED | WS_EX_TRANSPARENT` only when the effective state flips.
    /// Empirically required with `WS_EX_NOREDIRECTIONBITMAP` for real cross-process click-through.
    pub(super) fn set_click_through(&mut self, enable: bool) {
        if self.click_through == enable {
            return;
        }
        self.click_through = enable;
        let mask = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if enable { ex | mask } else { ex & !mask };
            if next != ex {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    pub(super) fn refresh_click_through_at_cursor(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            self.on_global_mouse_move(pt.x, pt.y);
        }
    }

    pub(super) fn on_global_mouse_move(&mut self, sx: i32, sy: i32) {
        if self.model.in_game_hidden || self.alt_drag_start.is_some() || self.shelf_drag_captured {
            return;
        }
        let px = (sx - self.stage_origin_phys.0) as f32 / self.scale;
        let py = (sy - self.stage_origin_phys.1) as f32 / self.scale;

        let outside_halo = px < -HALO_PAD_DIP
            || px > self.model.stage_w_dip + HALO_PAD_DIP
            || py < -HALO_PAD_DIP
            || py > self.model.stage_h_dip + HALO_PAD_DIP;
        if outside_halo {
            if !self.model.drag_active {
                self.set_click_through(true);
            }
            if self.peek_in_hitbox
                || self.peek_prox_active
                || self.peek_dwell_armed
                || self.peek_rearm_needed
            {
                self.peek_in_hitbox = false;
                self.peek_prox_active = false;
                self.peek_rearm_needed = false;
                self.cancel_peek_dwell();
                if self.model.ferro.phase == FerroPhase::Tension {
                    self.model.ferro.cancel_tension();
                } else {
                    self.model.ferro.clear_magnetic_proximity();
                }
                self.sync_anim_timer();
            }
            if self.model.hovered && !self.model.drag_active {
                self.on_cursor_exited_pill();
            }
            return;
        }

        if self.model.state == IslandState::Peek && !self.model.drag_active {
            let in_hb = self.peek_hitbox_rect().contains(px, py);
            self.set_click_through(!in_hb);

            let cx = self.model.stage_w_dip * 0.5;
            let dx = px - cx;
            let dy = py.max(0.0);

            if in_hb {
                if self.peek_rearm_needed {
                    self.peek_in_hitbox = false;
                    return;
                }
                self.peek_in_hitbox = true;
                self.peek_prox_active = false;
                if !self.peek_dwell_armed && self.model.ferro.phase != FerroPhase::Dropping {
                    self.model.ferro.begin_tension();
                    self.arm_peek_dwell();
                }
                self.model.ferro.update_tension_offset(dx);
                self.sync_anim_timer();
            } else {
                let mut changed = false;
                self.peek_rearm_needed = false;
                if self.peek_in_hitbox
                    || self.peek_dwell_armed
                    || self.model.ferro.phase == FerroPhase::Tension
                {
                    self.peek_in_hitbox = false;
                    self.cancel_peek_dwell();
                    self.model.ferro.cancel_tension();
                    changed = true;
                }
                if dx.hypot(dy) < FerrofluidState::PROXIMITY_RADIUS_DIP {
                    self.peek_prox_active = true;
                    self.model.ferro.update_magnetic_proximity(dx, dy);
                    changed = true;
                } else if self.peek_prox_active {
                    self.peek_prox_active = false;
                    self.model.ferro.clear_magnetic_proximity();
                    changed = true;
                }
                if changed {
                    self.sync_anim_timer();
                }
            }
            return;
        }

        let interactive = self.hit_test_window_client(px, py);
        self.set_click_through(!interactive);
        if !interactive && self.model.hovered && !self.model.drag_active {
            self.on_cursor_exited_pill();
        }
    }
}
