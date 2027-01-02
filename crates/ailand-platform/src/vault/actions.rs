//! Secure Vault clipboard (Win+V excluded + sequence-checked 30 s wipe) and
//! focus-verified Unicode `SendInput` auto-type.

use std::time::Duration;

use ailand_vault::{wipe_units, ActiveContext, FocusedFieldKind};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, SetForegroundWindow};

/// Copies a secret reusing Ailand's existing Win+V / cloud / monitor exclusion helper
/// and returns the clipboard sequence number for safe 30 s auto-clearing.
pub fn copy_secret_excluded(hwnd: HWND, secret: &str) -> Option<u32> {
    if secret.is_empty() {
        return None;
    }
    if !ailand_gaming::copy_otp_excluded(hwnd, secret) {
        return None;
    }
    Some(unsafe { GetClipboardSequenceNumber() })
}

/// Clears the clipboard ONLY if its sequence number still matches the copied secret.
pub fn clear_clipboard_if_unchanged(hwnd: HWND, expected_seq: u32) -> bool {
    let cur = unsafe { GetClipboardSequenceNumber() };
    if cur != expected_seq {
        return false;
    }
    ailand_gaming::clear_clipboard_win32(hwnd)
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// What `auto_type_with_mode` should type based on focused field and available credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoFillMode {
    Both,
    UsernameOnly,
    PasswordOnly,
}

/// Chooses whether to type username only (2-step step 1), password only (focused password field),
/// or `username + TAB + password`.
pub fn decide_autofill_mode(
    ctx: Option<&ActiveContext>,
    has_user: bool,
    has_pass: bool,
) -> AutoFillMode {
    if !has_user && has_pass {
        return AutoFillMode::PasswordOnly;
    }
    if has_user && !has_pass {
        return AutoFillMode::UsernameOnly;
    }
    match ctx.map(|c| (c.focused_field, c.has_password_field)) {
        Some((FocusedFieldKind::Password, _)) => AutoFillMode::PasswordOnly,
        Some((FocusedFieldKind::Username, false)) => AutoFillMode::UsernameOnly,
        _ => AutoFillMode::Both,
    }
}

/// Returns focus to `target_hwnd`, verifies it actually holds foreground focus, and types
/// according to `mode` using `KEYEVENTF_UNICODE`. Wipes UTF-16 buffers immediately.
pub fn auto_type_with_mode(
    island_hwnd: HWND,
    target_hwnd: isize,
    username: &str,
    password: &str,
    mode: AutoFillMode,
) -> bool {
    match mode {
        AutoFillMode::PasswordOnly => auto_type_credentials(island_hwnd, target_hwnd, "", password),
        AutoFillMode::UsernameOnly => auto_type_credentials(island_hwnd, target_hwnd, username, ""),
        AutoFillMode::Both => auto_type_credentials(island_hwnd, target_hwnd, username, password),
    }
}

/// Returns focus to `target_hwnd`, verifies it actually holds foreground focus, and types
/// `[username] + TAB + password` using `KEYEVENTF_UNICODE`. Wipes UTF-16 buffers immediately.
pub fn auto_type_credentials(
    island_hwnd: HWND,
    target_hwnd: isize,
    username: &str,
    password: &str,
) -> bool {
    if target_hwnd == 0 || target_hwnd == island_hwnd.0 as isize {
        return false;
    }
    if username.is_empty() && password.is_empty() {
        return false;
    }
    let tgt = HWND(target_hwnd as *mut _);
    if !unsafe { IsWindow(Some(tgt)).as_bool() } {
        return false;
    }
    unsafe {
        let _ = SetForegroundWindow(tgt);
    }
    std::thread::sleep(Duration::from_millis(80));
    if unsafe { GetForegroundWindow() } != tgt {
        // Never type passwords blindly if focus did not return to the captured window.
        return false;
    }

    let mut inputs: Vec<INPUT> = Vec::with_capacity((username.len() + password.len()) * 2 + 12);
    for mod_vk in [
        VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL, VK_LWIN, VK_RWIN,
    ] {
        if unsafe { (GetAsyncKeyState(mod_vk.0 as i32) as u16) & 0x8000 != 0 } {
            inputs.push(key_input(mod_vk, true));
        }
    }

    let mut user_units: Vec<u16> = username.encode_utf16().collect();
    let mut pass_units: Vec<u16> = password.encode_utf16().collect();

    if !user_units.is_empty() {
        for &u in &user_units {
            inputs.push(unicode_input(u, false));
            inputs.push(unicode_input(u, true));
        }
        if !pass_units.is_empty() {
            inputs.push(key_input(VK_TAB, false));
            inputs.push(key_input(VK_TAB, true));
        }
    }
    for &u in &pass_units {
        inputs.push(unicode_input(u, false));
        inputs.push(unicode_input(u, true));
    }

    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    let ok = sent == inputs.len() as u32;

    wipe_units(&mut user_units);
    wipe_units(&mut pass_units);
    // Clear raw key scan payloads as well.
    for inp in &mut inputs {
        unsafe {
            std::ptr::write_volatile(&mut inp.Anonymous.ki.wScan, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    ok
}
