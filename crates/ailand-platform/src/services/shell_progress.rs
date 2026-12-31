//! Event-driven Explorer (`OperationStatusWindow`), 7-Zip (`7zG.exe`), NanaZip (`NanaZipG.exe`),
//! and WinRAR (`WinRAR.exe`) progress detector using `SHELLHOOK` + bounded `SetWinEventHook`.
//! Strictly 0 threads and 0% polling at idle: a 500 ms timer runs ONLY while a dialog HWND is open.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::{w, BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DeregisterShellHookWindow, EnumChildWindows, GetClassNameW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, RegisterShellHookWindow,
    RegisterWindowMessageW, SendMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_NAMECHANGE,
    EVENT_OBJECT_SHOW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

pub const HSHELL_WINDOWCREATED: usize = 1;
pub const HSHELL_WINDOWDESTROYED: usize = 2;
pub const HSHELL_REDRAW: usize = 6;

const PBM_GETRANGE: u32 = 0x0407;
const PBM_GETPOS: u32 = 0x0408;

const ARCHIVER_EXES: &[&str] = &["7zg.exe", "nanazipg.exe", "winrar.exe"];

static HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
#[derive(Default)]
struct PbRange {
    i_low: i32,
    i_high: i32,
}

pub fn shell_hook_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}

pub fn register_shell_hook(hwnd: HWND) -> bool {
    unsafe { RegisterShellHookWindow(hwnd).as_bool() }
}

pub fn deregister_shell_hook(hwnd: HWND) {
    unsafe {
        let _ = DeregisterShellHookWindow(hwnd);
    }
}

/// Zero-polling `SetWinEventHook` watcher complementing `SHELLHOOK` (which Win11
/// `OperationStatusWindow` dialogs often bypass on `WS_EX_TOOLWINDOW` hosts).
pub struct ShellProgressWatcher {
    hooks: Vec<HWINEVENTHOOK>,
}

impl ShellProgressWatcher {
    pub fn start(target_hwnd: HWND) -> Option<Self> {
        let msg = shell_hook_msg();
        if msg == 0 || target_hwnd.0.is_null() {
            return None;
        }
        HOOK_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::Release);
        HOOK_NOTIFY_MSG.store(msg, Ordering::Release);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(3);
        unsafe {
            for ev in [EVENT_OBJECT_SHOW, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_DESTROY] {
                let h = SetWinEventHook(ev, ev, None, Some(progress_win_event_proc), 0, 0, flags);
                if !h.0.is_null() {
                    hooks.push(h);
                }
            }
        }
        if hooks.is_empty() {
            HOOK_TARGET_HWND.store(0, Ordering::Release);
            HOOK_NOTIFY_MSG.store(0, Ordering::Release);
            return None;
        }
        Some(Self { hooks })
    }
}

impl Drop for ShellProgressWatcher {
    fn drop(&mut self) {
        HOOK_TARGET_HWND.store(0, Ordering::Release);
        HOOK_NOTIFY_MSG.store(0, Ordering::Release);
        for h in self.hooks.drain(..) {
            if !h.0.is_null() {
                unsafe { let _ = UnhookWinEvent(h); }
            }
        }
    }
}

unsafe extern "system" fn progress_win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || hwnd.0.is_null() {
        return;
    }
    let target = HOOK_TARGET_HWND.load(Ordering::Acquire);
    let msg = HOOK_NOTIFY_MSG.load(Ordering::Acquire);
    if target == 0 || msg == 0 {
        return;
    }
    if event == EVENT_OBJECT_DESTROY {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(target as *mut _)),
                msg,
                WPARAM(HSHELL_WINDOWDESTROYED),
                LPARAM(hwnd.0 as isize),
            );
        }
        return;
    }
    let mut cls_buf = [0u16; 64];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return;
    }
    let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    let matched = if cls.eq_ignore_ascii_case("OperationStatusWindow") {
        true
    } else if cls == "#32770" {
        let exe = hwnd_exe_name(hwnd);
        ARCHIVER_EXES.contains(&exe.as_str())
    } else {
        false
    };
    if !matched {
        return;
    }
    let hshell = if event == EVENT_OBJECT_SHOW {
        HSHELL_WINDOWCREATED
    } else {
        HSHELL_REDRAW
    };
    unsafe {
        let _ = PostMessageW(
            Some(HWND(target as *mut _)),
            msg,
            WPARAM(hshell),
            LPARAM(hwnd.0 as isize),
        );
    }
}

fn extract_percent(title: &str) -> Option<u8> {
    let bytes = title.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'%' {
            let mut start = i;
            while start > 0 && bytes[start - 1].is_ascii_digit() {
                start -= 1;
            }
            if start < i {
                if let Ok(v) = title[start..i].parse::<u16>() {
                    if v <= 100 {
                        return Some(v as u8);
                    }
                }
            }
        }
    }
    None
}

fn short_progress_label(low: &str) -> &'static str {
    if low.contains("extray") || low.contains("extract") || low.contains("descomprim") || low.contains("unpack") {
        "Extrayendo"
    } else if low.contains("comprim") || low.contains("compress") || low.contains("adding") || low.contains("añadi") {
        "Comprimiendo"
    } else if low.contains("copi") || low.contains("copy") {
        "Copiando"
    } else if low.contains("movi") || low.contains("mov") {
        "Moviendo"
    } else if low.contains("elimin") || low.contains("delet") || low.contains("recicl") {
        "Eliminando"
    } else {
        "Operación"
    }
}

