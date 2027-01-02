//! Zero-polling kernel-event download monitor (`ReadDirectoryChangesW`).
//! Watches `Downloads`, `Desktop`, Chromium custom download dirs, AND Chromium `History`
//! profiles for exact `0..=100%` progress in any destination folder.
//! Strictly `INFINITE` wait (0% CPU) when no download is active; samples every 800 ms ONLY
//! while a download is actively in progress.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::downloads_chromium::{
    check_chromium_completed, discover_chromium_dirs, query_active_chromium_download,
    query_active_chromium_download_in_dir, ActiveChromiumDownload,
};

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
    Progress {
        file_name: String,
        bytes: u64,
        total_bytes: Option<u64>,
    },
    Cleared,
    Completed(CompletedDownload),
}

pub fn is_temp_download_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() || low == "desktop.ini" || low == "thumbs.db" || low.starts_with("~$") {
        return true;
    }
    const TEMP_EXTS: &[&str] = &[
        ".crdownload", ".part", ".tmp", ".opdownload", ".download", ".partial", ".aria2",
    ];
    TEMP_EXTS.iter().any(|ext| low.ends_with(ext))
}

fn clean_partial_display_name(name: &str) -> String {
    let low = name.to_ascii_lowercase();
    for ext in [
        ".crdownload", ".opdownload", ".download", ".partial", ".part", ".aria2", ".tmp",
    ] {
        if low.ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

fn known_dir(folder: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok()?;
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
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ailand-downloads".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_watch_loop(hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
            })
            .ok()?;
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

struct DirWatch {
    dir: PathBuf,
    is_profile: bool,
    h_dir: HANDLE,
    event: HANDLE,
    buf: Vec<u32>,
    ov: Box<OVERLAPPED>,
    pending: bool,
}

impl DirWatch {
    fn open(dir: PathBuf, is_profile: bool) -> Option<Self> {
        let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
        wide.push(0);
        let h_dir = unsafe {
            CreateFileW(
                windows::core::PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
            .ok()?
        };
        let Ok(event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            unsafe { let _ = CloseHandle(h_dir); }
            return None;
        };
        let mut w = Self {
            dir,
            is_profile,
            h_dir,
            event,
            buf: vec![0u32; 1024],
            ov: Box::new(OVERLAPPED::default()),
            pending: false,
        };
        if !w.rearm() {
            return None;
        }
        Some(w)
    }

    fn rearm(&mut self) -> bool {
        unsafe { let _ = ResetEvent(self.event); }
        *self.ov = OVERLAPPED { hEvent: self.event, ..Default::default() };
        let mut ret = 0u32;
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.h_dir,
                self.buf.as_mut_ptr().cast(),
                (self.buf.len() * 4) as u32,
                !self.is_profile,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                Some(&mut ret),
                Some(&mut *self.ov),
                None,
            )
        };
        self.pending = ok.is_ok() || unsafe { GetLastError() } == ERROR_IO_PENDING;
        self.pending
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        if self.pending {
            unsafe {
                let _ = CancelIoEx(self.h_dir, Some(&*self.ov));
                let mut n = 0u32;
                let _ = GetOverlappedResult(self.h_dir, &*self.ov, &mut n, true);
            }
        }
        unsafe {
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.h_dir);
        }
    }
}

