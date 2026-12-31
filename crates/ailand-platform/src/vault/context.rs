//! Level-A on-demand contextual capture (0% polling at rest).
//! Captures the previously active HWND once, resolves exe/title, and if it is a browser reads
//! the address bar URL via `IUIAutomation` on a short worker thread with a 250 ms timeout.

use std::sync::mpsc;
use std::time::Duration;

use ailand_vault::{extract_registrable_domain, is_browser_exe, ActiveContext};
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

fn read_browser_url_uia(hwnd_raw: isize) -> Option<String> {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let out = read_browser_url_uia_inner(HWND(hwnd_raw as *mut _));
    if com_ok {
        unsafe { CoUninitialize() };
    }
    out
}

fn read_browser_url_uia_inner(hwnd: HWND) -> Option<String> {
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia.ElementFromHandle(hwnd).ok()?;
        let edit_var = VARIANT::from(UIA_EditControlTypeId.0);
        let cond = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &edit_var)
            .ok()?;
        let edits = root.FindAll(TreeScope_Descendants, &cond).ok()?;
        let count = edits.Length().ok()?.min(24);

        let mut priority2: Option<String> = None;
        let mut priority3: Option<String> = None;
        for i in 0..count {
            let Ok(el) = edits.GetElement(i) else { continue };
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
                return Some(val);
            }
            if priority2.is_none()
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
        priority2.or(priority3)
    }
}

fn read_browser_url_with_timeout(hwnd: HWND) -> Option<String> {
    let raw = hwnd.0 as isize;
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("ailand-vault-uia".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let _ = tx.send(read_browser_url_uia(raw));
        });
    rx.recv_timeout(UIA_TIMEOUT).ok().flatten()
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
    let browser_url = if is_browser {
        read_browser_url_with_timeout(fg)
    } else {
        None
    };
    let extracted_domain = browser_url
        .as_deref()
        .and_then(extract_registrable_domain);

    ActiveContext {
        hwnd: fg.0 as isize,
        exe_name,
        window_title: title,
        browser_url,
        extracted_domain,
        is_browser,
    }
}
