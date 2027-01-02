//! Level-A on-demand contextual capture (0% polling at rest).
//! Captures the previously active HWND once, resolves exe/title, and if it is a browser reads
//! the address bar URL via `IUIAutomation` on a short worker thread with a 250 ms timeout.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ailand_core::json::{json_escape, parse_json};
use ailand_vault::{extract_registrable_domain, is_browser_exe, ActiveContext, FocusedFieldKind};
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

const UIA_TIMEOUT: Duration = Duration::from_millis(250);
const UIA_SUBPROC_TIMEOUT: Duration = Duration::from_millis(350);
const UIA_SUBPROC_MAX_STDOUT: usize = 8 * 1024;

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize]).trim().to_string()
    }
}

fn process_exe_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(proc_h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(proc_h);
    }
    if !ok || size == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..size as usize]);
    full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string()
}

fn looks_like_url(val: &str) -> bool {
    let s = val.trim();
    if s.is_empty() || s.contains(' ') {
        return false;
    }
    let l = s.to_ascii_lowercase();
    if l.starts_with("https://") || l.starts_with("http://") {
        return true;
    }
    extract_registrable_domain(s).is_some()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct UiaSnapshot {
    browser_url: Option<String>,
    focused_field: FocusedFieldKind,
    has_password_field: bool,
}

const PASSWORD_HINTS: &[&str] = &[
    "password", "contraseña", "contrasena", "passcode", "clave", "pwd",
];

const USERNAME_HINTS: &[&str] = &[
    "email", "e-mail", "correo", "username", "usuario", "user", "login", "account", "cuenta",
    "phone", "teléfono", "telefono", "identifier",
];

fn classify_focused_field(is_password: bool, name: &str, auto_id: &str) -> FocusedFieldKind {
    if is_password
        || PASSWORD_HINTS
            .iter()
            .any(|h| name.contains(h) || auto_id.contains(h))
    {
        FocusedFieldKind::Password
    } else if USERNAME_HINTS
        .iter()
        .any(|h| name.contains(h) || auto_id.contains(h))
    {
        FocusedFieldKind::Username
    } else {
        FocusedFieldKind::Unknown
    }
}

fn inspect_uia(hwnd_raw: isize, is_browser: bool) -> UiaSnapshot {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let out = inspect_uia_inner(HWND(hwnd_raw as *mut _), is_browser);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    out
}

fn inspect_uia_inner(hwnd: HWND, is_browser: bool) -> UiaSnapshot {
    let mut snap = UiaSnapshot::default();
    unsafe {
        let Ok(uia): Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        else {
            return snap;
        };

        if let Ok(focused) = uia.GetFocusedElement() {
            let is_pw = focused
                .CurrentIsPassword()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let name = focused
                .CurrentName()
                .ok()
                .map(|b| b.to_string().to_ascii_lowercase())
                .unwrap_or_default();
            let auto_id = focused
                .CurrentAutomationId()
                .ok()
                .map(|b| b.to_string().to_ascii_lowercase())
                .unwrap_or_default();
            snap.focused_field = classify_focused_field(is_pw, &name, &auto_id);
            if snap.focused_field == FocusedFieldKind::Password {
                snap.has_password_field = true;
            }
        }

        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return snap;
        };
        let edit_var = VARIANT::from(UIA_EditControlTypeId.0);
        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &edit_var) else {
            return snap;
        };
        let Ok(edits) = root.FindAll(TreeScope_Descendants, &cond) else {
            return snap;
        };
        let count = edits.Length().unwrap_or(0).min(24);

        let mut priority1: Option<String> = None;
        let mut priority2: Option<String> = None;
        let mut priority3: Option<String> = None;
        for i in 0..count {
            let Ok(el) = edits.GetElement(i) else { continue };
            let is_pw = el
                .CurrentIsPassword()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            if is_pw {
                let offscreen = el
                    .CurrentIsOffscreen()
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                if !offscreen {
                    snap.has_password_field = true;
                }
                continue;
            }
            if !is_browser || priority1.is_some() {
                continue;
            }
            let auto_id = el
                .CurrentAutomationId()
                .ok()
                .map(|b| b.to_string().to_ascii_lowercase())
                .unwrap_or_default();
            let name = el
                .CurrentName()
                .ok()
                .map(|b| b.to_string().to_ascii_lowercase())
                .unwrap_or_default();
            let Ok(pat_unk) = el.GetCurrentPattern(UIA_ValuePatternId) else {
                continue;
            };
            let Ok(val_pat) = pat_unk.cast::<IUIAutomationValuePattern>() else {
                continue;
            };
            let Ok(raw_val) = val_pat.CurrentValue() else {
                continue;
            };
            let val = raw_val.to_string().trim().to_string();
            if val.is_empty() {
                continue;
            }
            if auto_id == "urlbar-input" || auto_id == "addresseditbox" {
                priority1 = Some(val);
            } else if priority2.is_none()
                && (name.contains("address")
                    || name.contains("dirección")
                    || name.contains("direccion")
                    || name.contains("omnibox")
                    || name.contains("url")
                    || name.contains("barra de"))
                && looks_like_url(&val)
            {
                priority2 = Some(val);
            } else if priority3.is_none() && looks_like_url(&val) {
                priority3 = Some(val);
            }
        }
        snap.browser_url = priority1.or(priority2).or(priority3);
    }
    snap
}