fn collect_notify_entries(buf_u32: &[u32], bytes_len: usize) -> Vec<(u32, String)> {
    let slice = unsafe {
        std::slice::from_raw_parts(buf_u32.as_ptr().cast::<u8>(), bytes_len.min(buf_u32.len() * 4))
    };
    let mut out = Vec::new();
    let mut offset = 0usize;
    let name_off = std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
    while offset + name_off <= slice.len() {
        if !offset.is_multiple_of(4) {
            break;
        }
        let info = unsafe { &*(slice[offset..].as_ptr() as *const FILE_NOTIFY_INFORMATION) };
        let n_bytes = info.FileNameLength as usize;
        if n_bytes >= 2 && n_bytes.is_multiple_of(2) && offset + name_off + n_bytes <= slice.len() {
            let units: Vec<u16> = slice[offset + name_off..offset + name_off + n_bytes]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            out.push((info.Action.0, String::from_utf16_lossy(&units)));
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        offset += info.NextEntryOffset as usize;
    }
    out
}

fn run_watch_loop(hwnd_raw: isize, notify_msg: u32, stop_event: HANDLE, tx: Sender<DownloadEvent>) {
    let (profile_dirs, custom_dl_dirs) = discover_chromium_dirs();
    let mut seen_dl = HashSet::new();
    let mut watches = Vec::new();

    for cand in [known_dir(&FOLDERID_Downloads), known_dir(&FOLDERID_Desktop)]
        .into_iter()
        .flatten()
        .chain(custom_dl_dirs)
    {
        if seen_dl.insert(cand.to_string_lossy().to_ascii_lowercase()) {
            if let Some(w) = DirWatch::open(cand, false) {
                watches.push(w);
            }
        }
    }
    for prof in &profile_dirs {
        if let Some(w) = DirWatch::open(prof.clone(), true) {
            watches.push(w);
        }
    }
    if watches.is_empty() {
        return;
    }

    let mut handles = Vec::with_capacity(watches.len() + 1);
    handles.push(stop_event);
    for w in &watches {
        handles.push(w.event);
    }

    let mut recent_done: HashMap<String, Instant> = HashMap::new();
    let mut active_partials: HashMap<PathBuf, (String, u64)> = HashMap::new();
    let mut active_chromium: Option<ActiveChromiumDownload> =
        query_active_chromium_download(&profile_dirs);
    let mut pending_history_retries: u8 = 0;
    let mut pending_history_dir: Option<PathBuf> = None;

    if let Some(ref cr) = active_chromium {
        let _ = tx.send(DownloadEvent::Progress {
            file_name: cr.file_name.clone(),
            bytes: cr.received_bytes,
            total_bytes: (cr.total_bytes > 0).then_some(cr.total_bytes),
        });
        post_notify(hwnd_raw, notify_msg);
    }

    loop {
        let has_active = !active_partials.is_empty() || active_chromium.is_some();
        let wait_ms = if pending_history_retries > 0 && active_chromium.is_none() {
            350
        } else if has_active {
            ACTIVE_SAMPLE_MS
        } else {
            INFINITE
        };
        let res = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        let base = WAIT_OBJECT_0.0;
        if res.0 == base {
            break;
        }
        let now = Instant::now();
        recent_done.retain(|_, t| now.duration_since(*t) < DEDUP_WINDOW);

        if res != WAIT_TIMEOUT {
            let idx = (res.0 - base) as usize;
            if idx < 1 || idx > watches.len() {
                break;
            }
            let w = &mut watches[idx - 1];
            let mut n = 0u32;
            let got = unsafe { GetOverlappedResult(w.h_dir, &*w.ov, &mut n, false) }.is_ok();
            let entries = if got && n > 0 { collect_notify_entries(&w.buf, n as usize) } else { Vec::new() };
            let dir_path = w.dir.clone();
            let is_profile = w.is_profile;
            w.rearm();

            if is_profile {
                let hist_touched = entries.iter().any(|(_, name)| {
                    name.to_ascii_lowercase().starts_with("history")
                });
                if hist_touched {
                    let prev_target = active_chromium.as_ref().map(|c| c.target_path.clone());
                    let next_cr = query_active_chromium_download_in_dir(&dir_path);
                    if let Some(ref cr) = next_cr {
                        pending_history_retries = 0;
                        pending_history_dir = None;
                        let _ = tx.send(DownloadEvent::Progress {
                            file_name: cr.file_name.clone(),
                            bytes: cr.received_bytes,
                            total_bytes: (cr.total_bytes > 0).then_some(cr.total_bytes),
                        });
                        post_notify(hwnd_raw, notify_msg);
                    } else if let Some(prev_t) = prev_target {
                        pending_history_retries = 0;
                        pending_history_dir = None;
                        if let Some(done) = check_chromium_completed(&profile_dirs, &prev_t) {
                            let key = done.target_path.to_ascii_lowercase();
                            if recent_done.insert(key, now).is_none() {
                                let _ = tx.send(DownloadEvent::Completed(CompletedDownload {
                                    file_name: done.file_name,
                                    full_path: done.target_path,
                                    size_bytes: done.total_bytes,
                                }));
                            }
                        } else if active_partials.is_empty() {
                            let _ = tx.send(DownloadEvent::Cleared);
                        }
                        post_notify(hwnd_raw, notify_msg);
                    } else {
                        // Single delayed retry on the touched profile only (History-journal may flush right after).
                        pending_history_retries = 1;
                        pending_history_dir = Some(dir_path.clone());
                    }
                    active_chromium = next_cr;
                }
            } else {
                for (action, rel_name) in entries {
                    let full = dir_path.join(&rel_name);
                    let is_temp = is_temp_download_name(&rel_name);
                    if is_temp && (action == FILE_ACTION_REMOVED.0 || action == FILE_ACTION_RENAMED_OLD_NAME.0) {
                        if active_partials.remove(&full).is_some() && active_partials.is_empty() && active_chromium.is_none() {
                            let _ = tx.send(DownloadEvent::Cleared);
                            post_notify(hwnd_raw, notify_msg);
                        }
                    } else if is_temp && (action == FILE_ACTION_ADDED.0 || action == FILE_ACTION_MODIFIED.0 || action == FILE_ACTION_RENAMED_NEW_NAME.0) {
                        let bytes = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
                        let disp = clean_partial_display_name(&rel_name);
                        let prev = active_partials.insert(full, (disp.clone(), bytes)).map(|(_, b)| b);
                        if active_chromium.is_none() {
                            active_chromium = query_active_chromium_download(&profile_dirs);
                        }
                        let total = active_chromium
                            .as_ref()
                            .and_then(|c| (c.total_bytes > 0).then_some(c.total_bytes));
                        if (prev != Some(bytes) && bytes > 0) || (prev.is_none() && total.is_some()) {
                            let show_bytes = active_chromium
                                .as_ref()
                                .map(|c| c.received_bytes.max(bytes))
                                .unwrap_or(bytes);
                            let _ = tx.send(DownloadEvent::Progress {
                                file_name: disp,
                                bytes: show_bytes,
                                total_bytes: total,
                            });
                            post_notify(hwnd_raw, notify_msg);
                        }
                    } else if (action == FILE_ACTION_ADDED.0 || action == FILE_ACTION_RENAMED_NEW_NAME.0) && !is_temp {
                        let key = full.to_string_lossy().to_ascii_lowercase();
                        if let std::collections::hash_map::Entry::Vacant(e) = recent_done.entry(key) {
                            if let Ok(meta) = std::fs::metadata(&full) {
                                if meta.is_file() && meta.len() > 0 {
                                    e.insert(now);
                                    let file_name = full.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(rel_name);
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
            }
        } else {
            // WAIT_TIMEOUT: sample active downloads or finish single History-journal retry.
            if active_chromium.is_none() && (pending_history_retries > 0 || !active_partials.is_empty()) {
                let retry_dir = pending_history_dir.take();
                pending_history_retries = pending_history_retries.saturating_sub(1);
                let found = if let Some(ref dir) = retry_dir {
                    query_active_chromium_download_in_dir(dir)
                } else {
                    query_active_chromium_download(&profile_dirs)
                };
                if let Some(cr) = found {
                    pending_history_retries = 0;
                    let _ = tx.send(DownloadEvent::Progress {
                        file_name: cr.file_name.clone(),
                        bytes: cr.received_bytes,
                        total_bytes: (cr.total_bytes > 0).then_some(cr.total_bytes),
                    });
                    post_notify(hwnd_raw, notify_msg);
                    active_chromium = Some(cr);
                    continue;
                }
            }
            if let Some(prev_cr) = active_chromium.take() {
                if let Some(cr) = query_active_chromium_download(&profile_dirs) {
                    let _ = tx.send(DownloadEvent::Progress {
                        file_name: cr.file_name.clone(),
                        bytes: cr.received_bytes,
                        total_bytes: (cr.total_bytes > 0).then_some(cr.total_bytes),
                    });
                    post_notify(hwnd_raw, notify_msg);
                    active_chromium = Some(cr);
                } else if let Some(done) = check_chromium_completed(&profile_dirs, &prev_cr.target_path) {
                    let key = done.target_path.to_ascii_lowercase();
                    if recent_done.insert(key, now).is_none() {
                        let _ = tx.send(DownloadEvent::Completed(CompletedDownload {
                            file_name: done.file_name,
                            full_path: done.target_path,
                            size_bytes: done.total_bytes,
                        }));
                    }
                    post_notify(hwnd_raw, notify_msg);
                } else if active_partials.is_empty() {
                    let _ = tx.send(DownloadEvent::Cleared);
                    post_notify(hwnd_raw, notify_msg);
                }
            } else {
                let mut missing = Vec::new();
                let mut emit = None;
                for (path, (disp, last_bytes)) in &mut active_partials {
                    match std::fs::metadata(path) {
                        Ok(meta) if meta.is_file() => {
                            let sz = meta.len();
                            if sz != *last_bytes {
                                *last_bytes = sz;
                                if sz > 0 { emit = Some((disp.clone(), sz)); }
                            }
                        }
                        _ => missing.push(path.clone()),
                    }
                }
                for p in missing { active_partials.remove(&p); }
                if let Some((file_name, bytes)) = emit {
                    let _ = tx.send(DownloadEvent::Progress { file_name, bytes, total_bytes: None });
                    post_notify(hwnd_raw, notify_msg);
                } else if active_partials.is_empty() {
                    let _ = tx.send(DownloadEvent::Cleared);
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_partial_and_system_download_files() {
        assert!(is_temp_download_name("setup.exe.crdownload"));
        assert!(is_temp_download_name("movie.mkv.part"));
        assert!(!is_temp_download_name("factura_2026.pdf"));
        assert_eq!(clean_partial_display_name("game.zip.crdownload"), "game.zip");
    }
}
