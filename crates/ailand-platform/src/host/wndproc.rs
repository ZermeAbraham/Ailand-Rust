//! Win32 island window creation, `WM_NCHITTEST` click-through outside the pill,
//! `WM_ACTIVATE` auto-dismiss, keyboard routing, and message dispatch.

use ailand_core::IslandState;
use windows::core::{w, BOOL, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowLongPtrW, LoadCursorW, PostQuitMessage,
    RegisterClassExW, SetWindowLongPtrW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU,
    HTCLIENT, HTTRANSPARENT, IDC_ARROW, WM_CHAR, WM_COMMAND, WM_DESTROY, WM_DPICHANGED,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::services::unregister_device_notifications;
use crate::tray::{show_context_menu, CMD_TOGGLE_EXPAND, WM_APP_TRAY};

use super::{
    AppState, WM_APP_ASYNC_TOAST, WM_APP_DND, WM_APP_DOWNLOAD, WM_APP_GAME_STATE, WM_APP_IMAP,
    WM_APP_LAUNCH, WM_APP_MEDIA, WM_APP_NOTIFICATION, WM_APP_QUICK_ASK, WM_APP_SCREENSHOT,
    WM_APP_SETTINGS, WM_APP_WEATHER,
};

const WM_ACTIVATE_MSG: u32 = 0x0006;
const WM_INPUT_MSG: u32 = 0x00FF;
const WM_POWERBROADCAST_MSG: u32 = 0x0218;
const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
const WM_DEVICECHANGE_MSG: u32 = 0x0219;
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
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppState;
    if !ptr.is_null() {
        let app = unsafe { &mut *ptr };
        match msg {
            WM_NCHITTEST => {
                // Let clicks pass straight through all transparent pixels around/below the pill!
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let px = pt.x as f32 / app.scale;
                let py = pt.y as f32 / app.scale;
                return if app.hit_test_window_client(px, py) {
                    LRESULT(HTCLIENT as isize)
                } else {
                    LRESULT(HTTRANSPARENT as isize)
                };
            }
            WM_ACTIVATE_MSG => {
                let active_state = wparam.0 & 0xFFFF;
                if active_state != 0 {
                    if app.model.state == IslandState::QuickAsk {
                        app.quick_ask_was_active = true;
                    }
                } else if app.model.state == IslandState::QuickAsk && app.quick_ask_was_active {
                    app.close_quick_ask();
                } else if app.model.state == IslandState::GameBar {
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
            WM_INPUT_MSG => { app.on_raw_input(lparam); return LRESULT(0); }
            WM_POWERBROADCAST_MSG => {
                if wparam.0 == PBT_APMPOWERSTATUSCHANGE {
                    app.on_power_broadcast();
                }
                return LRESULT(0);
            }
            WM_DEVICECHANGE_MSG => { app.refresh_gamepad_presence(); return LRESULT(0); }
            WM_HOTKEY_MSG => { app.on_hotkey(wparam.0 as i32); return LRESULT(0); }
            WM_CLIPBOARDUPDATE_MSG => { app.on_clipboard_update_msg(); return LRESULT(0); }
            WM_TIMER => { app.on_timer(wparam.0); return LRESULT(0); }
            WM_CHAR => {
                if app.model.state == IslandState::QuickAsk {
                    app.on_quick_ask_char(wparam.0);
                    return LRESULT(0);
                }
            }
            WM_KEYDOWN => {
                if app.model.state == IslandState::QuickAsk {
                    app.on_quick_ask_key_down(wparam.0);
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
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_move(x, y);
                return LRESULT(0);
            }
            WM_MOUSELEAVE_MSG => { app.on_mouse_leave(); return LRESULT(0); }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_down(x, y);
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                app.on_mouse_dblclk(x, y);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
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
            WM_RBUTTONUP => {
                show_context_menu(hwnd, app.model.state, app.model.theme);
                return LRESULT(0);
            }
            WM_APP_TRAY => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_LBUTTONUP {
                    app.on_command(CMD_TOGGLE_EXPAND);
                } else if event == WM_RBUTTONUP {
                    show_context_menu(hwnd, app.model.state, app.model.theme);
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
                app.stop_gaming_monitors();
                if let Some(h) = app.dev_notify_handle.take() {
                    unregister_device_notifications(h);
                }
                app.unregister_hotkeys();
                app.disable_productivity_hooks();
                app.media_service = None;
                app.storage = None;
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                unsafe { PostQuitMessage(0) };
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
