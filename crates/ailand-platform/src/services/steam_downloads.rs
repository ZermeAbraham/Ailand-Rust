//! Zero-polling Steam downloads monitor watching `steamapps\appmanifest_*.acf` AND
//! `steamapps\downloading\` via overlapped `ReadDirectoryChangesW`.
//! Computes real on-disk bytes inside `downloading\<appid>` so percentages update continuously.
//! Waits `INFINITE` when no download is active.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT,
    WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const ACTIVE_REFRESH_MS: u32 = 1_500;
const HEARTBEAT_SEC: Duration = Duration::from_secs(6);
const MAX_DISK_WALK_FILES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamDownloadEvent {
    Active {
        name: String,
        progress_pct: u8,
        staging: bool,
    },
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManifestProgress {
    appid: String,
    name: String,
    progress_pct: u8,
    staging: bool,
}

fn read_steam_path_registry() -> Option<PathBuf> {
    let mut hkey = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Valve\Steam"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    }
    .is_err()
    {
        return None;
    }
    let mut buf = [0u16; 512];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let mut ty = REG_VALUE_TYPE::default();
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            w!("SteamPath"),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .is_ok();
    unsafe { let _ = RegCloseKey(hkey); }
    if !ok || ty != REG_SZ || size < 2 {
        return None;
    }
    let len = ((size as usize) / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len])
        .trim_end_matches('\0')
        .replace('/', "\\");
    let p = PathBuf::from(s);
    p.is_dir().then_some(p)
}

fn parse_vdf_kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut parts = line.split('"');
    let _pre = parts.next()?;
    let k = parts.next()?;
    if !k.eq_ignore_ascii_case(key) {
        return None;
    }
    let _sep = parts.next()?;
    parts.next()
}

fn discover_steamapps_dirs() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(p) = read_steam_path_registry() {
        roots.push(p);
    } else {
        let fallback = PathBuf::from(r"C:\Program Files (x86)\Steam");
        if fallback.is_dir() {
            roots.push(fallback);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for line in text.lines() {
                if let Some(val) = parse_vdf_kv(line, "path") {
                    let lib = PathBuf::from(val.replace("\\\\", "\\")).join("steamapps");
                    if lib.is_dir() && seen.insert(lib.to_string_lossy().to_ascii_lowercase()) {
                        out.push(lib);
                    }
                }
            }
        }
        let main_apps = root.join("steamapps");
        if main_apps.is_dir() && seen.insert(main_apps.to_string_lossy().to_ascii_lowercase()) {
            out.push(main_apps);
        }
    }
    out
}

fn dir_bytes_bounded(root: &Path, remaining: &mut usize) -> u64 {
    if *remaining == 0 || !root.is_dir() {
        return 0;
    }
    let mut sum = 0u64;
    let Ok(rd) = std::fs::read_dir(root) else { return 0 };
    for entry in rd.flatten() {
        if *remaining == 0 {
            break;
        }
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                *remaining -= 1;
                sum = sum.saturating_add(meta.len());
            } else if meta.is_dir() {
                sum = sum.saturating_add(dir_bytes_bounded(&p, remaining));
            }
        }
    }
    sum
}

/// Computes live bytes written on disk for `appid` inside `steamapps\downloading\`.
fn downloading_disk_bytes(steamapps_dir: &Path, appid: &str) -> u64 {
    if appid.is_empty() {
        return 0;
    }
    let dl_root = steamapps_dir.join("downloading");
    if !dl_root.is_dir() {
        return 0;
    }
    let mut budget = MAX_DISK_WALK_FILES;
    let mut total = dir_bytes_bounded(&dl_root.join(appid), &mut budget);
    let patch_prefix = format!("state_{appid}_");
    if let Ok(rd) = std::fs::read_dir(&dl_root) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with(&patch_prefix) && name.ends_with(".patch") {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        total = total.saturating_add(meta.len());
                    }
                }
            }
        }
    }
    total
}

fn parse_appmanifest_with_disk(text: &str, disk_bytes: u64) -> Option<ManifestProgress> {
    let mut appid = String::new();
    let mut name = String::new();
    let mut flags = 0u64;
    let mut to_dl = 0u64;
    let mut dl = 0u64;
    let mut to_stage = 0u64;
    let mut staged = 0u64;

    for line in text.lines() {
        if let Some(v) = parse_vdf_kv(line, "appid") {
            appid = v.to_string();
        } else if let Some(v) = parse_vdf_kv(line, "name") {
            name = v.to_string();
        } else if let Some(v) = parse_vdf_kv(line, "StateFlags") {
            flags = v.parse().unwrap_or(0);
        } else if let Some(v) = parse_vdf_kv(line, "BytesToDownload") {
            to_dl = v.parse().unwrap_or(0);
        } else if let Some(v) = parse_vdf_kv(line, "BytesDownloaded") {
            dl = v.parse().unwrap_or(0);
        } else if let Some(v) = parse_vdf_kv(line, "BytesToStage") {
            to_stage = v.parse().unwrap_or(0);
        } else if let Some(v) = parse_vdf_kv(line, "BytesStaged") {
            staged = v.parse().unwrap_or(0);
        }
    }

    let active_flag = (flags & (1024 | 256 | 128 | 2)) != 0;
    let fully_installed = flags == 4;
    if !active_flag || fully_installed || name.is_empty() || (to_dl == 0 && to_stage == 0) {
        return None;
    }

    let eff_dl = dl.max(disk_bytes);
    let eff_stage = staged.max(disk_bytes);
    let (pct, staging) = if to_dl > 0 && eff_dl < to_dl {
        (((eff_dl.saturating_mul(100)) / to_dl).min(99) as u8, false)
    } else if to_stage > 0 && eff_stage < to_stage {
        (((eff_stage.saturating_mul(100)) / to_stage).min(99) as u8, true)
    } else if to_dl > 0 || to_stage > 0 {
        (99, to_stage > 0 && eff_dl >= to_dl)
    } else {
        return None;
    };

    Some(ManifestProgress { appid, name, progress_pct: pct, staging })
}

