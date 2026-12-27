//! Native Win32 DisplayConfig (1:1 parity with Python `display_config.py` + `profiles_store.py`):
//! 5-pass monitor matching with EDID-swap tolerance, 3-step `SetDisplayConfig` cascade,
//! topology snapshot/rollback guard, `_ensure_primary_monitor`, HDR toggle, and post-EDID audio retries.

mod audio;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use ailand_core::{
    parse_profiles_json, serialize_profiles_json, DisplayAudioProfile, DisplayMonitorInfo,
    ProfileMonitorSpec,
};
use ailand_storage::Storage;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QueryDisplayConfig, SetDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_PIXELFORMAT_32BPP, DISPLAYCONFIG_RATIONAL, DISPLAYCONFIG_ROTATION,
    DISPLAYCONFIG_ROTATION_IDENTITY, DISPLAYCONFIG_SCALING_PREFERRED, DISPLAYCONFIG_SCANLINE_ORDERING,
    DISPLAYCONFIG_SOURCE_MODE, DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ALL_PATHS,
    QDC_ONLY_ACTIVE_PATHS, QUERY_DISPLAY_CONFIG_FLAGS, SDC_ALLOW_CHANGES,
    SDC_ALLOW_PATH_ORDER_CHANGES, SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_SUPPLIED,
    SDC_USE_SUPPLIED_DISPLAY_CONFIG,
};
use windows::Win32::Foundation::{LUID, POINTL};

pub use audio::{list_audio_devices, set_default_audio_device};

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 1;
const INVALID_MODE_IDX: u32 = u32::MAX;
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE: i32 = 16;

const DISPLAY_MAX_RETRIES: usize = 2;
const DISPLAY_RETRY_DELAY_MS: u64 = 1000;
const EDID_SETTLE_DELAY_MS: u64 = 1500;
const AUDIO_MAX_RETRIES: usize = 4;
const AUDIO_RETRY_DELAY_MS: u64 = 1000;

const GENERIC_MONITOR_NAMES: &[&str] = &[
    "",
    "generic pnp monitor",
    "monitor pnp genérico",
    "monitor pnp generico",
    "generic non-pnp monitor",
];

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

#[derive(Clone)]
struct LiveTarget {
    key: (u32, i32, u32),
    device_path: String,
    hw_id: String,
    port_instance: String,
    name: String,
    target_id: u32,
    mode_idx: usize,
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
}

struct TopologySnapshot {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn wide_slice_to_string(buf: &[u16]) -> String {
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

fn is_generic_name(name: &str) -> bool {
    GENERIC_MONITOR_NAMES.contains(&name.trim().to_ascii_lowercase().as_str())
}

fn query_config(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
) -> std::result::Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), i32> {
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
        if rc2 != 0 {
            return Err(rc2);
        }
        paths.truncate(num_paths as usize);
        modes.truncate(num_modes as usize);
        Ok((paths, modes))
    }
}

fn get_target_name(adapter_id: LUID, target_id: u32) -> (String, String) {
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
        let supported = (req2.value & 0x10) != 0 || (req2.value & 0x1) != 0;
        let enabled =
            (req2.value & 0x20) != 0 || req2.active_color_mode == 2 || (req2.value & 0x2) != 0;
        return (supported, enabled);
    }
    (false, false)
}

