//! Win32 island window creation, `WM_NCHITTEST` click-through outside the pill,
//! `WM_ACTIVATE` auto-dismiss, keyboard routing, and message dispatch.

use ailand_core::IslandState;
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetWindowLongPtrW, SetWindowPos,
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, HTCLIENT, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_CHAR, WM_CLOSE,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::services::unregister_device_notifications;
use crate::tray::{show_context_menu, TrayIcon, CMD_TOGGLE_EXPAND, WM_APP_TRAY};

use super::{
    AppState, WM_APP_ASYNC_TOAST, WM_APP_BT_BATTERY, WM_APP_DND, WM_APP_DOWNLOAD,
    WM_APP_GAME_STATE, WM_APP_IMAP, WM_APP_LAUNCH, WM_APP_MEDIA, WM_APP_NOTIFICATION,
    WM_APP_QUICK_ASK, WM_APP_SCREENSHOT, WM_APP_DISCORD, WM_APP_SETTINGS, WM_APP_SMOOTH_BRIDGE,
    WM_APP_WEATHER,
};

const WM_ACTIVATE_MSG: u32 = 0x0006;
const WM_INPUT_MSG: u32 = 0x00FF;
const WM_DISPLAYCHANGE_MSG: u32 = 0x007E;
const WM_POWERBROADCAST_MSG: u32 = 0x0218;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

fn taskbar_created_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}
fn ailand_guard_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("AilandGuard_Event")) })
}
pub(super) fn ailand_wake_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("AilandNative_Wake")) })
}
const WM_DEVICECHANGE_MSG: u32 = 0x0219;
const WM_SYSKEYDOWN_MSG: u32 = 0x0104;
const WM_CAPTURECHANGED_MSG: u32 = 0x0215;
const WM_HOTKEY_MSG: u32 = 0x0312;
const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

