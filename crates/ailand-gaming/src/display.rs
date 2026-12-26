//! Native Win32 DisplayConfig (EDID monitors, HDR toggle, topology profiles) + CoreAudio endpoint switching.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

use ailand_core::{
    parse_profiles_json, serialize_profiles_json, DisplayAudioProfile, DisplayMonitorInfo,
    ProfileMonitorSpec,
};
use ailand_storage::Storage;
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QueryDisplayConfig, SetDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_PIXELFORMAT_32BPP, DISPLAYCONFIG_RATIONAL, DISPLAYCONFIG_ROTATION_IDENTITY,
    DISPLAYCONFIG_SCALING_PREFERRED, DISPLAYCONFIG_SOURCE_MODE,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, SDC_ALLOW_CHANGES,
    SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
};
use windows::Win32::Foundation::{LUID, S_OK};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, STGM_READ,
};

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 1;

const INVALID_MODE_IDX: u32 = u32::MAX;
const DEVICE_STATE_ACTIVE: u32 = 1;
const E_RENDER: u32 = 0;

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

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);
const IID_IPOLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568B9108_44BF_40B4_9006_86AFE5B5A620);
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};

fn wide_slice_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn extract_hw_id(device_path: &str) -> String {
    let up = device_path.to_ascii_uppercase();
    if let Some(pos) = up.find("DISPLAY#") {
        let rest = &up[pos + 8..];
        return rest.split('#').next().unwrap_or("").to_string();
    }
    String::new()
}

fn extract_port_instance(device_path: &str) -> String {
    let up = device_path.to_ascii_uppercase();
    if let Some(pos) = up.find("DISPLAY#") {
        let mut parts = up[pos + 8..].split('#');
        let _ = parts.next();
        return parts.next().unwrap_or("").to_string();
    }
    String::new()
}

fn query_config(
    flags: windows::Win32::Devices::Display::QUERY_DISPLAY_CONFIG_FLAGS,
) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    let mut num_paths = 0u32;
    let mut num_modes = 0u32;
    unsafe {
        if GetDisplayConfigBufferSizes(flags, &mut num_paths, &mut num_modes).0 != 0 {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths.max(1) as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes.max(1) as usize];
        if QueryDisplayConfig(
            flags,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
        {
            return None;
        }
        paths.truncate(num_paths as usize);
        modes.truncate(num_modes as usize);
        Some((paths, modes))
    }
}

fn get_target_name(adapter_id: LUID, target_id: u32) -> (String, String) {
    let mut req = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    req.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    req.header.adapterId = adapter_id;
    req.header.id = target_id;
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut req.header) };
    if rc != 0 {
        return (String::new(), String::new());
    }
    (
        wide_slice_to_string(&req.monitorFriendlyDeviceName),
        wide_slice_to_string(&req.monitorDevicePath),
    )
}

fn query_hdr_state(adapter_id: LUID, target_id: u32) -> (bool, bool) {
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

    let mut req2 = AdvColorInfo2 {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE(
                DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2,
            ),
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
        let supported = (req2.value & 0x10) != 0 || (req2.value & 0x1) != 0;
        let enabled =
            (req2.value & 0x20) != 0 || req2.active_color_mode == 2 || (req2.value & 0x2) != 0;
        return (supported, enabled);
    }
    (false, false)
}

