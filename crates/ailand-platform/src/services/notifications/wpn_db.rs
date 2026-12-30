//! Passive read-only monitor for Windows `wpndatabase.db` (zero COM/WinRT polling).
//! Watches `%LOCALAPPDATA%\Microsoft\Windows\Notifications\` with persistent overlapped
//! `ReadDirectoryChangesW` and checks `GetFileAttributesExW` file stamps before touching SQLite.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::extract_wpn_toast_texts;
use ailand_storage::{WinSqlite, SQLITE_ROW};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileAttributesExW, GetFileExInfoStandard, ReadDirectoryChangesW,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, WaitForMultipleObjects, INFINITE,
};

use super::{post_notify, IncomingNotification, NotificationEvent};

const FILETIME_EPOCH_OFFSET: i64 = 11_644_473_600;
const TICKS_PER_SEC: i64 = 10_000_000;
const STAMP_FALLBACK_ACTIVE_MS: u32 = 1_500;

type FileStamp = (u64, u64); // (file_size, last_write_filetime)
type DbStamp = (FileStamp, Option<FileStamp>);

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn wpndb_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = PathBuf::from(local)
        .join("Microsoft")
        .join("Windows")
        .join("Notifications")
        .join("wpndatabase.db");
    p.is_file().then_some(p)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let mut wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    wide.push(0);
    let mut info = WIN32_FILE_ATTRIBUTE_DATA::default();
    let ok = unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            (&mut info as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
        )
    };
    if ok.is_err() {
        return None;
    }
    let size = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);
    let mtime = ((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
        | (info.ftLastWriteTime.dwLowDateTime as u64);
    Some((size, mtime))
}

fn read_stamp(db_path: &Path) -> Option<DbStamp> {
    let main = file_stamp(db_path)?;
    let wal = file_stamp(&db_path.with_extension("db-wal"));
    Some((main, wal))
}

fn friendly_app_name(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return "Sistema".into();
    }
    let base = trimmed.split('!').next().unwrap_or(trimmed);
    let tail = base.split(['\\', '/']).next_back().unwrap_or(base);
    let short = if let Some(idx) = tail.find('_') {
        &tail[..idx]
    } else {
        tail
    };
    let last_seg = short.rsplit('.').next().unwrap_or(short);
    if last_seg.is_empty() {
        "Sistema".into()
    } else {
        last_seg.to_string()
    }
}

fn now_filetime_ticks() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (secs + FILETIME_EPOCH_OFFSET) * TICKS_PER_SEC
}

/// Scans `wpndatabase.db` strictly read-only. Returns `None` if schema/file is inaccessible.
fn scan_wpn_db(
    db_path: &Path,
    seen_sigs: &mut HashMap<i64, u64>,
    emit: bool,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<NotificationEvent>,
) -> Option<()> {
    let db = WinSqlite::open_readonly(db_path)?;
    let now_ft = now_filetime_ticks();
    let stmt = db.prepare(
        "SELECT n.Id, n.Payload, h.PrimaryId FROM Notification n \
         JOIN NotificationHandler h ON h.RecordId = n.HandlerId \
         WHERE n.Type = 'toast' AND (coalesce(n.ExpiryTime, 0) = 0 OR n.ExpiryTime > ?1);",
    )?;
    stmt.bind_int64(1, now_ft);

    let mut rows: Vec<(i64, String, String)> = Vec::new();
    while stmt.step() == SQLITE_ROW {
        rows.push((stmt.col_int64(0), stmt.col_text(1), stmt.col_text(2)));
    }
    drop(stmt);

    let mut emitted_any = false;
    let mut fresh_sigs = HashMap::with_capacity(rows.len());
    for (id, payload, aumid) in rows {
        let vals = if payload.contains('{') {
            read_notification_data(&db, id)
        } else {
            Vec::new()
        };
        let (title, body) = extract_wpn_toast_texts(&payload, &vals);
        if title.is_empty() && body.is_empty() {
            continue;
        }
        let app_name = friendly_app_name(&aumid);
        let sig_input = format!("{aumid}\0{title}\0{body}");
        let sig = fnv1a_64(sig_input.as_bytes());
        fresh_sigs.insert(id, sig);
        if seen_sigs.get(&id).copied() == Some(sig) {
            continue;
        }
        seen_sigs.insert(id, sig);
        if emit && !aumid.to_ascii_lowercase().contains("ailand") {
            let _ = tx.send(NotificationEvent::Incoming(IncomingNotification {
                aumid,
                app_name,
                title,
                body,
            }));
            emitted_any = true;
        }
    }
    if seen_sigs.len() > 500 {
        *seen_sigs = fresh_sigs;
    }
    if emitted_any {
        post_notify(hwnd_raw, notify_msg);
    }
    Some(())
}