/// Pure classifier returning `(display_label, optional_percent)` for supported progress dialogs.
pub fn parse_shell_progress_title(
    class_name: &str,
    exe_name: &str,
    title: &str,
) -> Option<(String, Option<u8>)> {
    let t = title.trim();
    if class_name.eq_ignore_ascii_case("OperationStatusWindow") {
        if t.is_empty() {
            return Some(("Operación".into(), None));
        }
        let low = t.to_lowercase();
        let lbl = short_progress_label(&low);
        return Some((lbl.to_string(), extract_percent(t)));
    }
    if t.is_empty() {
        return None;
    }
    let low = t.to_lowercase();
    let pct = extract_percent(t);

    if class_name == "#32770" && ARCHIVER_EXES.contains(&exe_name.to_ascii_lowercase().as_str()) {
        let has_kw = low.contains("extray")
            || low.contains("extract")
            || low.contains("descomprim")
            || low.contains("unpack")
            || low.contains("comprim")
            || low.contains("compress")
            || low.contains("adding")
            || low.contains("añadi");
        if pct.is_some() || has_kw {
            let lbl = short_progress_label(&low);
            return Some((lbl.to_string(), pct));
        }
    }
    None
}

struct ChildScanState {
    label: Option<&'static str>,
    pct: Option<u8>,
}

unsafe extern "system" fn enum_progress_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut ChildScanState) };
    let mut cls_buf = [0u16; 64];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return BOOL::from(true);
    }
    let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if state.pct.is_none() && cls.eq_ignore_ascii_case("msctls_progress32") {
        let mut range = PbRange::default();
        let _ = unsafe {
            SendMessageW(
                hwnd,
                PBM_GETRANGE,
                Some(WPARAM(0)),
                Some(LPARAM((&mut range as *mut PbRange) as isize)),
            )
        };
        let pos = unsafe { SendMessageW(hwnd, PBM_GETPOS, Some(WPARAM(0)), Some(LPARAM(0))) }.0 as i32;
        let span = range.i_high.saturating_sub(range.i_low);
        if span > 0 && pos >= range.i_low {
            let pct = (((pos - range.i_low) as i64 * 100) / span as i64).clamp(0, 100) as u8;
            if pct > 0 {
                state.pct = Some(pct);
            }
        }
    } else if cls.eq_ignore_ascii_case("DirectUIHWND") || cls.eq_ignore_ascii_case("Static") {
        let mut buf = [0u16; 256];
        let tlen = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if tlen > 0 {
            let text = String::from_utf16_lossy(&buf[..tlen as usize]);
            if state.pct.is_none() {
                if let Some(p) = extract_percent(&text) {
                    state.pct = Some(p);
                }
            }
            if state.label.is_none() {
                let low = text.to_lowercase();
                let lbl = short_progress_label(&low);
                if lbl != "Operación" {
                    state.label = Some(lbl);
                }
            }
        }
    }
    BOOL::from(!(state.pct.is_some() && state.label.is_some()))
}

fn hwnd_exe_name(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok();
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }
}

/// Inspects a live top-level window and returns `(label, percent)` if it is a supported
/// Explorer / 7-Zip / NanaZip / WinRAR progress dialog.
pub fn inspect_progress_window(hwnd: HWND) -> Option<(String, Option<u8>)> {
    if hwnd.0.is_null() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let mut cls_buf = [0u16; 96];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return None;
    }
    let class_name = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    let is_explorer_op = class_name.eq_ignore_ascii_case("OperationStatusWindow");
    if !is_explorer_op && class_name != "#32770" {
        return None;
    }
    if is_explorer_op && unsafe { !IsWindowVisible(hwnd).as_bool() } {
        return None;
    }
    let mut title_buf = [0u16; 256];
    let tlen = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
    let title = if tlen > 0 {
        String::from_utf16_lossy(&title_buf[..tlen as usize])
    } else {
        String::new()
    };
    let exe_name = if is_explorer_op {
        String::new()
    } else {
        hwnd_exe_name(hwnd)
    };
    let (mut label, mut pct) = parse_shell_progress_title(&class_name, &exe_name, &title)?;
    if pct.is_none() || label == "Operación" {
        let mut scan = ChildScanState {
            label: (label != "Operación").then_some(short_progress_label(&label.to_lowercase())),
            pct,
        };
        unsafe {
            let _ = EnumChildWindows(
                Some(hwnd),
                Some(enum_progress_child_proc),
                LPARAM((&mut scan as *mut ChildScanState) as isize),
            );
        }
        if pct.is_none() {
            pct = scan.pct;
        }
        if label == "Operación" {
            if let Some(lbl) = scan.label {
                label = lbl.to_string();
            }
        }
    }
    Some((label, pct))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_explorer_and_archiver_progress_titles() {
        assert_eq!(
            parse_shell_progress_title("OperationStatusWindow", "", ""),
            Some(("Operación".into(), None))
        );
        assert_eq!(
            parse_shell_progress_title("OperationStatusWindow", "", "42% completado"),
            Some(("Operación".into(), Some(42)))
        );
        assert_eq!(
            parse_shell_progress_title("OperationStatusWindow", "", "Extrayendo 3 elementos"),
            Some(("Extrayendo".into(), None))
        );
        assert_eq!(
            parse_shell_progress_title("OperationStatusWindow", "", "Copiando 12 elementos (68%)"),
            Some(("Copiando".into(), Some(68)))
        );
        assert_eq!(
            parse_shell_progress_title("#32770", "7zg.exe", "67% Extracting archivo.7z"),
            Some(("Extrayendo".into(), Some(67)))
        );
        assert_eq!(
            parse_shell_progress_title("#32770", "winrar.exe", "Comprimiendo backup.rar 100%"),
            Some(("Comprimiendo".into(), Some(100)))
        );
        assert_eq!(
            parse_shell_progress_title("#32770", "notepad.exe", "Guardar como 50%"),
            None
        );
    }
}