/// Lists active and available displays with friendly EDID names and HDR state.
pub fn list_displays() -> Vec<DisplayMonitorInfo> {
    let Some((active_paths, active_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for p in &active_paths {
        let aid = p.targetInfo.adapterId;
        let tid = p.targetInfo.id;
        if !seen.insert((aid.LowPart, aid.HighPart, tid)) {
            continue;
        }
        let (friendly, dev_path) = get_target_name(aid, tid);
        let hw_id = extract_hw_id(&dev_path);
        let (hdr_supported, hdr_enabled) = query_hdr_state(aid, tid);
        let (mut w, mut h, mut px, mut py) = (0u32, 0u32, 0i32, 0i32);
        let midx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
        if let Some(m) = active_modes.get(midx) {
            if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                let sm = unsafe { m.Anonymous.sourceMode };
                w = sm.width;
                h = sm.height;
                px = sm.position.x;
                py = sm.position.y;
            }
        }
        let primary = px == 0 && py == 0 && w > 0;
        let name = if !friendly.is_empty() {
            friendly
        } else if !hw_id.is_empty() {
            hw_id.clone()
        } else {
            format!("Monitor {tid}")
        };
        out.push(DisplayMonitorInfo {
            target_id: tid,
            adapter_low: aid.LowPart,
            adapter_high: aid.HighPart,
            name,
            hw_id,
            width: w,
            height: h,
            pos_x: px,
            pos_y: py,
            primary,
            active: true,
            hdr_supported,
            hdr_enabled,
        });
    }
    out.sort_by(|a, b| (!a.primary).cmp(&(!b.primary)).then_with(|| a.name.cmp(&b.name)));
    out
}

pub fn set_monitor_hdr(target_id: u32, enable: bool) -> (bool, String) {
    let Some((paths, _)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return (false, "No se pudo consultar DisplayConfig".into());
    };
    let Some(p) = paths.iter().find(|p| p.targetInfo.id == target_id) else {
        return (false, "Monitor no activo".into());
    };
    let aid = p.targetInfo.adapterId;
    let (friendly, path) = get_target_name(aid, target_id);
    let label = if !friendly.is_empty() {
        friendly
    } else {
        extract_hw_id(&path)
    };
    let (supported, _) = query_hdr_state(aid, target_id);
    if !supported {
        return (false, format!("{label} no soporta HDR"));
    }
    let mut req = SetAdvColorState {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
            size: std::mem::size_of::<SetAdvColorState>() as u32,
            adapterId: aid,
            id: target_id,
        },
        value: if enable { 1 } else { 0 },
    };
    let mut rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    if rc != 0 {
        req.header.r#type = windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE(
            DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE,
        );
        rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    }
    if rc == 0 {
        (true, format!("{label}: HDR {}", if enable { "ON" } else { "OFF" }))
    } else {
        (false, format!("Error HDR en {label} (rc={rc})"))
    }
}

/// Toggles HDR on a specific monitor or all active HDR-capable monitors.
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
        (
            true,
            format!("HDR {} ({joined})", if next_on { "activado" } else { "desactivado" }),
        )
    } else {
        (false, joined)
    }
}

// ── CoreAudio Endpoint Enumeration & Switching via COM vtable ───────────────

unsafe fn vtbl_entry(obj: *mut c_void, idx: usize) -> *const c_void {
    let vtbl = *(obj.cast::<*const *const c_void>());
    *vtbl.add(idx)
}

unsafe fn release_com(obj: *mut c_void) {
    if !obj.is_null() {
        let f: extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(vtbl_entry(obj, 2));
        let _ = f(obj);
    }
}

unsafe fn read_mmdevice_id_name(dev: *mut c_void) -> (String, String) {
    let mut id_ptr: *mut u16 = ptr::null_mut();
    let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
        std::mem::transmute(vtbl_entry(dev, 5));
    let id = if get_id(dev, &mut id_ptr) == 0 && !id_ptr.is_null() {
        let mut len = 0usize;
        while *id_ptr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(id_ptr, len));
        CoTaskMemFree(Some(id_ptr.cast()));
        s
    } else {
        String::new()
    };

    let mut name = String::new();
    let mut ps: *mut c_void = ptr::null_mut();
    let open_ps: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtbl_entry(dev, 4));
    if open_ps(dev, STGM_READ.0, &mut ps) == 0 && !ps.is_null() {
        let mut pv = PROPVARIANT::default();
        let get_val: extern "system" fn(*mut c_void, *const PropertyKey, *mut PROPVARIANT) -> i32 =
            std::mem::transmute(vtbl_entry(ps, 5));
        if get_val(ps, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) == 0 {
            let s = pv.to_string();
            if !s.is_empty() {
                name = s;
            }
            let _ = PropVariantClear(&mut pv);
        }
        release_com(ps);
    }
    if name.is_empty() {
        name = id.clone();
    }
    (id, name)
}

pub fn list_audio_devices() -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = com_hr == S_OK;
        let enum_obj: *mut c_void = match CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_MM_DEVICE_ENUMERATOR,
            None,
            CLSCTX_ALL,
        ) {
            Ok(unk) => {
                let mut raw: *mut c_void = ptr::null_mut();
                let qi: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(windows::core::Interface::as_raw(&unk), 0));
                if qi(
                    windows::core::Interface::as_raw(&unk),
                    &IID_IMM_DEVICE_ENUMERATOR,
                    &mut raw,
                ) == 0
                {
                    raw
                } else {
                    ptr::null_mut()
                }
            }
            Err(_) => ptr::null_mut(),
        };
        if !enum_obj.is_null() {
            let mut default_id = String::new();
            let mut def_dev: *mut c_void = ptr::null_mut();
            let get_def: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_entry(enum_obj, 4));
            if get_def(enum_obj, E_RENDER, 0, &mut def_dev) == 0 && !def_dev.is_null() {
                let (id, _) = read_mmdevice_id_name(def_dev);
                default_id = id;
                release_com(def_dev);
            }

            let mut coll: *mut c_void = ptr::null_mut();
            let enum_eps: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_entry(enum_obj, 3));
            if enum_eps(enum_obj, E_RENDER, DEVICE_STATE_ACTIVE, &mut coll) == 0 && !coll.is_null()
            {
                let mut count = 0u32;
                let get_cnt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                    std::mem::transmute(vtbl_entry(coll, 3));
                let _ = get_cnt(coll, &mut count);
                let item_fn: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(coll, 4));
                for idx in 0..count {
                    let mut dev: *mut c_void = ptr::null_mut();
                    if item_fn(coll, idx, &mut dev) == 0 && !dev.is_null() {
                        let (id, name) = read_mmdevice_id_name(dev);
                        if !id.is_empty() {
                            out.push((id.clone(), name, id == default_id));
                        }
                        release_com(dev);
                    }
                }
                release_com(coll);
            }
            release_com(enum_obj);
        }
        if need_uninit {
            CoUninitialize();
        }
    }
    out
}

