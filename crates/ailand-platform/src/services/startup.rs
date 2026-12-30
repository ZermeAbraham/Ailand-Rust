//! Native Windows autostart helper (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
//! Zero background threads and zero RAM overhead.

use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Ailand");

/// Formats the quoted command line registered under `HKCU\...\Run\Ailand`.
pub fn format_startup_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

fn read_startup_command() -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut size = 0u32;
        if RegQueryValueExW(hkey, RUN_VALUE, None, None, None, Some(&mut size)).is_err()
            || size < 2
        {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let ok = RegQueryValueExW(
            hkey,
            RUN_VALUE,
            None,
            None,
            Some(buf.as_mut_ptr().cast::<u8>()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

pub(crate) fn extract_startup_exe(reg_cmd: &str) -> String {
    let t = reg_cmd.trim();
    let raw = if let Some(after_q) = t.strip_prefix('"') {
        after_q.split('"').next().unwrap_or("")
    } else if let Some(idx) = t.to_ascii_lowercase().find(".exe") {
        &t[..idx + 4]
    } else {
        t.split_whitespace().next().unwrap_or("")
    };
    raw.trim().replace('/', "\\")
}

pub(crate) fn command_matches_exe(reg_cmd: &str, exe_path: &Path) -> bool {
    let reg_exe = extract_startup_exe(reg_cmd).to_ascii_lowercase();
    let cur_exe = exe_path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    !reg_exe.is_empty() && reg_exe == cur_exe
}

pub fn is_startup_enabled() -> bool {
    let Some(reg_cmd) = read_startup_command() else {
        return false;
    };
    if let Ok(cur) = std::env::current_exe() {
        return command_matches_exe(&reg_cmd, &cur);
    }
    Path::new(&extract_startup_exe(&reg_cmd)).is_file()
}

/// If Windows autostart is already registered but points to an old path, rewrite it to `current_exe()`.
pub fn sync_startup_exe_path() {
    let Some(reg_cmd) = read_startup_command() else {
        return;
    };
    let Ok(cur) = std::env::current_exe() else {
        return;
    };
    if !command_matches_exe(&reg_cmd, &cur) {
        let _ = set_startup_enabled(true);
    }
}

pub fn set_startup_enabled(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|_| "No se pudo abrir la clave de inicio de Windows".to_string())?;

        let result = if enabled {
            let exe = std::env::current_exe()
                .map_err(|_| "No se pudo determinar la ruta de ailand.exe".to_string())?;
            let cmd = format_startup_command(&exe);
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr().cast::<u8>(),
                wide.len() * std::mem::size_of::<u16>(),
            );
            RegSetValueExW(hkey, RUN_VALUE, Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|_| "No se pudo escribir el registro de inicio".to_string())
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE);
            Ok(())
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn quotes_startup_command_cleanly() {
        let p = PathBuf::from(r"C:\Program Files\Ailand\ailand.exe");
        assert_eq!(format_startup_command(&p), r#""C:\Program Files\Ailand\ailand.exe""#);
        assert!(command_matches_exe(r#""C:\Program Files\Ailand\ailand.exe" --silent"#, &p));
        assert!(command_matches_exe(r#"c:/program files/ailand/ailand.exe"#, &p));
        assert!(!command_matches_exe(r#""C:\Old\ailand.exe""#, &p));
    }
}