/// Lists active displays with friendly EDID names and HDR state.
pub fn list_displays() -> Vec<DisplayMonitorInfo> {
    let Ok((active_paths, active_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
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
    let Ok((paths, _)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return (false, "No se pudo consultar DisplayConfig".into());
    };
    let Some(p) = paths.iter().find(|p| p.targetInfo.id == target_id) else {
        return (false, "Monitor no activo".into());
    };
    let aid = p.targetInfo.adapterId;
    let (friendly, path) = get_target_name(aid, target_id);
    let label = if !friendly.is_empty() { friendly } else { extract_hw_id(&path) };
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
        value: u32::from(enable),
    };
    let mut rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    if rc != 0 {
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_TYPE(DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE);
        rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
    }
    if rc == 0 {
        (true, format!("{label}: HDR {}", if enable { "ON" } else { "OFF" }))
    } else {
        (false, format!("Error HDR en {label} (rc={rc})"))
    }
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

// ── 5-Pass Target Matching, Snapshot/Rollback & 3-Step SetDisplayConfig ─────

fn match_monitors_to_targets<'a>(
    saved: &'a [ProfileMonitorSpec],
    live: &'a [LiveTarget],
) -> Vec<(&'a ProfileMonitorSpec, &'a LiveTarget)> {
    let mut used = HashSet::new();
    let mut matched: HashMap<usize, &'a LiveTarget> = HashMap::new();

    // Pass 1: exact device_path match
    for (idx, mon) in saved.iter().enumerate() {
        let sp = mon.device_path.trim().to_ascii_lowercase();
        if sp.is_empty() {
            continue;
        }
        if let Some(t) = live.iter().find(|t| !used.contains(&t.key) && t.device_path.trim().to_ascii_lowercase() == sp) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    // Pass 2: exact hw_id match
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) {
            continue;
        }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() }.to_ascii_lowercase();
        if shw.is_empty() {
            continue;
        }
        if let Some(t) = live.iter().find(|t| {
            !used.contains(&t.key)
                && (t.hw_id.to_ascii_lowercase() == shw || t.device_path.to_ascii_lowercase().contains(&shw))
        }) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    // Pass 3: same physical GPU port + same manufacturer/name (EDID-swap tolerance, e.g. TV Game Mode)
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) {
            continue;
        }
        let sport = if mon.port_instance.is_empty() { extract_port_instance(&mon.device_path) } else { mon.port_instance.clone() }.to_ascii_uppercase();
        if sport.is_empty() {
            continue;
        }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() };
        let smfg = extract_mfg_prefix(&shw);
        let sname = mon.name.trim().to_ascii_lowercase();
        if let Some(t) = live.iter().find(|t| {
            if used.contains(&t.key) || t.port_instance.to_ascii_uppercase() != sport {
                return false;
            }
            let same_mfg = !smfg.is_empty() && extract_mfg_prefix(&t.hw_id) == smfg;
            let same_name = !sname.is_empty() && !is_generic_name(&sname) && t.name.trim().to_ascii_lowercase() == sname;
            same_mfg || same_name
        }) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    // Pass 4: same non-generic friendly name + same manufacturer prefix
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) {
            continue;
        }
        let sname = mon.name.trim().to_ascii_lowercase();
        if sname.is_empty() || is_generic_name(&sname) {
            continue;
        }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() };
        let smfg = extract_mfg_prefix(&shw);
        if let Some(t) = live.iter().find(|t| {
            if used.contains(&t.key) || t.name.trim().to_ascii_lowercase() != sname {
                return false;
            }
            let lmfg = extract_mfg_prefix(&t.hw_id);
            smfg.is_empty() || lmfg.is_empty() || smfg == lmfg
        }) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    // Pass 5: fallback to target_id
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) || mon.target_id == 0 {
            continue;
        }
        if let Some(t) = live.iter().find(|t| !used.contains(&t.key) && t.target_id == mon.target_id) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }

    (0..saved.len())
        .filter_map(|i| matched.get(&i).map(|&t| (&saved[i], t)))
        .collect()
}

fn snapshot_active_topology() -> Option<TopologySnapshot> {
    let (paths, modes) = query_config(QDC_ONLY_ACTIVE_PATHS).ok()?;
    (!paths.is_empty()).then_some(TopologySnapshot { paths, modes })
}

fn restore_topology_snapshot(snap: &TopologySnapshot) -> i32 {
    let modes_opt = (!snap.modes.is_empty()).then_some(snap.modes.as_slice());
    let rc = unsafe {
        SetDisplayConfig(
            Some(&snap.paths),
            modes_opt,
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE,
        )
    };
    if rc == 0 {
        return 0;
    }
    unsafe {
        SetDisplayConfig(
            Some(&snap.paths),
            None,
            SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
        )
    }
}

