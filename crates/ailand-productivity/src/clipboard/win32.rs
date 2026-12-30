//! Low-level Win32 clipboard lock guard, memory helpers, and Win+V exclusion checks.

use std::path::PathBuf;
use std::ptr;
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

pub(super) const CF_DIB: u32 = 8;
pub(super) const CF_UNICODETEXT: u32 = 13;
pub(super) const CF_HDROP: u32 = 15;
pub(super) const CF_DIBV5: u32 = 17;

/// Checks Windows standard exclusion formats set by password managers & Win+V OTP.
pub fn is_clipboard_excluded_from_monitor() -> bool {
    unsafe {
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
        ] {
            let fmt = RegisterClipboardFormatW(name);
            if fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok() {
                return true;
            }
        }
    }
    false
}

pub(super) struct ClipboardGuard;

impl ClipboardGuard {
    pub fn open(hwnd: HWND) -> Option<Self> {
        for attempt in 0..8 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            if attempt < 7 {
                std::thread::sleep(Duration::from_millis(6));
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub(super) fn read_global_bytes(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = GetClipboardData(fmt).ok()?;
        let hmem = HGLOBAL(handle.0);
        let size = GlobalSize(hmem);
        if size == 0 || size > 64 * 1024 * 1024 {
            return None;
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(hmem);
        Some(out)
    }
}

pub(super) fn read_unicode_text_locked() -> Option<String> {
    let bytes = read_global_bytes(CF_UNICODETEXT)?;
    let mut wide = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            break;
        }
        wide.push(code);
    }
    let text = String::from_utf16_lossy(&wide);
    (!text.trim().is_empty()).then_some(text)
}

pub(super) fn read_hdrop_files_locked() -> Option<Vec<PathBuf>> {
    unsafe {
        let handle = GetClipboardData(CF_HDROP).ok()?;
        let hdrop = HDROP(handle.0);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        if count == 0 {
            return None;
        }
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf));
            if got > 0 {
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..got as usize])));
            }
        }
        (!paths.is_empty()).then_some(paths)
    }
}

pub(super) fn write_global_bytes(fmt: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(fmt, Some(HANDLE(hmem.0))).is_err() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        true
    }
}