pub fn set_default_audio_device(device_id: &str, fallback_name: &str) -> (bool, String) {
    let active = list_audio_devices();
    let target_id = active
        .iter()
        .find(|(id, _, _)| !device_id.is_empty() && id.eq_ignore_ascii_case(device_id))
        .or_else(|| {
            let needle = fallback_name.trim().to_ascii_lowercase();
            (!needle.is_empty())
                .then(|| {
                    active
                        .iter()
                        .find(|(_, n, _)| n.to_ascii_lowercase().contains(&needle))
                })
                .flatten()
        })
        .map(|(id, _, _)| id.clone());

    let Some(target_id) = target_id else {
        return (false, format!("Audio no disponible ({fallback_name})"));
    };

    let wid = HSTRING::from(&target_id);
    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = com_hr == S_OK;
        let policy: *mut c_void = match CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_POLICY_CONFIG_CLIENT,
            None,
            CLSCTX_ALL,
        ) {
            Ok(unk) => {
                let mut raw: *mut c_void = ptr::null_mut();
                let qi: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(windows::core::Interface::as_raw(&unk), 0));
                let mut hr = qi(
                    windows::core::Interface::as_raw(&unk),
                    &IID_IPOLICY_CONFIG,
                    &mut raw,
                );
                if hr != 0 || raw.is_null() {
                    hr = qi(
                        windows::core::Interface::as_raw(&unk),
                        &IID_IPOLICY_CONFIG_VISTA,
                        &mut raw,
                    );
                }
                if hr == 0 {
                    raw
                } else {
                    ptr::null_mut()
                }
            }
            Err(_) => ptr::null_mut(),
        };
        let res = if !policy.is_null() {
            // IPolicyConfig::SetDefaultEndpoint is vtable index 13.
            let set_ep: extern "system" fn(*mut c_void, PCWSTR, u32) -> i32 =
                std::mem::transmute(vtbl_entry(policy, 13));
            let mut ok = true;
            for role in [0u32, 1u32, 2u32] {
                if set_ep(policy, PCWSTR(wid.as_ptr()), role) != 0 {
                    ok = false;
                }
            }
            release_com(policy);
            if ok {
                (true, "Audio actualizado".into())
            } else {
                (false, "IPolicyConfig devolvió error".into())
            }
        } else {
            (false, "IPolicyConfig no disponible".into())
        };
        if need_uninit {
            CoUninitialize();
        }
        res
    }
}

// ── Profile Capture, Persistence & Safe Switching ───────────────────────────