fn collect_active_live_targets(act_paths: &[DISPLAYCONFIG_PATH_INFO]) -> Vec<LiveTarget> {
    act_paths
        .iter()
        .map(|p| {
            let aid = p.targetInfo.adapterId;
            let tid = p.targetInfo.id;
            let (name, dev_path) = get_target_name(aid, tid);
            LiveTarget {
                key: (aid.LowPart, aid.HighPart, tid),
                hw_id: extract_hw_id(&dev_path),
                port_instance: extract_port_instance(&dev_path),
                device_path: dev_path,
                name,
                target_id: tid,
                mode_idx: unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize,
                paths: vec![*p],
            }
        })
        .collect()
}

fn is_topology_already_active(saved: &[ProfileMonitorSpec]) -> bool {
    if saved.is_empty() {
        return false;
    }
    let Ok((act_paths, act_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return false;
    };
    if act_paths.len() != saved.len() {
        return false;
    }
    let live = collect_active_live_targets(&act_paths);
    let pairs = match_monitors_to_targets(saved, &live);
    if pairs.len() != saved.len() {
        return false;
    }
    let prim_spec = saved.iter().find(|m| m.primary).unwrap_or(&saved[0]);
    let Some((_, prim_target)) = pairs.iter().find(|(m, _)| std::ptr::eq(*m, prim_spec)) else {
        return false;
    };
    let Some(mode) = act_modes.get(prim_target.mode_idx) else {
        return false;
    };
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
        return false;
    }
    let sm = unsafe { mode.Anonymous.sourceMode };
    sm.position.x == 0 && sm.position.y == 0
}

fn ensure_primary_monitor(primary_mon: &ProfileMonitorSpec) -> i32 {
    let Ok((act_paths, mut act_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return -1;
    };
    let live = collect_active_live_targets(&act_paths);
    let slice = [primary_mon.clone()];
    let pairs = match_monitors_to_targets(&slice, &live);
    let Some((_, target)) = pairs.first() else {
        return 0;
    };
    let Some(pm) = act_modes.get(target.mode_idx) else {
        return 0;
    };
    if pm.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
        return 0;
    }
    let sm = unsafe { pm.Anonymous.sourceMode };
    let (px, py) = (sm.position.x, sm.position.y);
    if px == 0 && py == 0 {
        return 0;
    }
    for mode in &mut act_modes {
        if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            unsafe {
                mode.Anonymous.sourceMode.position.x -= px;
                mode.Anonymous.sourceMode.position.y -= py;
            }
        }
    }
    unsafe {
        SetDisplayConfig(
            Some(&act_paths),
            Some(&act_modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE,
        )
    }
}

