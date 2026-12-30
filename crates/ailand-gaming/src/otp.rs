//! Pure Win32 OTP clipboard writer (excluded from Win+V history, cloud sync, and Ailand
//! monitor) plus atomic `SendInput` Ctrl+V auto-paste with multi-format backup & restore.

use std::ptr;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
    VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetForegroundWindow, IsWindow, SetForegroundWindow,
    HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

const CF_TEXT: u32 = 1;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;
const MAX_BACKUP_BYTES: usize = 16 * 1024 * 1024;

fn open_clipboard_retry(hwnd: HWND) -> bool {
    for attempt in 0..8 {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return true;
        }
        if attempt < 7 {
            std::thread::sleep(Duration::from_millis(6));
        }
    }
    false
}

fn write_global(fmt: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
            return false;
        };
        let dst = GlobalLock(hmem);
        if dst.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(fmt, Some(HANDLE(hmem.0))).is_err() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        true
    }
}

fn write_exclusion_flags() {
    unsafe {
        for (name, val) in [
            (w!("CanIncludeInClipboardHistory"), [0u8, 0, 0, 0]),
            (w!("CanUploadToCloudClipboard"), [0u8, 0, 0, 0]),
            (
                w!("ExcludeClipboardContentFromMonitorProcessing"),
                [1u8, 0, 0, 0],
            ),
        ] {
            let fmt = RegisterClipboardFormatW(name);
            if fmt != 0 {
                let _ = write_global(fmt, &val);
            }
        }
    }
}

fn is_backup_format(fmt: u32, registered: &[u32]) -> bool {
    matches!(fmt, CF_TEXT | CF_DIB | CF_UNICODETEXT | CF_HDROP | CF_DIBV5)
        || (fmt != 0 && registered.contains(&fmt))
}

fn read_clipboard_backup(hwnd: HWND, otp_code: &str) -> Vec<(u32, Vec<u8>)> {
    if !open_clipboard_retry(hwnd) {
        return Vec::new();
    }
    let registered = unsafe {
        [
            RegisterClipboardFormatW(w!("PNG")),
            RegisterClipboardFormatW(w!("HTML Format")),
            RegisterClipboardFormatW(w!("Rich Text Format")),
            RegisterClipboardFormatW(w!("Preferred DropEffect")),
        ]
    };
    let mut entries: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut total_bytes = 0usize;
    let mut only_otp_text = false;
    unsafe {
        let mut fmt = EnumClipboardFormats(0);
        while fmt != 0 {
            if is_backup_format(fmt, &registered) {
                if let Ok(handle) = GetClipboardData(fmt) {
                    let mem = HGLOBAL(handle.0);
                    let sz = GlobalSize(mem);
                    if sz > 0 && total_bytes.saturating_add(sz) <= MAX_BACKUP_BYTES {
                        let ptr = GlobalLock(mem) as *const u8;
                        if !ptr.is_null() {
                            let bytes = std::slice::from_raw_parts(ptr, sz).to_vec();
                            let _ = GlobalUnlock(mem);
                            if fmt == CF_UNICODETEXT && bytes.len() >= 2 {
                                let units: Vec<u16> = bytes
                                    .as_chunks::<2>()
                                    .0
                                    .iter()
                                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                    .take_while(|&u| u != 0)
                                    .collect();
                                if String::from_utf16_lossy(&units).trim() == otp_code.trim() {
                                    only_otp_text = true;
                                }
                            }
                            total_bytes += sz;
                            entries.push((fmt, bytes));
                        }
                    }
                }
            }
            fmt = EnumClipboardFormats(fmt);
        }
        let _ = CloseClipboard();
    }
    if only_otp_text
        && entries
            .iter()
            .all(|(f, _)| *f == CF_UNICODETEXT || *f == CF_TEXT)
    {
        return Vec::new();
    }
    entries
}

fn restore_clipboard_backup(hwnd: HWND, entries: &[(u32, Vec<u8>)]) -> bool {
    if !open_clipboard_retry(hwnd) {
        return false;
    }
    let ok = unsafe {
        if EmptyClipboard().is_err() {
            false
        } else {
            let mut wrote_any = false;
            for (fmt, bytes) in entries {
                if write_global(*fmt, bytes) {
                    wrote_any = true;
                }
            }
            if wrote_any {
                write_exclusion_flags();
            }
            wrote_any
        }
    };
    unsafe {
        let _ = CloseClipboard();
    }
    ok
}

