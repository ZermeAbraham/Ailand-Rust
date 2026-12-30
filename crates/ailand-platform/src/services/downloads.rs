//! Zero-polling kernel-event download monitor (`ReadDirectoryChangesW` on `FOLDERID_Downloads`).
//! Tracks active partial browser files (`.crdownload`, `.part`, etc.) and samples their size
//! every 800 ms ONLY while a partial file exists (returns to `INFINITE` wait / 0% CPU when idle).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT,
    WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const DEDUP_WINDOW: Duration = Duration::from_secs(5);
const ACTIVE_SAMPLE_MS: u32 = 800;

#[derive(Debug, Clone)]
pub struct CompletedDownload {
    pub file_name: String,
    pub full_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Progress { file_name: String, bytes: u64 },
    Cleared,
    Completed(CompletedDownload),
}

/// Filters out browser partial/temporary files and system metadata files.
pub fn is_temp_download_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() || low == "desktop.ini" || low == "thumbs.db" || low.starts_with("~$") {
        return true;
    }
    const TEMP_EXTS: &[&str] = &[
        ".crdownload",
        ".part",
        ".tmp",
        ".opdownload",
        ".download",
        ".partial",
        ".aria2",
    ];
    TEMP_EXTS.iter().any(|ext| low.ends_with(ext))
}

fn clean_partial_display_name(name: &str) -> String {
    let low = name.to_ascii_lowercase();
    for ext in [
        ".crdownload",
        ".opdownload",
        ".download",
        ".partial",
        ".part",
        ".aria2",
        ".tmp",
    ] {
        if low.ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

fn downloads_folder() -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast()));
        path_str.map(PathBuf::from).filter(|p| p.is_dir())
    }
}

fn post_notify(hwnd_raw: isize, notify_msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), notify_msg, WPARAM(0), LPARAM(0));
    }
}

pub struct DownloadMonitor {
    rx: Receiver<DownloadEvent>,
    stop_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for DownloadMonitor {}

impl DownloadMonitor {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let dir = downloads_folder()?;
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("ailand-downloads".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_watch_loop(&dir, hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe { let _ = CloseHandle(stop_event); }
                return None;
            }
        };
        Some(Self { rx, stop_event, worker: Some(worker) })
    }

