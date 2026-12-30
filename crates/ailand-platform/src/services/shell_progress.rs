//! Event-driven `SHELLHOOK` detector for native Explorer (`OperationStatusWindow`),
//! 7-Zip (`7zG.exe`), NanaZip (`NanaZipG.exe`), and WinRAR (`WinRAR.exe`) progress dialogs.
//! Strictly 0 threads and 0% polling at idle: a 500 ms timer runs ONLY while a dialog HWND is open.

use std::sync::OnceLock;

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DeregisterShellHookWindow, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindow, RegisterShellHookWindow, RegisterWindowMessageW,
};

pub const HSHELL_WINDOWCREATED: usize = 1;
pub const HSHELL_WINDOWDESTROYED: usize = 2;
pub const HSHELL_REDRAW: usize = 6;

const ARCHIVER_EXES: &[&str] = &["7zg.exe", "nanazipg.exe", "winrar.exe"];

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
    if t.is_empty() {
        return None;
    }
    let low = t.to_lowercase();
    let pct = extract_percent(t);

    if class_name.eq_ignore_ascii_case("OperationStatusWindow") {
        let lbl = short_progress_label(&low);
        return Some((lbl.to_string(), pct));
    }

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
    let mut title_buf = [0u16; 256];
    let tlen = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
    if tlen <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);
    let exe_name = if is_explorer_op {
        String::new()
    } else {
        hwnd_exe_name(hwnd)
    };
    parse_shell_progress_title(&class_name, &exe_name, &title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_explorer_and_archiver_progress_titles() {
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