fn scan_steamapps_progress(dirs: &[PathBuf]) -> Option<ManifestProgress> {
    let mut best: Option<ManifestProgress> = None;
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let fname = entry.file_name();
            let s = fname.to_string_lossy();
            if !(s.starts_with("appmanifest_") && s.ends_with(".acf")) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                let appid = text
                    .lines()
                    .find_map(|l| parse_vdf_kv(l, "appid"))
                    .unwrap_or("")
                    .to_string();
                let disk = downloading_disk_bytes(dir, &appid);
                if let Some(mp) = parse_appmanifest_with_disk(&text, disk) {
                    if !mp.staging || best.is_none() {
                        best = Some(mp);
                        if best.as_ref().is_some_and(|b| !b.staging) {
                            return best;
                        }
                    }
                }
            }
        }
    }
    best
}

struct DirWatch {
    h_dir: HANDLE,
    event: HANDLE,
    buf: Vec<u32>,
    ov: Box<OVERLAPPED>,
    pending: bool,
}

impl DirWatch {
    fn open(dir: &Path) -> Option<Self> {
        let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
        wide.push(0);
        let h_dir = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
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
            h_dir,
            event,
            buf: vec![0u32; 512],
            ov: Box::new(OVERLAPPED::default()),
            pending: false,
        };
        w.rearm();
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
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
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

fn post_notify(hwnd_raw: isize, notify_msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), notify_msg, WPARAM(0), LPARAM(0));
    }
}

pub struct SteamDownloadMonitor {
    rx: Receiver<SteamDownloadEvent>,
    stop_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for SteamDownloadMonitor {}

impl SteamDownloadMonitor {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let dirs = discover_steamapps_dirs();
        if dirs.is_empty() {
            return None;
        }
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ailand-steam-dl".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_steam_loop(&dirs, hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
            })
            .ok()?;
        Some(Self { rx, stop_event, worker: Some(worker) })
    }

    pub fn drain(&self) -> Vec<SteamDownloadEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for SteamDownloadMonitor {
    fn drop(&mut self) {
        unsafe { let _ = SetEvent(self.stop_event); }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe { let _ = CloseHandle(self.stop_event); }
    }
}

fn run_steam_loop(
    dirs: &[PathBuf],
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    tx: Sender<SteamDownloadEvent>,
) {
    let mut watches: Vec<DirWatch> = Vec::new();
    for d in dirs {
        if let Some(w) = DirWatch::open(d) {
            watches.push(w);
        }
        let dl = d.join("downloading");
        if dl.is_dir() {
            if let Some(w) = DirWatch::open(&dl) {
                watches.push(w);
            }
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

    let mut prev = scan_steamapps_progress(dirs);
    let mut last_emit = Instant::now();
    if let Some(ref mp) = prev {
        let _ = tx.send(SteamDownloadEvent::Active {
            name: mp.name.clone(),
            progress_pct: mp.progress_pct,
            staging: mp.staging,
        });
        post_notify(hwnd_raw, notify_msg);
    }

    loop {
        let wait_ms = if prev.is_some() { ACTIVE_REFRESH_MS } else { INFINITE };
        let res = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        let base = WAIT_OBJECT_0.0;
        if res.0 == base {
            break;
        }
        if res != WAIT_TIMEOUT {
            let idx = (res.0 - base) as usize;
            if idx >= 1 && idx <= watches.len() {
                let mut n = 0u32;
                let w = &mut watches[idx - 1];
                let _ = unsafe { GetOverlappedResult(w.h_dir, &*w.ov, &mut n, false) };
                w.rearm();
            } else {
                break;
            }
        }

        let next = scan_steamapps_progress(dirs);
        let heartbeat_due = next.is_some() && last_emit.elapsed() >= HEARTBEAT_SEC;
        if next != prev || heartbeat_due {
            match next {
                Some(ref mp) => {
                    let _ = tx.send(SteamDownloadEvent::Active {
                        name: mp.name.clone(),
                        progress_pct: mp.progress_pct,
                        staging: mp.staging,
                    });
                    last_emit = Instant::now();
                }
                None if prev.is_some() => {
                    let _ = tx.send(SteamDownloadEvent::Cleared);
                }
                None => {}
            }
            post_notify(hwnd_raw, notify_msg);
            prev = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_active_steam_appmanifest_with_disk_progress() {
        let sample = r#"
"AppState"
{
	"appid"		"1671210"
	"name"		"DELTARUNE"
	"StateFlags"		"1026"
	"BytesToDownload"		"500"
	"BytesDownloaded"		"100"
	"BytesToStage"		"1000"
	"BytesStaged"		"200"
}
"#;
        // Without newer disk bytes -> manifest value (20%)
        let mp = parse_appmanifest_with_disk(sample, 0).expect("active download");
        assert_eq!(mp.appid, "1671210");
        assert_eq!(mp.progress_pct, 20);
        assert!(!mp.staging);

        // With live disk bytes ahead of stale manifest -> 60%!
        let mp2 = parse_appmanifest_with_disk(sample, 300).expect("live disk progress");
        assert_eq!(mp2.progress_pct, 60);
        assert!(!mp2.staging);

        let installed = r#"
"AppState"
{
	"name"		"Portal 2"
	"StateFlags"		"4"
	"BytesToDownload"		"0"
	"BytesDownloaded"		"0"
}
"#;
        assert!(parse_appmanifest_with_disk(installed, 0).is_none());
    }
}
