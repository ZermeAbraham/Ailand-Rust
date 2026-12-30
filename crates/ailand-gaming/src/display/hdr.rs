//! Per-monitor HDR query & toggle using DisplayConfig Advanced Color APIs.

use ailand_core::DisplayMonitorInfo;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo,
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::LUID;

use super::edid::{extract_hw_id, get_target_name, query_config};
use super::list_displays;

const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE: i32 = 16;

#[repr(C)]
struct AdvColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: u32,
    bits_per_color_channel: u32,
}

#[repr(C)]
struct AdvColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: u32,
    bits_per_color_channel: u32,
    active_color_mode: u32,
}

#[repr(C)]
struct SetAdvColorState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
}

pub(super) fn query_hdr_state(adapter_id: LUID, target_id: u32) -> (bool, bool) {
    // Windows 11 24H2+ API first: distinguishes HDR from Auto Color Management (WCG/ACM).
    let mut req2 = AdvColorInfo2 {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2),
            size: std::mem::size_of::<AdvColorInfo2>() as u32,
            adapterId: adapter_id,
            id: target_id,
        },
        value: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
        active_color_mode: 0,
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut req2.header) } == 0 {
        // Strictly check HDR-specific bits (never WCG/ACM bits 0x1/0x2).
        let supported = (req2.value & 0x10) != 0;
        let enabled = (req2.value & 0x20) != 0 || req2.active_color_mode == 2;
        return (supported, enabled);
    }
    // Pre-24H2 fallback (Win10 / Win11 21H2–23H2).
    let mut req = AdvColorInfo {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: std::mem::size_of::<AdvColorInfo>() as u32,
            adapterId: adapter_id,
            id: target_id,
        },
        value: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut req.header) } == 0 {
        return ((req.value & 0x1) != 0, (req.value & 0x2) != 0);
    }
    (false, false)
}

pub(super) fn set_monitor_hdr_on_adapter(aid: LUID, target_id: u32, enable: bool) -> (bool, String) {
    let (friendly, path) = get_target_name(aid, target_id);
    let label = if !friendly.is_empty() { friendly } else { extract_hw_id(&path) };
    let (supported, _) = query_hdr_state(aid, target_id);
    if !supported {
        return (false, format!("{label} no soporta HDR"));
    }
    // Prefer Win11 24H2+ SET_HDR_STATE (type 16) before legacy SET_ADVANCED_COLOR_STATE (type 10).
    let mut req = SetAdvColorState {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE),
            size: std::mem::size_of::<SetAdvColorState>() as u32,
            adapterId: aid,
            id: target_id,
        },
        value: u32::from(enable),
    };
    let mut rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    if rc != 0 {
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
        rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    }
    if rc == 0 {
        (true, format!("{label}: HDR {}", if enable { "ON" } else { "OFF" }))
    } else {
        (false, format!("Error HDR en {label} (rc={rc})"))
    }
}

pub fn set_monitor_hdr(target_id: u32, enable: bool) -> (bool, String) {
    let Ok((paths, _)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return (false, "No se pudo consultar DisplayConfig".into());
    };
    let Some(p) = paths.iter().find(|p| p.targetInfo.id == target_id) else {
        return (false, "Monitor no activo".into());
    };
    set_monitor_hdr_on_adapter(p.targetInfo.adapterId, target_id, enable)
}

pub fn toggle_monitor_hdr(target_id: Option<u32>) -> (bool, String) {
    let mons: Vec<DisplayMonitorInfo> = list_displays()
        .into_iter()
        .filter(|m| m.hdr_supported)
        .collect();
    if mons.is_empty() {
        return (false, "Ningún monitor activo soporta HDR".into());
    }
    if let Some(tid) = target_id {
        let Some(m) = mons.iter().find(|m| m.target_id == tid) else {
            return (false, "Monitor HDR no encontrado".into());
        };
        return set_monitor_hdr(tid, !m.hdr_enabled);
    }
    let next_on = !mons.iter().any(|m| m.hdr_enabled);
    let mut ok_all = true;
    let mut names = Vec::new();
    for m in &mons {
        let (ok, msg) = set_monitor_hdr(m.target_id, next_on);
        if ok {
            names.push(m.name.clone());
        } else {
            ok_all = false;
            names.push(msg);
        }
    }
    let joined = names.join(", ");
    if ok_all {
        (true, format!("HDR {} ({joined})", if next_on { "activado" } else { "desactivado" }))
    } else {
        (false, joined)
    }
}
