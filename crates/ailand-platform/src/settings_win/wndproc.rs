//! Win32 message loop for the lazy Settings window, including `WM_DPICHANGED`.

use std::cell::RefCell;

use ailand_core::{HotkeyAction, SettingsSection, SETTINGS_WIN_H, SETTINGS_WIN_W};
use ailand_gaming::{find_playnite_exe, is_discord_ipc_available, list_displays, read_clipboard_text_win32};
use ailand_render::{
    hit_test_settings, SettingsAction, SettingsTextField, DISPLAYS_VISIBLE_PROFILES,
    HOTKEY_VISIBLE_ROWS, INTEGRATIONS_TOTAL_ROWS, INTEGRATIONS_VISIBLE_ROWS,
};
use ailand_vault::wipe_string;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetWindowLongPtrW, SendMessageW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, GWLP_USERDATA, HTCAPTION, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SW_MINIMIZE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_SYSKEYDOWN,
};

use super::{SettingsEvent, SettingsWinState};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const VK_ESCAPE: usize = 0x1B;
const VK_TAB: usize = 0x09;
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_A: usize = 0x41;
const VK_V: usize = 0x56;
const MAX_FIELD_CHARS: usize = 256;

pub(super) unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle WM_DESTROY BEFORE taking `RefCell` borrow so no aliasing occurs.
    if msg == WM_DESTROY {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut RefCell<SettingsWinState>;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        if !ptr.is_null() {
            let boxed = unsafe { Box::from_raw(ptr) };
            boxed.borrow().post_event(SettingsEvent::Closed);
            drop(boxed);
        }
        return LRESULT(0);
    }
    if msg == WM_CLOSE {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<SettingsWinState>;
        if !ptr.is_null() {
            if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                st.commit_editing_field();
            }
        }
        let _ = unsafe { DestroyWindow(hwnd) };
        return LRESULT(0);
    }

    enum PostAct {
        None,
        Destroy,
        Minimize,
        StartCaptionDrag,
        ResizeDpi { pos: Option<(i32, i32)>, pw: i32, ph: i32, dpi: f32 },
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<SettingsWinState>;
    if !ptr.is_null() {
        let Ok(mut st_guard) = (unsafe { (*ptr).try_borrow_mut() }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let st = &mut *st_guard;
        let (handled, post_act) = {
            match msg {
                WM_DPICHANGED => {
                    let new_dpi = ((wparam.0 & 0xFFFF) as f32).max(48.0);
                    st.scale = (new_dpi / 96.0).max(0.5);
                    let suggested = (lparam.0 != 0).then(|| unsafe { *(lparam.0 as *const RECT) });
                    let pw = (SETTINGS_WIN_W * st.scale).round() as i32;
                    let ph = (SETTINGS_WIN_H * st.scale).round() as i32;
                    (true, PostAct::ResizeDpi { pos: suggested.map(|r| (r.left, r.top)), pw, ph, dpi: new_dpi })
                }
                WM_MOUSEMOVE => {
                    if !st.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        unsafe { let _ = TrackMouseEvent(&mut tme); }
                        st.tracking_leave = true;
                    }
                    let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                    let hit = hit_test_settings(
                        st.section, st.profiles.len(), st.displays_scroll, st.hotkey_scroll, st.integrations_scroll, st.update.available_version.is_some(), x, y,
                    );
                    if hit != st.hover_id {
                        st.hover_id = hit;
                        st.redraw();
                    }
                    (true, PostAct::None)
                }
                WM_MOUSELEAVE_MSG => {
                    st.tracking_leave = false;
                    if st.hover_id.take().is_some() {
                        st.redraw();
                    }
                    (true, PostAct::None)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                    if st.section == SettingsSection::Displays {
                        let max_scroll = st.profiles.len().saturating_sub(DISPLAYS_VISIBLE_PROFILES);
                        st.displays_scroll = if delta > 0 {
                            st.displays_scroll.saturating_sub(1)
                        } else {
                            (st.displays_scroll + 1).min(max_scroll)
                        };
                        st.redraw();
                    } else if st.section == SettingsSection::Hotkeys {
                        let max_scroll = HotkeyAction::ALL.len().saturating_sub(HOTKEY_VISIBLE_ROWS);
                        st.hotkey_scroll = if delta > 0 {
                            st.hotkey_scroll.saturating_sub(1)
                        } else {
                            (st.hotkey_scroll + 1).min(max_scroll)
                        };
                        st.redraw();
                    } else if st.section == SettingsSection::Integrations {
                        let max_scroll = INTEGRATIONS_TOTAL_ROWS.saturating_sub(INTEGRATIONS_VISIBLE_ROWS);
                        st.integrations_scroll = if delta > 0 {
                            st.integrations_scroll.saturating_sub(1)
                        } else {
                            (st.integrations_scroll + 1).min(max_scroll)
                        };
                        st.redraw();
                    }
                    (true, PostAct::None)
                }
                WM_LBUTTONDOWN => {
                    let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                    if y < 52.0
                        && hit_test_settings(
                            st.section, st.profiles.len(), st.displays_scroll, st.hotkey_scroll, st.integrations_scroll, st.update.available_version.is_some(), x, y,
                        )
                        .is_none()
                    {
                        (true, PostAct::StartCaptionDrag)
                    } else {
                        (false, PostAct::None)
                    }
                }
                WM_LBUTTONUP => {
                    let x = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                    let mut post = PostAct::None;
                    if let Some(act) = hit_test_settings(
                        st.section, st.profiles.len(), st.displays_scroll, st.hotkey_scroll, st.integrations_scroll, st.update.available_version.is_some(), x, y,
                    ) {
                        match act {
                            SettingsAction::Close => {
                                st.commit_editing_field();
                                post = PostAct::Destroy;
                            }
                            SettingsAction::Minimize => { post = PostAct::Minimize; }
                            SettingsAction::SelectSection(sec) => {
                                st.commit_editing_field();
                                st.section = sec;
                                st.capturing_hotkey = None;
                                if sec == SettingsSection::Displays {
                                    st.displays = list_displays();
                                } else if sec == SettingsSection::Integrations {
                                    st.discord_online = is_discord_ipc_available();
                                    st.playnite_found = find_playnite_exe(&st.settings.playnite_path).is_some();
                                }
                                st.redraw();
                            }
                            SettingsAction::StartCaptureHotkey(hk_act) => {
                                st.commit_editing_field();
                                st.capturing_hotkey = Some(hk_act);
                                st.status_message = format!("Pulsa una combinación para «{}»...", hk_act.label());
                                st.redraw();
                            }
                            SettingsAction::FocusTextField(field) => {
                                if st.editing_field != Some(field) {
                                    st.commit_editing_field();
                                    st.seed_field_buffer(field);
                                }
                            }
                            SettingsAction::ToggleVaultShowPassword => {
                                st.post_event(SettingsEvent::Action(SettingsAction::ToggleVaultShowPassword));
                            }
                            other => {
                                st.commit_editing_field();
                                st.capturing_hotkey = None;
                                st.post_event(SettingsEvent::Action(other));
                            }
                        }
                    } else if st.editing_field.is_some() {
                        st.commit_editing_field();
                        st.redraw();
                    }
                    (true, post)
                }
                WM_CHAR => {
                    if st.editing_field.is_some() {
                        if let Some(c) = char::from_u32(wparam.0 as u32) {
                            if !c.is_control() {
                                if st.edit_replace_on_input {
                                    st.edit_buffer.clear();
                                    st.edit_replace_on_input = false;
                                }
                                if st.edit_buffer.chars().count() < MAX_FIELD_CHARS {
                                    st.edit_buffer.push(c);
                                    st.edit_dirty = true;
                                    st.redraw();
                                }
                            }
                        }
                        (true, PostAct::None)
                    } else {
                        (false, PostAct::None)
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if st.editing_field.is_some() {
                        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
                        match wparam.0 {
                            VK_ESCAPE => {
                                st.editing_field = None;
                                wipe_string(&mut st.edit_buffer);
                                st.edit_dirty = false;
                                st.edit_replace_on_input = false;
                                st.status_message = String::from("Edición cancelada");
                                st.redraw();
                            }
                            VK_TAB => {
                                let cur = st.editing_field;
                                let next = match cur {
                                    Some(SettingsTextField::VaultServerUrl) => Some(SettingsTextField::VaultEmail),
                                    Some(SettingsTextField::VaultEmail) => Some(SettingsTextField::VaultMasterPassword),
                                    Some(SettingsTextField::VaultMasterPassword) => Some(SettingsTextField::VaultTwoFactorCode),
                                    Some(SettingsTextField::VaultTwoFactorCode) => Some(SettingsTextField::VaultServerUrl),
                                    Some(SettingsTextField::VaultApiClientId) => Some(SettingsTextField::VaultApiClientSecret),
                                    Some(SettingsTextField::VaultApiClientSecret) => Some(SettingsTextField::VaultApiClientId),
                                    _ => None,
                                };
                                if let Some(nf) = next {
                                    st.commit_editing_field();
                                    st.seed_field_buffer(nf);
                                }
                            }
                            VK_A if ctrl => {
                                st.edit_replace_on_input = true;
                                st.status_message = String::from("Todo seleccionado · escribe, Backspace o Ctrl+V");
                                st.redraw();
                            }
                            VK_BACK => {
                                if st.edit_replace_on_input {
                                    wipe_string(&mut st.edit_buffer);
                                    st.edit_replace_on_input = false;
                                } else {
                                    st.edit_buffer.pop();
                                }
                                st.edit_dirty = true;
                                st.redraw();
                            }
                            VK_V if ctrl => {
                                if let Some(mut txt) = read_clipboard_text_win32(hwnd) {
                                    if st.edit_replace_on_input {
                                        wipe_string(&mut st.edit_buffer);
                                        st.edit_replace_on_input = false;
                                    }
                                    let room = MAX_FIELD_CHARS.saturating_sub(st.edit_buffer.chars().count());
                                    let mut clean: String = txt.chars().filter(|c| !c.is_control()).take(room).collect();
                                    wipe_string(&mut txt);
                                    st.edit_buffer.push_str(&clean);
                                    wipe_string(&mut clean);
                                    st.edit_dirty = true;
                                    st.redraw();
                                }
                            }
                            VK_RETURN => {
                                let was_2fa = st.editing_field == Some(SettingsTextField::VaultTwoFactorCode);
                                st.edit_dirty = true;
                                st.commit_editing_field();
                                if was_2fa && !st.vault.connected {
                                    st.post_event(SettingsEvent::Action(SettingsAction::VaultConnect));
                                }
                            }
                            _ => {}
                        }
                        (true, PostAct::None)
                    } else if let Some(hk_act) = st.capturing_hotkey {
                        st.handle_capture_key(hk_act, wparam.0 as u32);
                        (true, PostAct::None)
                    } else if msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE {
                        (true, PostAct::Destroy)
                    } else {
                        (false, PostAct::None)
                    }
                }
                _ => (false, PostAct::None),
            }
        };
        drop(st_guard);
        match post_act {
            PostAct::Destroy => unsafe { let _ = DestroyWindow(hwnd); },
            PostAct::Minimize => unsafe { let _ = ShowWindow(hwnd, SW_MINIMIZE); },
            PostAct::StartCaptionDrag => unsafe {
                let _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
            },
            PostAct::ResizeDpi { pos, pw, ph, dpi } => {
                unsafe {
                    if let Some((x, y)) = pos {
                        let _ = SetWindowPos(hwnd, None, x, y, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
                    } else {
                        let _ = SetWindowPos(hwnd, None, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
                if let Ok(mut st) = unsafe { (*ptr).try_borrow_mut() } {
                    let _ = st.render.resize(pw as u32, ph as u32, dpi);
                    st.redraw();
                }
            }
            PostAct::None => {}
        }
        if handled {
            return LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
