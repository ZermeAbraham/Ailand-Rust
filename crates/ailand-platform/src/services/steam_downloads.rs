//! Zero-polling Steam downloads monitor watching `steamapps\appmanifest_*.acf` AND
//! `Steam\logs\content_log.txt` via overlapped `ReadDirectoryChangesW`.
//! Never sums `downloading\<appid>` `meta.len()` (Steam preallocates full game size at 0%).
//! Waits `INFINITE` when no download is active.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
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
const INITIAL_LOG_TAIL_BYTES: u64 = 16 * 1024;
const MAX_LOG_CHUNK_BYTES: u64 = 64 * 1024;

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

#[derive(Debug, Clone)]
struct LogCheckpoint {
    dl: u64,
    to_dl: u64,
    stage: u64,
    to_stage: u64,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
enum ParsedLogLine {
    UpdateStarted {
        appid: String,
        dl: u64,
        to_dl: u64,
        stage: u64,
        to_stage: u64,
    },
    DownloadRate {
        bytes_per_sec: u64,
    },
    UpdateEnded {
        appid: String,
    },
}

struct ContentLogTracker {
    path: PathBuf,
    offset: u64,
    initialized: bool,
    rate_bps: u64,
    rate_at: Option<Instant>,
    checkpoints: HashMap<String, LogCheckpoint>,
}

impl ContentLogTracker {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            initialized: false,
            rate_bps: 0,
            rate_at: None,
            checkpoints: HashMap::new(),
        }
    }

    fn reset(&mut self) {
        self.offset = 0;
        self.initialized = false;
        self.rate_bps = 0;
        self.rate_at = None;
        self.checkpoints.clear();
    }

    fn poll_new_lines(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return;
        };
        let Ok(meta) = f.metadata() else {
            return;
        };
        let len = meta.len();
        if len < self.offset {
            self.offset = 0;
            self.initialized = false;
        }
        if !self.initialized {
            self.offset = len.saturating_sub(INITIAL_LOG_TAIL_BYTES);
            self.initialized = true;
        }
        if len == self.offset {
            return;
        }
        let to_read = (len - self.offset).min(MAX_LOG_CHUNK_BYTES);
        let start = if len - self.offset > MAX_LOG_CHUNK_BYTES {
            len - MAX_LOG_CHUNK_BYTES
        } else {
            self.offset
        };
        if f.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut buf = vec![0u8; to_read as usize];
        let Ok(n) = f.read(&mut buf) else {
            return;
        };
        self.offset = start + n as u64;
        let text = String::from_utf8_lossy(&buf[..n]);
        let now = Instant::now();
        for line in text.lines() {
            match parse_content_log_line(line) {
                Some(ParsedLogLine::UpdateStarted { appid, dl, to_dl, stage, to_stage }) => {
                    self.checkpoints.insert(
                        appid,
                        LogCheckpoint { dl, to_dl, stage, to_stage, updated_at: now },
                    );
                }
                Some(ParsedLogLine::DownloadRate { bytes_per_sec }) => {
                    self.rate_bps = bytes_per_sec;
                    self.rate_at = Some(now);
                }
                Some(ParsedLogLine::UpdateEnded { appid }) => {
                    self.checkpoints.remove(&appid);
                }
                None => {}
            }
        }
    }

    fn current_rate_bps(&self) -> u64 {
        let fresh = self
            .rate_at
            .is_some_and(|t| t.elapsed() <= Duration::from_secs(30));
        if fresh { self.rate_bps } else { 0 }
    }
}