fn read_notification_data(db: &WinSqlite, notif_id: i64) -> Vec<(String, String)> {
    let Some(stmt) = db.prepare("SELECT Key, Value FROM NotificationData WHERE NotificationId = ?1;") else {
        return Vec::new();
    };
    stmt.bind_int64(1, notif_id);
    let mut out = Vec::new();
    while stmt.step() == SQLITE_ROW {
        out.push((stmt.col_text(0), stmt.col_text(1)));
    }
    out
}

fn arm_dir_watch(hd: HANDLE, ie: HANDLE, buf: &mut [u32], ov: &mut OVERLAPPED) -> bool {
    unsafe { let _ = ResetEvent(ie); }
    *ov = OVERLAPPED {
        hEvent: ie,
        ..Default::default()
    };
    let mut ret = 0u32;
    let res = unsafe {
        ReadDirectoryChangesW(
            hd,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(buf) as u32,
            false,
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
            Some(&mut ret),
            Some(ov),
            None,
        )
    };
    res.is_ok() || unsafe { GetLastError() } == ERROR_IO_PENDING
}

/// Runs the passive `wpndatabase.db` watcher loop. Returns `false` if unavailable so caller
/// can fall back cleanly to WinRT `UserNotificationListener`.
pub(super) fn run_wpndb_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    wake_event: HANDLE,
    suspended: &Arc<AtomicBool>,
    tx: &Sender<NotificationEvent>,
) -> bool {
    let Some(db_path) = wpndb_path() else {
        return false;
    };
    let mut seen_sigs: HashMap<i64, u64> = HashMap::new();
    if scan_wpn_db(&db_path, &mut seen_sigs, false, hwnd_raw, notify_msg, tx).is_none() {
        return false;
    }

    let Some(dir) = db_path.parent() else {
        return false;
    };
    let mut wide_dir: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
    wide_dir.push(0);
    let Ok(h_dir) = (unsafe {
        CreateFileW(
            PCWSTR(wide_dir.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    }) else {
        return false;
    };
    let Ok(io_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
        unsafe { let _ = CloseHandle(h_dir); }
        return false;
    };

    let mut buf_u32 = vec![0u32; 512];
    // Heap-pin `OVERLAPPED` outside the loop so the kernel pointer NEVER moves while armed.
    let mut ov = Box::new(OVERLAPPED::default());
    let mut io_pending = arm_dir_watch(h_dir, io_event, &mut buf_u32, &mut ov);
    if !io_pending {
        unsafe {
            let _ = CloseHandle(io_event);
            let _ = CloseHandle(h_dir);
        }
        return false;
    }

    let _ = tx.send(NotificationEvent::AccessStatus("Lectura local OK".into()));
    let _ = tx.send(NotificationEvent::Status("Notificaciones activas (wpndatabase pasivo)".into()));
    post_notify(hwnd_raw, notify_msg);

    let mut last_stamp = read_stamp(&db_path);
    let mut fallback_to_winrt = false;

    loop {
        let is_suspended = suspended.load(Ordering::Relaxed);
        let wait_res = if is_suspended {
            // Zero wakeups while hidden/in-game; leave ReadDirectoryChangesW armed.
            let handles = [stop_event, wake_event];
            unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }
        } else {
            let handles = [stop_event, wake_event, io_event];
            unsafe { WaitForMultipleObjects(&handles, false, STAMP_FALLBACK_ACTIVE_MS) }
        };

        if wait_res == WAIT_OBJECT_0 {
            break;
        }
        if wait_res.0 == WAIT_OBJECT_0.0 + 1 {
            unsafe { let _ = ResetEvent(wake_event); }
            if !suspended.load(Ordering::Relaxed) {
                let cur_stamp = read_stamp(&db_path);
                if cur_stamp.is_some() && cur_stamp != last_stamp {
                    last_stamp = cur_stamp;
                    if scan_wpn_db(&db_path, &mut seen_sigs, true, hwnd_raw, notify_msg, tx).is_none() {
                        fallback_to_winrt = true;
                        break;
                    }
                }
            }
            continue;
        }
        if !is_suspended && wait_res.0 == WAIT_OBJECT_0.0 + 2 {
            let mut n = 0u32;
            let _ = unsafe { GetOverlappedResult(h_dir, &*ov, &mut n, false) };
            io_pending = arm_dir_watch(h_dir, io_event, &mut buf_u32, &mut ov);
            if !io_pending {
                fallback_to_winrt = true;
                break;
            }
        }

        // Timeout or dir change: compare lightweight GetFileAttributesExW stamp before touching SQLite.
        let cur_stamp = read_stamp(&db_path);
        if cur_stamp.is_some() && cur_stamp != last_stamp {
            last_stamp = cur_stamp;
            let emit = !suspended.load(Ordering::Relaxed);
            if scan_wpn_db(&db_path, &mut seen_sigs, emit, hwnd_raw, notify_msg, tx).is_none() {
                fallback_to_winrt = true;
                break;
            }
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
    !fallback_to_winrt
}