fn apply_display_topology(saved: &[ProfileMonitorSpec]) -> (bool, String) {
    if saved.is_empty() {
        return (false, "Perfil sin monitores configurados".into());
    }
    if is_topology_already_active(saved) {
        return (true, "already_active".into());
    }
    let prev_snapshot = snapshot_active_topology();
    let (all_paths, _) = match query_config(QDC_ALL_PATHS) {
        Ok(res) => res,
        Err(rc) => return (false, format!("QueryDisplayConfig falló (rc={rc})")),
    };

    let mut targets_map: HashMap<(u32, i32, u32), LiveTarget> = HashMap::new();
    for p in &all_paths {
        if !p.targetInfo.targetAvailable.as_bool() {
            continue;
        }
        let aid = p.targetInfo.adapterId;
        let tid = p.targetInfo.id;
        let key = (aid.LowPart, aid.HighPart, tid);
        targets_map
            .entry(key)
            .and_modify(|e| e.paths.push(*p))
            .or_insert_with(|| {
                let (name, dev_path) = get_target_name(aid, tid);
                LiveTarget {
                    key,
                    hw_id: extract_hw_id(&dev_path),
                    port_instance: extract_port_instance(&dev_path),
                    device_path: dev_path,
                    name,
                    target_id: tid,
                    mode_idx: 0,
                    paths: vec![*p],
                }
            });
    }
    let live_targets: Vec<LiveTarget> = targets_map.into_values().collect();
    let pairs = match_monitors_to_targets(saved, &live_targets);

    let mut chosen_paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut chosen_specs: Vec<&ProfileMonitorSpec> = Vec::new();
    for (idx, (spec, target)) in pairs.iter().enumerate() {
        let desired_source_id = idx as u32;
        let picked = target
            .paths
            .iter()
            .find(|p| p.sourceInfo.id == desired_source_id)
            .or_else(|| target.paths.first());
        if let Some(p) = picked {
            let mut copy = *p;
            copy.sourceInfo.id = desired_source_id;
            chosen_paths.push(copy);
            chosen_specs.push(*spec);
        }
    }

    if chosen_paths.is_empty() || (saved.len() == 1 && chosen_paths.len() != 1) {
        return (false, "Monitor destino no disponible o desconectado".into());
    }
    let primary_spec = chosen_specs
        .iter()
        .copied()
        .find(|m| m.primary)
        .unwrap_or(chosen_specs[0]);

    // Step 1: SDC_TOPOLOGY_SUPPLIED with normalized sourceInfo.id
    let mut topo_paths = chosen_paths.clone();
    for p in &mut topo_paths {
        p.flags = DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.targetInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.sourceInfo.statusFlags = 0;
        p.targetInfo.statusFlags = 0;
    }
    let rc1 = unsafe {
        SetDisplayConfig(
            Some(&topo_paths),
            None,
            SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
        )
    };
    if rc1 == 0 {
        if chosen_paths.len() > 1 {
            let rc_prim = ensure_primary_monitor(primary_spec);
            if rc_prim != 0 {
                let empty_after = query_config(QDC_ONLY_ACTIVE_PATHS)
                    .map(|(p, _)| p.is_empty())
                    .unwrap_or(true);
                if empty_after {
                    if let Some(ref snap) = prev_snapshot {
                        restore_topology_snapshot(snap);
                    }
                }
            }
        }
        return (true, "topology_supplied".into());
    }

    // Step 2: SDC_USE_SUPPLIED_DISPLAY_CONFIG with src_modes relative to primary monitor
    let base_x = primary_spec.pos_x;
    let base_y = primary_spec.pos_y;
    let mut src_paths = chosen_paths.clone();
    let mut src_modes = Vec::with_capacity(chosen_paths.len());
    for (i, (p, spec)) in src_paths.iter_mut().zip(chosen_specs.iter()).enumerate() {
        p.flags = DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = i as u32;
        p.sourceInfo.statusFlags = 0;
        p.targetInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.targetInfo.statusFlags = 0;
        p.targetInfo.rotation = DISPLAYCONFIG_ROTATION(spec.rotation.max(1) as i32);
        p.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
        p.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL { Numerator: 0, Denominator: 0 };
        p.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING(0);

        let mut mode = DISPLAYCONFIG_MODE_INFO {
            infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
            id: p.sourceInfo.id,
            adapterId: p.sourceInfo.adapterId,
            ..Default::default()
        };
        mode.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
            width: spec.width.max(640),
            height: spec.height.max(480),
            pixelFormat: DISPLAYCONFIG_PIXELFORMAT_32BPP,
            position: POINTL {
                x: spec.pos_x - base_x,
                y: spec.pos_y - base_y,
            },
        };
        src_modes.push(mode);
    }
    let rc2 = unsafe {
        SetDisplayConfig(
            Some(&src_paths),
            Some(&src_modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE,
        )
    };
    if rc2 == 0 {
        return (true, "supplied_with_modes".into());
    }

    // Step 3: fallback without explicit modeInfo array
    let mut fallback_paths = topo_paths;
    for p in &mut fallback_paths {
        p.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL { Numerator: 0, Denominator: 0 };
        p.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
        p.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
        p.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING(0);
    }
    let rc3 = unsafe {
        SetDisplayConfig(
            Some(&fallback_paths),
            None,
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE,
        )
    };
    if rc3 == 0 {
        if chosen_paths.len() > 1 {
            ensure_primary_monitor(primary_spec);
        }
        return (true, "supplied_fallback".into());
    }

    // Rollback safety net if active topology was wiped
    let active_ok = query_config(QDC_ONLY_ACTIVE_PATHS)
        .map(|(p, _)| !p.is_empty())
        .unwrap_or(false);
    if !active_ok {
        if let Some(ref snap) = prev_snapshot {
            restore_topology_snapshot(snap);
        }
    }
    (false, format!("SetDisplayConfig falló (rc1={rc1}, rc2={rc2}, rc3={rc3})"))
}