pub(super) fn create_island_hwnd(x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("AilandNativeWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
    let ex_style =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            w!("Ailand Native"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            Some(HMENU::default()),
            Some(hinstance.into()),
            None,
        )?
    };
    let use_host_backdrop = BOOL::from(true);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&use_host_backdrop as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
    }
    Ok(hwnd)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe { let _ = DestroyWindow(hwnd); }
        return LRESULT(0);
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<AppState>;
    if !ptr.is_null() {
        let cell = unsafe { &*ptr };
        // Handle modal/reentrant calls (`DoDragDrop`, `TrackPopupMenu`) AFTER releasing `RefCell` borrow!
        if msg == WM_RBUTTONUP {
            let (st, th, dmode, hide_on_game) = {
                let Ok(app) = cell.try_borrow() else {
                    return LRESULT(0);
                };
                (
                    app.model.state,
                    app.model.theme,
                    app.discord_toast_mode,
                    app.model.settings.game_mode_hide_island,
                )
            };
            if st == IslandState::Toast && dmode != 0 {
                if let Ok(mut app) = cell.try_borrow_mut() {
                    app.stop_discord_topmost();
                    app.discord_toast_mode = 0;
                    let in_game = app.game_tracker.as_ref().is_some_and(|gt| {
                        matches!(gt.current_state(), ailand_gaming::ForegroundKind::Game(_))
                    });
                    if in_game && hide_on_game {
                        app.hide_island_for_game();
                    } else {
                        let back = app.idle_return_state();
                        app.transition_to(back);
                    }
                }
                return LRESULT(0);
            }
            show_context_menu(hwnd, st, th);
            return LRESULT(0);
        }
        if msg == WM_APP_TRAY {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP {
                let (st, th) = {
                    let Ok(app) = cell.try_borrow() else {
                        return LRESULT(0);
                    };
                    (app.model.state, app.model.theme)
                };
                show_context_menu(hwnd, st, th);
                return LRESULT(0);
            }
        }
        if msg == WM_MOUSEMOVE {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let pending = {
                let Ok(mut app) = cell.try_borrow_mut() else {
                    return LRESULT(0);
                };
                app.on_mouse_move(x, y, wparam.0)
            };
            if let Some(drag) = pending {
                drag.run();
            }
            return LRESULT(0);
        }
        if msg == WM_NCHITTEST {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let Ok(app) = cell.try_borrow() else {
                return LRESULT(HTTRANSPARENT as isize);
            };
            let px = pt.x as f32 / app.scale;
            let py = pt.y as f32 / app.scale;
            return if app.hit_test_window_client(px, py) {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            };
        }

        // Prevent aliased `&mut` UB when synchronous Win32 APIs (SetWindowPos, SetForegroundWindow,
        // ReleaseCapture) re-enter `wnd_proc` on the same thread stack.
        let Ok(mut app_guard) = cell.try_borrow_mut() else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let app = &mut *app_guard;
        match msg {
            WM_ACTIVATE_MSG => {
                let active_state = wparam.0 & 0xFFFF;
                if active_state != 0 {
                    if app.model.state == IslandState::QuickAsk {
                        app.quick_ask_was_active = true;
                    } else if app.model.state == IslandState::GameBar {
                        app.gamebar_was_active = true;
                    }
                } else if app.model.state == IslandState::QuickAsk
                    && app.quick_ask_was_active
                    && app
                        .quick_ask_opened_at
                        .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(350))
                {
                    app.close_quick_ask();
                } else if app.model.state == IslandState::GameBar
                    && app.gamebar_was_active
                    && app
                        .gamebar_ignore_deactivate_until
                        .is_none_or(|t| std::time::Instant::now() >= t)
                {
                    app.close_gamebar();
                }
                return LRESULT(0);
            }
            WM_APP_MEDIA => { app.on_media_update(); return LRESULT(0); }
            WM_APP_WEATHER => { app.on_weather_update(); return LRESULT(0); }
            WM_APP_DND => { app.on_dnd_events(); return LRESULT(0); }
            WM_APP_SETTINGS => { app.on_settings_events(); return LRESULT(0); }
            WM_APP_GAME_STATE => { app.on_game_state_changed(); return LRESULT(0); }
            WM_APP_ASYNC_TOAST => { app.on_async_toast(); return LRESULT(0); }
            WM_APP_LAUNCH => { app.on_app_launch_events(); return LRESULT(0); }
            WM_APP_NOTIFICATION => { app.on_notification_events(); return LRESULT(0); }
            WM_APP_DOWNLOAD => { app.on_download_events(); return LRESULT(0); }
            WM_APP_QUICK_ASK => { app.on_quick_ask_ai_events(); return LRESULT(0); }
            WM_APP_SCREENSHOT => { app.on_screenshot_events(); return LRESULT(0); }
            WM_APP_IMAP => { app.on_imap_events(); return LRESULT(0); }
            WM_APP_DISCORD => { app.on_discord_events(); return LRESULT(0); }
            WM_APP_SMOOTH_BRIDGE => { app.on_smooth_bridge_events(); return LRESULT(0); }
            WM_APP_BT_BATTERY => { app.on_bt_battery_events(); return LRESULT(0); }
            WM_INPUT_MSG => { app.on_raw_input(lparam); return LRESULT(0); }
            WM_POWERBROADCAST_MSG => {
                if wparam.0 == PBT_APMPOWERSTATUSCHANGE {
                    app.on_power_broadcast();
                } else if wparam.0 == PBT_APMRESUMEAUTOMATIC || wparam.0 == PBT_APMRESUMESUSPEND {
                    if let Some(ref im) = app.imap_watcher {
                        im.reconnect_now();
                    }
                }
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE_MSG => {
                let m = crate::monitor::primary_monitor_metrics();
                app.screen = m.screen;
                app.dpi = m.dpi;
                app.scale = m.scale;
                app.force_stage_geometry(app.stage_mode);
                app.render_now(true);
                return LRESULT(0);
            }
            WM_DEVICECHANGE_MSG => {
                // Only rescan gamepads on arrival (0x8000), removal (0x8004), or nodes changed (0x0007).
                if matches!(wparam.0, 0x8000 | 0x8004 | 0x0007) {
                    app.arm_devchange_debounce();
                }
                return LRESULT(0);
            }
            WM_HOTKEY_MSG => { app.on_hotkey(wparam.0 as i32); return LRESULT(0); }
            WM_CLIPBOARDUPDATE_MSG => { app.on_clipboard_update_msg(); return LRESULT(0); }
            WM_TIMER => { app.on_timer(wparam.0); return LRESULT(0); }
            WM_CHAR => {
                if app.model.state == IslandState::QuickAsk {
                    app.on_quick_ask_char(wparam.0);
                    return LRESULT(0);
                }
                if app.model.clipboard_search_active {
                    app.on_clipboard_search_char(wparam.0);
                    return LRESULT(0);
                }
            }
            WM_SYSKEYDOWN_MSG => {
                if app.model.state == IslandState::QuickAsk && wparam.0 == 0x1B {
                    app.close_quick_ask();
                    return LRESULT(0);
                }
            }
            WM_KEYDOWN => {
                if app.model.state == IslandState::QuickAsk {
                    app.on_quick_ask_key_down(wparam.0);
                    return LRESULT(0);
                }
                if app.model.clipboard_search_active {
                    app.on_clipboard_search_key(wparam.0);
                    return LRESULT(0);
                }
                if app.model.state == IslandState::GameBar {
                    app.on_gamebar_key_down(wparam.0);
                    return LRESULT(0);
                }
            }
            WM_SETCURSOR => {
                let hit_test = (lparam.0 & 0xFFFF) as u32;
                if hit_test == HTCLIENT {
                    app.apply_cursor();
                    return LRESULT(1);
                }
            }
            WM_MOUSELEAVE_MSG => { app.on_mouse_leave(); return LRESULT(0); }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_down(x, y, wparam.0);
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_dblclk(x, y);
                return LRESULT(0);
            }
            WM_CAPTURECHANGED_MSG => {
                app.shelf_drag_captured = false;
                app.finish_alt_drag();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if app.alt_drag_start.is_some() {
                    app.finish_alt_drag();
                    return LRESULT(0);
                }
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_left_click(x, y);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                app.on_mouse_wheel(delta);
                return LRESULT(0);
            }
            WM_APP_TRAY => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_LBUTTONUP {
                    app.on_command(CMD_TOGGLE_EXPAND);
                }
                return LRESULT(0);
            }
            WM_COMMAND => { app.on_command(wparam.0 & 0xFFFF); return LRESULT(0); }
            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f32;
                app.on_dpi_changed(new_dpi);
                return LRESULT(0);
            }
            WM_DESTROY => {
                app.cancel_shot_delay();
                app.kill_all_timers();
                app.zip_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(cancel) = app.quick_ask_cancel.take() {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(sc) = app.screenshot_win.take() {
                    sc.close();
                }
                for pin in app.pin_windows.drain(..) {
                    pin.close();
                }
                if let Some(sw) = app.settings_win.take() {
                    sw.close();
                }
                app.stop_phase_c_services();
                app.stop_smooth_bridge();
                app.stop_battery_monitor();
                app.stop_discord_service();
                app.stop_gaming_monitors();
                if let Some(h) = app.dev_notify_handle.take() {
                    unregister_device_notifications(h);
                }
                app.unregister_hotkeys();
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey(
                        Some(hwnd),
                        super::quick_ask_ctl::HOTKEY_QUICK_ASK_ESC,
                    );
                }
                app.disable_productivity_hooks();
                app.media_service = None;
                app.storage = None;
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            m if m != 0 && m == ailand_guard_msg() => {
                app.on_guard_ipc_event();
                return LRESULT(0);
            }
            m if m != 0 && m == ailand_wake_msg() => {
                if app.model.in_game_hidden {
                    app.restore_island_from_game();
                }
                if app.model.state != IslandState::Expanded {
                    app.transition_to(IslandState::Expanded);
                } else {
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                    app.render_now(true);
                }
                return LRESULT(0);
            }
            m if m != 0 && m == taskbar_created_msg() => {
                if app.tray_ptr != 0 {
                    let tray = unsafe { &mut *(app.tray_ptr as *mut TrayIcon) };
                    tray.readd();
                }
                return LRESULT(0);
            }
            _ => {}
        }
    } else if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