fn format_context_probe_json(snap: &UiaSnapshot) -> String {
    let url_json = match snap.browser_url.as_deref() {
        Some(u) => format!("\"{}\"", json_escape(u)),
        None => String::from("null"),
    };
    let focused = match snap.focused_field {
        FocusedFieldKind::Unknown => 0,
        FocusedFieldKind::Username => 1,
        FocusedFieldKind::Password => 2,
    };
    format!(
        r#"{{"url":{url_json},"focused":{focused},"has_pw":{}}}"#,
        snap.has_password_field
    )
}

fn parse_context_probe_json(raw: &str) -> Option<UiaSnapshot> {
    let v = parse_json(raw.trim())?;
    let browser_url = v
        .get("url")
        .and_then(|u| u.as_str())
        .map(String::from);
    let focused_field = match v.get("focused").and_then(|f| f.as_i64()).unwrap_or(0) {
        1 => FocusedFieldKind::Username,
        2 => FocusedFieldKind::Password,
        _ => FocusedFieldKind::Unknown,
    };
    let has_password_field = v
        .get("has_pw")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    Some(UiaSnapshot {
        browser_url,
        focused_field,
        has_password_field,
    })
}

/// Headless CLI entry point invoked by `ailand.exe --probe-context <hwnd> <0|1>`.
/// Keeps `UIAutomationCore.dll` and `UiaManager.dll` completely out of the resident process.
pub fn run_context_probe_cli(hwnd_raw: isize, is_browser: bool) -> String {
    if hwnd_raw == 0 {
        return format_context_probe_json(&UiaSnapshot::default());
    }
    let snap = inspect_uia(hwnd_raw, is_browser);
    format_context_probe_json(&snap)
}

fn inspect_uia_in_subproc(exe: &std::path::Path, hwnd_raw: isize, is_browser: bool) -> UiaSnapshot {
    let mut child = match Command::new(exe)
        .args([
            "--probe-context",
            &hwnd_raw.to_string(),
            if is_browser { "1" } else { "0" },
        ])
        .creation_flags(super::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return UiaSnapshot::default(),
    };
    let deadline = Instant::now() + UIA_SUBPROC_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return UiaSnapshot::default();
                }
                let Some(stdout) = child.stdout.take() else {
                    return UiaSnapshot::default();
                };
                let mut buf = Vec::with_capacity(256);
                let _ = stdout.take(UIA_SUBPROC_MAX_STDOUT as u64).read_to_end(&mut buf);
                return std::str::from_utf8(&buf)
                    .ok()
                    .and_then(parse_context_probe_json)
                    .unwrap_or_default();
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return UiaSnapshot::default();
                }
                std::thread::sleep(Duration::from_millis(6));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return UiaSnapshot::default();
            }
        }
    }
}

fn inspect_uia_with_timeout(hwnd: HWND, is_browser: bool) -> UiaSnapshot {
    let raw = hwnd.0 as isize;
    if let Some(exe) = super::ailand_exe_for_subproc() {
        return inspect_uia_in_subproc(&exe, raw, is_browser);
    }
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("ailand-vault-uia".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let _ = tx.send(inspect_uia(raw, is_browser));
        });
    rx.recv_timeout(UIA_TIMEOUT).unwrap_or_default()
}

/// Captures the foreground window context ONCE on demand before activating the Vault.
pub fn capture_active_context(island_hwnd: HWND) -> ActiveContext {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() || fg == island_hwnd {
        return ActiveContext::default();
    }
    let exe_name = process_exe_name(fg);
    let title = window_title(fg);
    let is_browser = is_browser_exe(&exe_name);
    let snap = inspect_uia_with_timeout(fg, is_browser);
    let extracted_domain = snap
        .browser_url
        .as_deref()
        .and_then(extract_registrable_domain);

    ActiveContext {
        hwnd: fg.0 as isize,
        exe_name,
        window_title: title,
        browser_url: snap.browser_url,
        extracted_domain,
        is_browser,
        focused_field: snap.focused_field,
        has_password_field: snap.has_password_field,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_probe_json_round_trips_special_chars_and_fields() {
        let cases = [
            UiaSnapshot {
                browser_url: None,
                focused_field: FocusedFieldKind::Unknown,
                has_password_field: false,
            },
            UiaSnapshot {
                browser_url: Some("https://example.com/login?q=\"café\"".into()),
                focused_field: FocusedFieldKind::Password,
                has_password_field: true,
            },
            UiaSnapshot {
                browser_url: Some("https://accounts.example.org".into()),
                focused_field: FocusedFieldKind::Username,
                has_password_field: true,
            },
        ];
        for snap in cases {
            let json = format_context_probe_json(&snap);
            assert_eq!(parse_context_probe_json(&json), Some(snap));
        }
        assert_eq!(
            run_context_probe_cli(0, false),
            r#"{"url":null,"focused":0,"has_pw":false}"#
        );
    }
}
