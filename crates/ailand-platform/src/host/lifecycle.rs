//! Idempotent shutdown teardown and UIPI message filter allowances for the island host.

use std::sync::atomic::Ordering;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, MSGFLT_ALLOW,
};

use crate::services::unregister_device_notifications;

use super::quick_ask_ctl::HOTKEY_QUICK_ASK_ESC;
use super::wndproc::{ailand_guard_msg, ailand_wake_msg, taskbar_created_msg};
use super::AppState;

/// Allows cross-integrity `PostMessageW` (e.g. elevated Ailand ↔ non-elevated guard/explorer).
pub(super) fn allow_uipi_messages(hwnd: HWND) {
    for msg in [
        ailand_guard_msg(),
        ailand_wake_msg(),
        taskbar_created_msg(),
        crate::services::ailand_live_activity_msg(),
        crate::services::shell_progress::shell_hook_msg(),
    ] {
        if msg != 0 {
            unsafe {
                let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None);
            }
        }
    }
}

impl AppState {
    /// Safe to invoke from `WM_ENDSESSION` and `WM_DESTROY`; runs at most once.
    pub(super) fn cleanup_on_exit(&mut self, hwnd: HWND) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;

        super::pointer_hook::clear_hook_state_ptr();
        self.cancel_shot_delay();
        self.kill_all_timers();
        self.zip_cancel.store(true, Ordering::Relaxed);
        if let Some(cancel) = self.quick_ask_cancel.take() {
            cancel.cancel();
        }
        if let Some(sc) = self.screenshot_win.take() {
            sc.close();
        }
        for pin in self.pin_windows.drain(..) {
            pin.close();
        }
        if let Some(sw) = self.settings_win.take() {
            sw.close();
        }
        self.stop_phase_c_services();
        self.stop_privacy_monitor();
        self.stop_osd_monitor();
        self.power_saver_guard = None;
        self.stop_smooth_bridge();
        self.stop_battery_monitor();
        self.stop_discord_service();
        self.shutdown_gaming_monitors();
        if let Some(h) = self.dev_notify_handle.take() {
            unregister_device_notifications(h);
        }
        self.shell_progress_watcher = None;
        if self.shell_hook_registered {
            crate::services::shell_progress::deregister_shell_hook(hwnd);
            self.shell_hook_registered = false;
        }
        self.unregister_hotkeys();
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_QUICK_ASK_ESC);
        }
        self.disable_productivity_hooks();
        self.on_vault_clip_clear_tick();
        self.lock_vault(None);
        self.media_service = None;
        self.storage = None;
    }
}