    pub fn drain(&self) -> Vec<DownloadEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for DownloadMonitor {
    fn drop(&mut self) {
        unsafe { let _ = SetEvent(self.stop_event); }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe { let _ = CloseHandle(self.stop_event); }
    }
}

fn arm_watch(h_dir: HANDLE, io_event: HANDLE, buf: &mut [u32], ov: &mut OVERLAPPED) -> bool {
    unsafe { let _ = ResetEvent(io_event); }
    *ov = OVERLAPPED {
        hEvent: io_event,
        ..Default::default()
    };
    let mut bytes_ret = 0u32;
    let issued = unsafe {
        ReadDirectoryChangesW(
            h_dir,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(buf) as u32,
            false,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
            Some(&mut bytes_ret),
            Some(ov),
            None,
        )
    };
    issued.is_ok() || unsafe { GetLastError() } == ERROR_IO_PENDING
}

fn run_watch_loop(
    dir: &Path,
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    tx: Sender<DownloadEvent>,
) {
    let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
    wide.push(0);

    let Ok(h_dir) = (unsafe {
        CreateFileW(
            windows::core::PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    }) else {
        return;
    };
    let Ok(io_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
        unsafe { let _ = CloseHandle(h_dir); }
        return;
    };

    let mut buf_u32 = vec![0u32; 2048];
    let buf_byte_len = buf_u32.len() * 4;
    let mut ov = Box::new(OVERLAPPED::default());
    let mut io_pending = arm_watch(h_dir, io_event, &mut buf_u32, &mut ov);
    if !io_pending {
        unsafe {
            let _ = CloseHandle(io_event);
            let _ = CloseHandle(h_dir);
        }
        return;
    }

    let mut recent: HashMap<String, Instant> = HashMap::new();
    let mut active_partials: HashMap<PathBuf, (String, u64)> = HashMap::new();
    let handles = [io_event, stop_event];

    loop {
        // Strictly 0% polling when no partial browser download exists!
        let wait_ms = if active_partials.is_empty() { INFINITE } else { ACTIVE_SAMPLE_MS };
        let wait = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        if wait == WAIT_OBJECT_0 {
            let mut n = 0u32;
            let got = unsafe { GetOverlappedResult(h_dir, &*ov, &mut n, false) }.is_ok();
            io_pending = arm_watch(h_dir, io_event, &mut buf_u32, &mut ov);
            if !got || n == 0 {
                if !io_pending { break; }
                continue;
            }
            let slice = unsafe {
                std::slice::from_raw_parts(
                    buf_u32.as_ptr().cast::<u8>(),
                    (n as usize).min(buf_byte_len),
                )
            };
            let now = Instant::now();
            recent.retain(|_, t| now.duration_since(*t) < DEDUP_WINDOW);
            let mut offset = 0usize;
            while offset + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName) <= slice.len() {
                if !offset.is_multiple_of(4) {
                    break;
                }
                let info_ptr = slice[offset..].as_ptr() as *const FILE_NOTIFY_INFORMATION;
                let info = unsafe { &*info_ptr };
                let action = info.Action;
                let name_bytes = info.FileNameLength as usize;
                let name_start = offset + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
                if name_bytes >= 2 && name_bytes.is_multiple_of(2) && name_start + name_bytes <= slice.len() {
                    let units: Vec<u16> = slice[name_start..name_start + name_bytes]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    let rel_name = String::from_utf16_lossy(&units);
                    let full = dir.join(&rel_name);
                    let is_temp = is_temp_download_name(&rel_name);

                    if is_temp && (action == FILE_ACTION_REMOVED || action == FILE_ACTION_RENAMED_OLD_NAME) {
                        if active_partials.remove(&full).is_some() && active_partials.is_empty() {
                            let _ = tx.send(DownloadEvent::Cleared);
                            post_notify(hwnd_raw, notify_msg);
                        }
                    } else if is_temp && (action == FILE_ACTION_ADDED || action == FILE_ACTION_MODIFIED || action == FILE_ACTION_RENAMED_NEW_NAME) {
                        let bytes = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
                        let disp = clean_partial_display_name(&rel_name);
                        let should_emit = match active_partials.get(&full) {
                            Some((_, prev)) => bytes != *prev,
                            None => true,
                        };
                        active_partials.insert(full, (disp.clone(), bytes));
                        if should_emit && bytes > 0 {
                            let _ = tx.send(DownloadEvent::Progress { file_name: disp, bytes });
                            post_notify(hwnd_raw, notify_msg);
                        }
                    } else if (action == FILE_ACTION_ADDED || action == FILE_ACTION_RENAMED_NEW_NAME) && !is_temp {
                        let key = full.to_string_lossy().to_ascii_lowercase();
                        if let std::collections::hash_map::Entry::Vacant(e) = recent.entry(key) {
                            if let Ok(meta) = std::fs::metadata(&full) {
                                if meta.is_file() && meta.len() > 0 {
                                    e.insert(now);
                                    let file_name = full
                                        .file_name()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or(rel_name);
                                    let _ = tx.send(DownloadEvent::Completed(CompletedDownload {
                                        file_name,
                                        full_path: full.to_string_lossy().into_owned(),
                                        size_bytes: meta.len(),
                                    }));
                                    post_notify(hwnd_raw, notify_msg);
                                }
                            }
                        }
                    }
                }
                if info.NextEntryOffset == 0 {
                    break;
                }
                offset += info.NextEntryOffset as usize;
            }
            if !io_pending {
                break;
            }
        } else if wait == WAIT_TIMEOUT {
            // Sample metadata length ONLY for currently active browser partial downloads.
            let mut missing = Vec::new();
            let mut emit = None;
            for (path, (disp, last_bytes)) in &mut active_partials {
                match std::fs::metadata(path) {
                    Ok(meta) if meta.is_file() => {
                        let sz = meta.len();
                        if sz != *last_bytes {
                            *last_bytes = sz;
                            if sz > 0 {
                                emit = Some((disp.clone(), sz));
                            }
                        }
                    }
                    _ => missing.push(path.clone()),
                }
            }
            for p in missing {
                active_partials.remove(&p);
            }
            if let Some((file_name, bytes)) = emit {
                let _ = tx.send(DownloadEvent::Progress { file_name, bytes });
                post_notify(hwnd_raw, notify_msg);
            } else if active_partials.is_empty() {
                let _ = tx.send(DownloadEvent::Cleared);
                post_notify(hwnd_raw, notify_msg);
            }
        } else {
            break;
        }
    }

    if io_pending {
        unsafe {
            let _ = CancelIoEx(h_dir, Some(&*ov));
            let mut n = 0u32;
            let _ = GetOverlappedResult(h_dir, &*ov, &mut n, true);
        }
    }
    unsafe {
        let _ = CloseHandle(io_event);
        let _ = CloseHandle(h_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_partial_and_system_download_files() {
        assert!(is_temp_download_name("setup.exe.crdownload"));
        assert!(is_temp_download_name("movie.mkv.part"));
        assert!(is_temp_download_name("doc.tmp"));
        assert!(is_temp_download_name("file.opdownload"));
        assert!(is_temp_download_name("~$notes.docx"));
        assert!(is_temp_download_name("desktop.ini"));
        assert!(!is_temp_download_name("Ailand-Release.zip"));
        assert!(!is_temp_download_name("factura_2026.pdf"));
        assert_eq!(clean_partial_display_name("game.zip.crdownload"), "game.zip");
    }

    #[test]
    fn file_notify_information_filename_offset_matches_win32_layout() {
        let name_off = std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
        assert_eq!(name_off, 12);

        let name_utf16: Vec<u16> = "setup.exe".encode_utf16().collect();
        let name_bytes = name_utf16.len() * 2;
        let mut buf = vec![0u8; name_off + name_bytes];
        buf[0..4].copy_from_slice(&0u32.to_le_bytes());
        buf[4..8].copy_from_slice(&FILE_ACTION_ADDED.0.to_le_bytes());
        buf[8..12].copy_from_slice(&(name_bytes as u32).to_le_bytes());
        for (i, u) in name_utf16.iter().enumerate() {
            let off = name_off + i * 2;
            buf[off..off + 2].copy_from_slice(&u.to_le_bytes());
        }

        let info = unsafe { &*(buf.as_ptr() as *const FILE_NOTIFY_INFORMATION) };
        let parsed_len = info.FileNameLength as usize;
        let units: Vec<u16> = buf[name_off..name_off + parsed_len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16_lossy(&units), "setup.exe");
    }
}
