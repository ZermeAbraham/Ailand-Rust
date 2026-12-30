//! EDID/device-path parsing and live DisplayConfig buffer queries.

use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QUERY_DISPLAY_CONFIG_FLAGS,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID};

pub(super) const GENERIC_MONITOR_NAMES: &[&str] = &[
    "",
    "generic pnp monitor",
    "monitor pnp genérico",
    "monitor pnp generico",
    "generic non-pnp monitor",
];

pub(super) fn wide_slice_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

pub(crate) fn extract_hw_id(device_path: &str) -> String {
    let up = device_path.to_ascii_uppercase();
    if let Some(pos) = up.find("DISPLAY#") {
        let rest = &up[pos + 8..];
        return rest.split('#').next().unwrap_or("").to_string();
    }
    String::new()
}

pub(crate) fn extract_port_instance(device_path: &str) -> String {
    let up = device_path.to_ascii_uppercase();
    if let Some(pos) = up.find("DISPLAY#") {
        let mut parts = up[pos + 8..].split('#');
        let _ = parts.next();
        return parts.next().unwrap_or("").to_string();
    }
    String::new()
}

pub(crate) fn extract_mfg_prefix(hw_id: &str) -> String {
    let clean = hw_id.trim().to_ascii_uppercase();
    if clean.len() >= 3 && clean.as_bytes()[..3].iter().all(|b| b.is_ascii_alphabetic()) {
        clean[..3].to_string()
    } else {
        String::new()
    }
}

pub(super) fn is_generic_name(name: &str) -> bool {
    GENERIC_MONITOR_NAMES.contains(&name.trim().to_ascii_lowercase().as_str())
}

pub(super) fn query_config(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
) -> std::result::Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), i32> {
    let insufficient = ERROR_INSUFFICIENT_BUFFER.0 as i32;
    for _attempt in 0..5 {
        let mut num_paths = 0u32;
        let mut num_modes = 0u32;
        unsafe {
            let rc = GetDisplayConfigBufferSizes(flags, &mut num_paths, &mut num_modes).0 as i32;
            if rc != 0 {
                return Err(rc);
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths.max(1) as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes.max(1) as usize];
            let rc2 = QueryDisplayConfig(
                flags,
                &mut num_paths,
                paths.as_mut_ptr(),
                &mut num_modes,
                modes.as_mut_ptr(),
                None,
            )
            .0 as i32;
            if rc2 == insufficient {
                continue;
            }
            if rc2 != 0 {
                return Err(rc2);
            }
            paths.truncate(num_paths as usize);
            modes.truncate(num_modes as usize);
            return Ok((paths, modes));
        }
    }
    Err(insufficient)
}

pub(super) fn get_target_name(adapter_id: LUID, target_id: u32) -> (String, String) {
    let mut req = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    req.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    req.header.adapterId = adapter_id;
    req.header.id = target_id;
    if unsafe { DisplayConfigGetDeviceInfo(&mut req.header) } != 0 {
        return (String::new(), String::new());
    }
    (
        wide_slice_to_string(&req.monitorFriendlyDeviceName),
        wide_slice_to_string(&req.monitorDevicePath),
    )
}
