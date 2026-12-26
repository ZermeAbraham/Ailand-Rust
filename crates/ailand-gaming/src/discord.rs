//! Lazy Discord Local RPC Named Pipe helper (`\\.\pipe\discord-ipc-0..9`).
//! Zero background threads and zero polling when disabled.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

const GENERIC_RW: u32 = 0xC000_0000;

/// Probes whether a local Discord desktop client IPC pipe is currently open.
pub fn is_discord_ipc_available() -> bool {
    for idx in 0..10 {
        let pipe = HSTRING::from(format!(r"\\.\pipe\discord-ipc-{idx}"));
        unsafe {
            if let Ok(h) = CreateFileW(
                PCWSTR(pipe.as_ptr()),
                GENERIC_RW,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            ) {
                if h != INVALID_HANDLE_VALUE {
                    let _ = CloseHandle(h);
                    return true;
                }
            }
        }
    }
    false
}