/// Reads plain Unicode text from the Windows clipboard without touching other formats.
pub fn read_clipboard_text_win32(hwnd: HWND) -> Option<String> {
    if !open_clipboard_retry(hwnd) {
        return None;
    }
    let out = unsafe {
        GetClipboardData(CF_UNICODETEXT).ok().and_then(|handle| {
            let mem = HGLOBAL(handle.0);
            let ptr = GlobalLock(mem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max_units = GlobalSize(mem) / 2;
            if max_units == 0 {
                let _ = GlobalUnlock(mem);
                return None;
            }
            let cap = max_units.min(65_536);
            let mut len = 0usize;
            while len < cap && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(mem);
            Some(s)
        })
    };
    unsafe {
        let _ = CloseClipboard();
    }
    out
}

/// Writes plain Unicode text back to the clipboard (used to restore the user's previous value).
pub fn write_clipboard_text_plain(hwnd: HWND, text: &str) -> bool {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
    if !open_clipboard_retry(hwnd) {
        return false;
    }
    let ok = unsafe { EmptyClipboard().is_ok() && write_global(CF_UNICODETEXT, &bytes) };
    unsafe {
        let _ = CloseClipboard();
    }
    ok
}

/// Empties the clipboard cleanly so no OTP remnant remains if the clipboard was previously empty.
pub fn clear_clipboard_win32(hwnd: HWND) -> bool {
    if !open_clipboard_retry(hwnd) {
        return false;
    }
    let ok = unsafe { EmptyClipboard().is_ok() };
    unsafe {
        let _ = CloseClipboard();
    }
    ok
}

/// Writes an OTP code to the clipboard while instructing Windows 10/11 & monitors to ignore it.
pub fn copy_otp_excluded(hwnd: HWND, code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    let mut wide: Vec<u16> = code.encode_utf16().collect();
    wide.push(0);
    let txt_bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();

    if !open_clipboard_retry(hwnd) {
        return false;
    }

    unsafe {
        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            return false;
        }
        let ok_txt = write_global(CF_UNICODETEXT, &txt_bytes);
        if ok_txt {
            write_exclusion_flags();
        }
        let _ = CloseClipboard();
        ok_txt
    }
}

pub fn capture_foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

fn make_key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Atomically pastes an OTP into `target_hwnd` via excluded clipboard + `SendInput` Ctrl+V,
/// then restores the previous clipboard formats (images, files, HTML/RTF, text) with Win+V
/// exclusion flags using a thread-local message-only HWND, only if the sequence number is unchanged.
pub fn paste_otp_into_window(owner_hwnd: HWND, target_hwnd: isize, code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    let backup = read_clipboard_backup(owner_hwnd, code);
    if !copy_otp_excluded(owner_hwnd, code) {
        return false;
    }
    let otp_seq = unsafe { GetClipboardSequenceNumber() };

    let mut focus_ok = true;
    if target_hwnd != 0 && target_hwnd != owner_hwnd.0 as isize {
        let tgt = HWND(target_hwnd as *mut _);
        if unsafe { IsWindow(Some(tgt)).as_bool() } {
            unsafe {
                let _ = SetForegroundWindow(tgt);
            }
            std::thread::sleep(Duration::from_millis(45));
            focus_ok = unsafe { GetForegroundWindow() } == tgt;
        } else {
            focus_ok = false;
        }
    }

    let sent_ok = if focus_ok {
        let mut inputs: Vec<INPUT> = Vec::with_capacity(12);
        for mod_vk in [
            VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL,
        ] {
            if unsafe { (GetAsyncKeyState(mod_vk.0 as i32) as u16) & 0x8000 != 0 } {
                inputs.push(make_key_input(mod_vk, true));
            }
        }
        inputs.push(make_key_input(VK_CONTROL, false));
        inputs.push(make_key_input(VK_V, false));
        inputs.push(make_key_input(VK_V, true));
        inputs.push(make_key_input(VK_CONTROL, true));
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        sent == inputs.len() as u32
    } else {
        false
    };

    let _ = std::thread::Builder::new()
        .name("ailand-otp-restore".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            if unsafe { GetClipboardSequenceNumber() } != otp_seq {
                return;
            }
            // Create a thread-local message-only HWND so OpenClipboard is never called cross-thread.
            let local_hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    PCWSTR::null(),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
            };
            let Ok(hwnd) = local_hwnd else {
                return;
            };
            if !backup.is_empty() {
                let _ = restore_clipboard_backup(hwnd, &backup);
            } else {
                let _ = clear_clipboard_win32(hwnd);
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        });
    sent_ok
}