pub fn capture_current_profile(id: &str, name: &str) -> DisplayAudioProfile {
    let displays = list_displays();
    let monitors: Vec<ProfileMonitorSpec> = displays
        .into_iter()
        .map(|d| {
            let port_instance = if let Some((paths, _)) = query_config(QDC_ONLY_ACTIVE_PATHS) {
                paths
                    .iter()
                    .find(|p| p.targetInfo.id == d.target_id)
                    .map(|p| {
                        let (_, dev_path) = get_target_name(p.targetInfo.adapterId, p.targetInfo.id);
                        extract_port_instance(&dev_path)
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            ProfileMonitorSpec {
                name: d.name,
                hw_id: d.hw_id,
                port_instance,
                target_id: d.target_id,
                width: d.width,
                height: d.height,
                pos_x: d.pos_x,
                pos_y: d.pos_y,
                primary: d.primary,
            }
        })
        .collect();
    let (audio_id, audio_name) = list_audio_devices()
        .into_iter()
        .find(|(_, _, def)| *def)
        .map(|(i, n, _)| (i, n))
        .unwrap_or_default();

    DisplayAudioProfile {
        id: id.to_string(),
        name: name.to_string(),
        monitors,
        audio_id,
        audio_name,
    }
}

/// Loads profiles from `cache.db`, auto-importing Python's `display_audio_profiles.json` on first run.
pub fn load_profiles(storage: &Storage) -> Vec<DisplayAudioProfile> {
    if let Some(raw) = storage.get_setting("display_profiles") {
        let parsed = parse_profiles_json(&raw);
        if !parsed.is_empty() {
            return parsed;
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let legacy = PathBuf::from(local)
            .join("Ailand")
            .join("display_audio_profiles.json");
        if legacy.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&legacy) {
                let parsed = parse_profiles_json(&raw);
                if !parsed.is_empty() {
                    save_profiles(storage, &parsed);
                    return parsed;
                }
            }
        }
    }
    Vec::new()
}

pub fn save_profiles(storage: &Storage, profiles: &[DisplayAudioProfile]) {
    storage.set_setting("display_profiles", &serialize_profiles_json(profiles));
}

/// Applies a saved display + audio profile via `SetDisplayConfig` and `IPolicyConfig`.
pub fn apply_profile(profile: &DisplayAudioProfile) -> (bool, String) {
    if !profile.monitors.is_empty() {
        let Some((all_paths, _)) = query_config(QDC_ALL_PATHS) else {
            return (false, "No se pudo leer topología DisplayConfig".into());
        };
        let mut chosen: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
        let mut used_targets = std::collections::HashSet::new();

        for spec in &profile.monitors {
            let matched = all_paths.iter().find(|p| {
                if !p.targetInfo.targetAvailable.as_bool() {
                    return false;
                }
                let tid = p.targetInfo.id;
                if used_targets.contains(&tid) {
                    return false;
                }
                let (friendly, path) = get_target_name(p.targetInfo.adapterId, tid);
                let hw = extract_hw_id(&path);
                let port = extract_port_instance(&path);
                (!spec.hw_id.is_empty()
                    && hw.eq_ignore_ascii_case(&spec.hw_id)
                    && (spec.port_instance.is_empty()
                        || port.eq_ignore_ascii_case(&spec.port_instance)))
                    || (!spec.hw_id.is_empty() && hw.eq_ignore_ascii_case(&spec.hw_id))
                    || (!spec.name.is_empty() && friendly.eq_ignore_ascii_case(&spec.name))
                    || (spec.target_id != 0 && tid == spec.target_id)
            });
            if let Some(p) = matched {
                let mut copy = *p;
                copy.flags |= DISPLAYCONFIG_PATH_ACTIVE;
                copy.sourceInfo.Anonymous.modeInfoIdx = chosen.len() as u32;
                copy.targetInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
                copy.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
                    Numerator: 0,
                    Denominator: 0,
                };
                copy.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
                copy.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
                used_targets.insert(copy.targetInfo.id);
                chosen.push(copy);
            }
        }

        if chosen.is_empty() {
            return (
                false,
                format!("Ningún monitor del perfil «{}» está conectado", profile.name),
            );
        }

        let mut src_modes = Vec::with_capacity(chosen.len());
        for (i, (spec, path)) in profile.monitors.iter().zip(chosen.iter()).enumerate() {
            let mut mode = DISPLAYCONFIG_MODE_INFO {
                infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
                id: path.sourceInfo.id,
                adapterId: path.sourceInfo.adapterId,
                ..Default::default()
            };
            mode.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
                width: spec.width.max(640),
                height: spec.height.max(480),
                pixelFormat: DISPLAYCONFIG_PIXELFORMAT_32BPP,
                position: windows::Win32::Foundation::POINTL {
                    x: spec.pos_x,
                    y: spec.pos_y,
                },
            };
            mode.id = path.sourceInfo.id;
            let _ = i;
            src_modes.push(mode);
        }

        let flags = SDC_APPLY
            | SDC_USE_SUPPLIED_DISPLAY_CONFIG
            | SDC_ALLOW_CHANGES
            | SDC_SAVE_TO_DATABASE;
        let mut rc = unsafe { SetDisplayConfig(Some(&chosen), Some(&src_modes), flags) };
        if rc != 0 {
            rc = unsafe { SetDisplayConfig(Some(&chosen), None, flags) };
        }
        if rc != 0 {
            return (false, format!("SetDisplayConfig falló (rc={rc})"));
        }
    }

    if !profile.audio_id.is_empty() || !profile.audio_name.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(600));
        let _ = set_default_audio_device(&profile.audio_id, &profile.audio_name);
    }
    (true, format!("Perfil «{}» aplicado", profile.name))
}
