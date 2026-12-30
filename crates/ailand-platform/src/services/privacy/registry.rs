//! Zero-polling `RegNotifyChangeKeyValue` watcher and scanner for Windows
//! `CapabilityAccessManager\ConsentStore\{microphone,webcam}` keys.

use std::collections::HashSet;

use ailand_core::parse_consent_subkey_app_name;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    REG_QWORD, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent};

pub(super) const MIC_SUBKEY: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone");
pub(super) const CAM_SUBKEY: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam");

pub(super) struct ConsentKeyWatch {
    pub(super) hkey: HKEY,
    pub(super) event: HANDLE,
}

unsafe impl Send for ConsentKeyWatch {}

impl ConsentKeyWatch {
    pub(super) fn open(subkey: PCWSTR) -> Option<Self> {
        let mut hkey = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), KEY_READ | KEY_NOTIFY, &mut hkey) }
            .is_err()
        {
            return None;
        }
        let Ok(event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return None;
        };
        Some(Self { hkey, event })
    }

    pub(super) fn rearm(&self) -> bool {
        unsafe {
            let _ = ResetEvent(self.event);
            RegNotifyChangeKeyValue(
                self.hkey,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                Some(self.event),
                true,
            )
            .is_ok()
        }
    }
}

impl Drop for ConsentKeyWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.hkey);
            let _ = CloseHandle(self.event);
        }
    }
}

fn read_u64_value(hkey: HKEY, name: PCWSTR) -> Option<u64> {
    let mut val = 0u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    let mut ty = REG_VALUE_TYPE::default();
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut ty),
            Some((&mut val as *mut u64).cast()),
            Some(&mut size),
        )
    };
    if res.is_ok() && ty == REG_QWORD && size == 8 {
        Some(val)
    } else {
        None
    }
}

fn collect_active_in_key(root: HKEY, non_packaged: bool, out: &mut Vec<(u64, String)>) {
    let mut idx = 0u32;
    let mut name_buf = [0u16; 512];
    loop {
        let mut name_len = name_buf.len() as u32;
        let res = unsafe {
            RegEnumKeyExW(
                root,
                idx,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        if res.is_err() {
            break;
        }
        idx += 1;
        if name_len == 0 {
            continue;
        }
        let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let mut sub_wide: Vec<u16> = sub_name.encode_utf16().collect();
        sub_wide.push(0);
        let mut sub_key = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(sub_wide.as_ptr()), Some(0), KEY_READ, &mut sub_key) }
            .is_err()
        {
            continue;
        }
        if !non_packaged && sub_name.eq_ignore_ascii_case("NonPackaged") {
            collect_active_in_key(sub_key, true, out);
        } else {
            let start = read_u64_value(sub_key, w!("LastUsedTimeStart")).unwrap_or(0);
            let stop = read_u64_value(sub_key, w!("LastUsedTimeStop")).unwrap_or(0);
            if start > 0 && (stop == 0 || stop < start) {
                let label = parse_consent_subkey_app_name(&sub_name, non_packaged);
                if !label.is_empty() {
                    out.push((start, label));
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(sub_key);
        }
    }
}

pub(super) fn scan_active_from_hkey(hkey: HKEY) -> Vec<String> {
    let mut found: Vec<(u64, String)> = Vec::new();
    collect_active_in_key(hkey, false, &mut found);
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (_ts, name) in found {
        if seen.insert(name.to_ascii_lowercase()) {
            out.push(name);
        }
    }
    out
}

pub fn scan_active_consent_apps(subkey: PCWSTR) -> Vec<String> {
    let mut hkey = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), KEY_READ, &mut hkey) }.is_err() {
        return Vec::new();
    }
    let out = scan_active_from_hkey(hkey);
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    out
}

/// Read-only snapshot of `(mic_apps, cam_apps)` currently holding capture devices.
pub fn scan_current_privacy_apps() -> (Vec<String>, Vec<String>) {
    (
        scan_active_consent_apps(MIC_SUBKEY),
        scan_active_consent_apps(CAM_SUBKEY),
    )
}
