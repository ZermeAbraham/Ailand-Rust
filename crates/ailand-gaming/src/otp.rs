//! Pure Win32 OTP clipboard writer excluded from Win+V history, cloud sync, and Ailand monitor.

use std::ptr;

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_UNICODETEXT: u32 = 13;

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

/// Writes an OTP code to the clipboard while instructing Windows 10/11 & monitors to ignore it.
pub fn copy_otp_excluded(hwnd: HWND, code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    let mut wide: Vec<u16> = code.encode_utf16().collect();
    wide.push(0);
    let txt_bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();

    let mut opened = false;
    for attempt in 0..8 {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            opened = true;
            break;
        }
        if attempt < 7 {
            std::thread::sleep(std::time::Duration::from_millis(6));
        }
    }
    if !opened {
        return false;
    }

    unsafe {
        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            return false;
        }
        let ok_txt = write_global(CF_UNICODETEXT, &txt_bytes);
        if ok_txt {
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
        let _ = CloseClipboard();
        ok_txt
    }
}
