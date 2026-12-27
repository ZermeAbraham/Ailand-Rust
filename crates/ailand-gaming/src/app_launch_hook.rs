//! Event-driven Win32 app launch detector via `SetWinEventHook` (`EVENT_OBJECT_SHOW` +
//! `EVENT_SYSTEM_FOREGROUND`). Zero polling, ignores own/cloaked/tool/tiny windows,
//! and enforces per-app (15s) and global (2.5s) cooldowns.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ailand_core::{classify_app_launch, AppLaunchSpec};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GWL_EXSTYLE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_EX_TOOLWINDOW,
};

const APP_COOLDOWN: Duration = Duration::from_secs(15);
const GLOBAL_COOLDOWN: Duration = Duration::from_millis(2500);
const MIN_WIN_W: i32 = 320;
const MIN_WIN_H: i32 = 200;

struct LaunchState {
    queue: VecDeque<AppLaunchSpec>,
    seen_pids: HashMap<u32, Instant>,
    exe_cooldowns: HashMap<String, Instant>,
    last_global: Option<Instant>,
}

impl LaunchState {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            seen_pids: HashMap::new(),
            exe_cooldowns: HashMap::new(),
            last_global: None,
        }
    }
}

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<Option<LaunchState>> = Mutex::new(None);

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    res.is_ok() && cloaked != 0
}

fn query_pid_and_path(hwnd: HWND) -> Option<(u32, String)> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        if ok.is_ok() && len > 0 {
            Some((pid, String::from_utf16_lossy(&buf[..len as usize])))
        } else {
            None
        }
    }
}

fn maybe_record_launch(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root != hwnd || !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_cloaked(hwnd) {
        return;
    }
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return;
    }
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return;
    }
    if (wr.right - wr.left) < MIN_WIN_W || (wr.bottom - wr.top) < MIN_WIN_H {
        return;
    }

    let Some((pid, path)) = query_pid_and_path(hwnd) else {
        return;
    };
    let exe_name = path.rsplit('\\').next().unwrap_or(&path);
    let Some(mut spec) = classify_app_launch(exe_name, &path) else {
        return;
    };
    let exe_low = exe_name.to_ascii_lowercase();
    let now = Instant::now();

    let passed = if let Ok(mut guard) = STATE.lock() {
        let st = guard.get_or_insert_with(LaunchState::new);
        if st.seen_pids.len() > 256 {
            st.seen_pids.retain(|_, t| now.duration_since(*t) < Duration::from_secs(600));
        }
        if st.seen_pids.contains_key(&pid) {
            false
        } else if st
            .exe_cooldowns
            .get(&exe_low)
            .is_some_and(|t| now.duration_since(*t) < APP_COOLDOWN)
        {
            st.seen_pids.insert(pid, now);
            false
        } else if st
            .last_global
            .is_some_and(|t| now.duration_since(t) < GLOBAL_COOLDOWN)
        {
            false
        } else {
            st.seen_pids.insert(pid, now);
            st.exe_cooldowns.insert(exe_low, now);
            st.last_global = Some(now);
            true
        }
    } else {
        false
    };

    if !passed {
        return;
    }

    spec.icon = crate::app_icon::extract_exe_icon_pbgra(&path, 48);

    if let Ok(mut guard) = STATE.lock() {
        if let Some(ref mut st) = *guard {
            if st.queue.len() >= 4 {
                st.queue.pop_front();
            }
            st.queue.push_back(spec);
        }
    }

    let target = TARGET_HWND.load(Ordering::Relaxed);
    let msg = NOTIFY_MSG.load(Ordering::Relaxed);
    if target != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn launch_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || id_child != 0 {
        return;
    }
    if matches!(event, EVENT_OBJECT_SHOW | EVENT_SYSTEM_FOREGROUND) {
        maybe_record_launch(hwnd);
    }
}

pub struct AppLaunchHook {
    hooks: Vec<HWINEVENTHOOK>,
}

impl AppLaunchHook {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        TARGET_HWND.store(hwnd_raw, Ordering::Relaxed);
        NOTIFY_MSG.store(notify_msg, Ordering::Relaxed);
        if let Ok(mut guard) = STATE.lock() {
            *guard = Some(LaunchState::new());
        }
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(2);
        unsafe {
            for (lo, hi) in [
                (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            ] {
                let h = SetWinEventHook(lo, hi, None, Some(launch_event_proc), 0, 0, flags);
                if !h.0.is_null() {
                    hooks.push(h);
                }
            }
        }
        if hooks.is_empty() {
            None
        } else {
            Some(Self { hooks })
        }
    }

    pub fn drain(&self) -> Vec<AppLaunchSpec> {
        if let Ok(mut guard) = STATE.lock() {
            if let Some(ref mut st) = *guard {
                return st.queue.drain(..).collect();
            }
        }
        Vec::new()
    }
}

impl Drop for AppLaunchHook {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            if !h.0.is_null() {
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
        TARGET_HWND.store(0, Ordering::Relaxed);
        if let Ok(mut guard) = STATE.lock() {
            *guard = None;
        }
    }
}