// ── Profile Capture, Persistence & Safe Async-Ready Switching ───────────────

pub fn capture_current_profile(id: &str, name: &str) -> DisplayAudioProfile {
    let displays = list_displays();
    let act = query_config(QDC_ONLY_ACTIVE_PATHS).ok();
    let monitors: Vec<ProfileMonitorSpec> = displays
        .into_iter()
        .map(|d| {
            let mut device_path = String::new();
            let mut port_instance = String::new();
            let mut rotation = 1u32;
            if let Some((ref paths, _)) = act {
                if let Some(p) = paths.iter().find(|p| p.targetInfo.id == d.target_id) {
                    let (_, dp) = get_target_name(p.targetInfo.adapterId, p.targetInfo.id);
                    port_instance = extract_port_instance(&dp);
                    device_path = dp;
                    rotation = p.targetInfo.rotation.0.max(1) as u32;
                }
            }
            ProfileMonitorSpec {
                name: d.name,
                hw_id: d.hw_id,
                port_instance,
                device_path,
                target_id: d.target_id,
                width: d.width,
                height: d.height,
                pos_x: d.pos_x,
                pos_y: d.pos_y,
                rotation,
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
        let legacy = PathBuf::from(local).join("Ailand").join("display_audio_profiles.json");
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

/// Applies a saved display + audio profile with 3-step cascade, display retries, and post-EDID audio retries.
pub fn apply_profile(profile: &DisplayAudioProfile) -> (bool, String) {
    let mut display_method = String::new();
    if !profile.monitors.is_empty() {
        let mut last_err = String::new();
        let mut ok = false;
        for attempt in 0..=DISPLAY_MAX_RETRIES {
            let (success, detail) = apply_display_topology(&profile.monitors);
            if success {
                ok = true;
                display_method = detail;
                break;
            }
            last_err = detail;
            if attempt < DISPLAY_MAX_RETRIES {
                std::thread::sleep(Duration::from_millis(DISPLAY_RETRY_DELAY_MS));
            }
        }
        if !ok {
            return (false, format!("{}: {last_err}", profile.name));
        }
    }

    if !profile.audio_id.is_empty() || !profile.audio_name.is_empty() {
        if display_method != "already_active" {
            std::thread::sleep(Duration::from_millis(EDID_SETTLE_DELAY_MS));
        }
        let mut audio_ok = false;
        let mut audio_err = String::new();
        for attempt in 0..AUDIO_MAX_RETRIES {
            let (ok, detail) = set_default_audio_device(&profile.audio_id, &profile.audio_name);
            if ok {
                audio_ok = true;
                break;
            }
            audio_err = detail;
            if attempt + 1 < AUDIO_MAX_RETRIES {
                std::thread::sleep(Duration::from_millis(AUDIO_RETRY_DELAY_MS));
            }
        }
        if !audio_ok {
            return (
                false,
                format!("«{}»: pantalla OK, audio falló ({audio_err})", profile.name),
            );
        }
    }
    (true, format!("Perfil «{}» aplicado", profile.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_edid_hw_id_port_and_mfg() {
        let path = r"\\?\DISPLAY#SAM7591#5&12345abc&0&UID4356#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(extract_hw_id(path), "SAM7591");
        assert_eq!(extract_port_instance(path), "5&12345ABC&0&UID4356");
        assert_eq!(extract_mfg_prefix("SAM7591"), "SAM");
        assert_eq!(extract_mfg_prefix("12"), "");
    }
}