fn parse_ratio_pair(s: &str, key: &str) -> Option<(u64, u64)> {
    let idx = s.find(key)?;
    let rest = &s[idx + key.len()..];
    let token = rest.split([',', ' ', '\t']).next()?;
    let (a, b) = token.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn parse_content_log_line(line: &str) -> Option<ParsedLogLine> {
    if let Some(idx) = line.find("Current download rate:") {
        let rest = line[idx + "Current download rate:".len()..].trim();
        let num_s = rest.split_whitespace().next()?;
        let mbps: f64 = num_s.parse().ok()?;
        let bps = (mbps.max(0.0) * 125_000.0) as u64;
        return Some(ParsedLogLine::DownloadRate { bytes_per_sec: bps });
    }
    let aid_idx = line.find("AppID ")?;
    let after_aid = &line[aid_idx + "AppID ".len()..];
    let appid = after_aid.split_whitespace().next()?.to_string();
    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if line.contains("update started :") {
        let (dl, to_dl) = parse_ratio_pair(line, "download ").unwrap_or((0, 0));
        let (stage, to_stage) = parse_ratio_pair(line, "stage ").unwrap_or((0, 0));
        return Some(ParsedLogLine::UpdateStarted { appid, dl, to_dl, stage, to_stage });
    }
    if line.contains("update canceled")
        || line.contains("finished update")
        || line.contains("App update changed : None")
    {
        return Some(ParsedLogLine::UpdateEnded { appid });
    }
    None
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

fn discover_steam_paths() -> (Option<PathBuf>, Vec<PathBuf>) {
    let steam_root = read_steam_path_registry().or_else(|| {
        let fb = PathBuf::from(r"C:\Program Files (x86)\Steam");
        fb.is_dir().then_some(fb)
    });
    let mut seen = HashSet::new();
    let mut apps_dirs = Vec::new();
    if let Some(ref root) = steam_root {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for line in text.lines() {
                if let Some(val) = parse_vdf_kv(line, "path") {
                    let lib = PathBuf::from(val.replace("\\\\", "\\")).join("steamapps");
                    if lib.is_dir() && seen.insert(lib.to_string_lossy().to_ascii_lowercase()) {
                        apps_dirs.push(lib);
                    }
                }
            }
        }
        let main_apps = root.join("steamapps");
        if main_apps.is_dir() && seen.insert(main_apps.to_string_lossy().to_ascii_lowercase()) {
            apps_dirs.push(main_apps);
        }
    }
    let logs_dir = steam_root.map(|r| r.join("logs")).filter(|p| p.is_dir());
    (logs_dir, apps_dirs)
}

#[derive(Debug, Clone)]
struct AcfAnchor {
    dl: u64,
    updated_at: Instant,
}

fn parse_appmanifest_real(
    text: &str,
    log_cp: Option<&LogCheckpoint>,
    rate_bps: u64,
    acf_anchor: Option<&AcfAnchor>,
    now: Instant,
) -> Option<(ManifestProgress, u64, u64)> {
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
    if !active_flag || fully_installed || name.is_empty() {
        return None;
    }

    if let Some(cp) = log_cp {
        if to_dl == 0 && cp.to_dl > 0 {
            to_dl = cp.to_dl;
        }
        if to_stage == 0 && cp.to_stage > 0 {
            to_stage = cp.to_stage;
        }
        if cp.to_dl == to_dl {
            dl = dl.max(cp.dl);
        }
        if cp.to_stage == to_stage {
            staged = staged.max(cp.stage);
        }
    }
    if to_dl == 0 && to_stage == 0 {
        return None;
    }

    let confirmed_dl = dl;
    let mut eff_dl = confirmed_dl;
    if to_dl > 0 && eff_dl < to_dl && rate_bps > 0 {
        let elapsed_s = acf_anchor
            .filter(|a| a.dl == confirmed_dl)
            .map(|a| now.saturating_duration_since(a.updated_at).as_secs_f64())
            .or_else(|| {
                log_cp.map(|c| now.saturating_duration_since(c.updated_at).as_secs_f64())
            })
            .unwrap_or(0.0);
        let est_delta = (rate_bps as f64 * elapsed_s).max(0.0) as u64;
        // Cap interpolation at +8% ahead of the last confirmed checkpoint so it never fakes 99%.
        let max_lead = (to_dl / 12).max(1);
        eff_dl = confirmed_dl
            .saturating_add(est_delta.min(max_lead))
            .min(to_dl.saturating_sub(1));
    }

    let (pct, staging) = if to_dl > 0 && confirmed_dl < to_dl {
        (((eff_dl.saturating_mul(100)) / to_dl).min(99) as u8, false)
    } else if to_stage > 0 && staged < to_stage {
        (((staged.saturating_mul(100)) / to_stage).min(99) as u8, true)
    } else {
        (99, to_stage > 0 && confirmed_dl >= to_dl)
    };

    Some((ManifestProgress { appid, name, progress_pct: pct, staging }, confirmed_dl, to_dl))
}

fn scan_steamapps_progress(
    dirs: &[PathBuf],
    log_tracker: &mut ContentLogTracker,
    acf_anchors: &mut HashMap<String, AcfAnchor>,
) -> Option<ManifestProgress> {
    let now = Instant::now();
    let mut best: Option<ManifestProgress> = None;
    let mut found_active = false;
    let rate = if log_tracker.initialized { log_tracker.current_rate_bps() } else { 0 };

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
                let cp = log_tracker.checkpoints.get(&appid);
                let anchor = acf_anchors.get(&appid);
                if let Some((mp, confirmed_dl, _to_dl)) =
                    parse_appmanifest_real(&text, cp, rate, anchor, now)
                {
                    found_active = true;
                    match acf_anchors.get_mut(&mp.appid) {
                        Some(a) if a.dl != confirmed_dl => {
                            a.dl = confirmed_dl;
                            a.updated_at = now;
                        }
                        None => {
                            acf_anchors.insert(
                                mp.appid.clone(),
                                AcfAnchor { dl: confirmed_dl, updated_at: now },
                            );
                        }
                        _ => {}
                    }
                    if !mp.staging || best.is_none() {
                        best = Some(mp);
                    }
                }
            }
        }
    }
    if found_active {
        log_tracker.poll_new_lines();
    } else if log_tracker.initialized {
        log_tracker.reset();
        acf_anchors.clear();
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
                false,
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
        let (logs_dir, dirs) = discover_steam_paths();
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
                run_steam_loop(logs_dir, &dirs, hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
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
    logs_dir: Option<PathBuf>,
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
    }
    let log_watch_idx = logs_dir
        .as_ref()
        .and_then(|ld| DirWatch::open(ld))
        .map(|w| {
            let idx = watches.len();
            watches.push(w);
            idx
        });
    if watches.is_empty() {
        return;
    }
    let mut handles = Vec::with_capacity(watches.len() + 1);
    handles.push(stop_event);
    for w in &watches {
        handles.push(w.event);
    }

    let log_path = logs_dir
        .map(|d| d.join("content_log.txt"))
        .unwrap_or_default();
    let mut log_tracker = ContentLogTracker::new(log_path);
    let mut acf_anchors: HashMap<String, AcfAnchor> = HashMap::new();

    let mut prev = scan_steamapps_progress(dirs, &mut log_tracker, &mut acf_anchors);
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
        let mut from_log_only = false;
        if res != WAIT_TIMEOUT {
            let idx = (res.0 - base) as usize;
            if idx >= 1 && idx <= watches.len() {
                let mut n = 0u32;
                let w = &mut watches[idx - 1];
                let _ = unsafe { GetOverlappedResult(w.h_dir, &*w.ov, &mut n, false) };
                w.rearm();
                from_log_only = log_watch_idx == Some(idx - 1);
            } else {
                break;
            }
        }
        // Ignore noisy content_log writes when no download is active.
        if from_log_only && prev.is_none() {
            continue;
        }
        if prev.is_some() {
            log_tracker.poll_new_lines();
        }

        let next = scan_steamapps_progress(dirs, &mut log_tracker, &mut acf_anchors);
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
    fn parses_real_steam_manifest_without_preallocation_jump() {
        let sample = r#"
"AppState"
{
	"appid"		"418370"
	"name"		"Resident Evil 7"
	"StateFlags"		"1026"
	"BytesToDownload"		"58501073216"
	"BytesDownloaded"		"5850107322"
	"BytesToStage"		"68493874789"
	"BytesStaged"		"1000000000"
}
"#;
        let now = Instant::now();
        let (mp, confirmed, total) = parse_appmanifest_real(sample, None, 0, None, now).expect("active");
        assert_eq!(mp.appid, "418370");
        assert_eq!(mp.progress_pct, 10);
        assert!(!mp.staging);
        assert_eq!(confirmed, 5_850_107_322);
        assert_eq!(total, 58_501_073_216);

        // Rate interpolation is bounded strictly below completion (never jumps to 99% from preallocation)
        let anchor = AcfAnchor { dl: confirmed, updated_at: now - Duration::from_secs(1000) };
        let (mp_smooth, _, _) = parse_appmanifest_real(sample, None, 20_000_000, Some(&anchor), now).expect("smooth");
        assert!(mp_smooth.progress_pct >= 10 && mp_smooth.progress_pct <= 18);

        let installed = r#"
"AppState"
{
	"name"		"Portal 2"
	"StateFlags"		"4"
	"BytesToDownload"		"0"
	"BytesDownloaded"		"0"
}
"#;
        assert!(parse_appmanifest_real(installed, None, 0, None, now).is_none());
    }

    #[test]
    fn parses_content_log_update_and_rate_lines() {
        let start = "[2026-12-30 17:36:18] AppID 418370 update started : download 279315904/58501073216, store 0/0, reuse 0/0, delta 0/0, stage 386624621/68493874789";
        match parse_content_log_line(start) {
            Some(ParsedLogLine::UpdateStarted { appid, dl, to_dl, stage, to_stage }) => {
                assert_eq!(appid, "418370");
                assert_eq!(dl, 279_315_904);
                assert_eq!(to_dl, 58_501_073_216);
                assert_eq!(stage, 386_624_621);
                assert_eq!(to_stage, 68_493_874_789);
            }
            other => panic!("unexpected parse: {other:?}"),
        }

        let rate = "[2026-12-30 17:36:11] Current download rate: 162.466 Mbps";
        match parse_content_log_line(rate) {
            Some(ParsedLogLine::DownloadRate { bytes_per_sec }) => {
                assert!((bytes_per_sec as i64 - 20_308_250).abs() < 10);
            }
            other => panic!("unexpected rate parse: {other:?}"),
        }
    }
}
