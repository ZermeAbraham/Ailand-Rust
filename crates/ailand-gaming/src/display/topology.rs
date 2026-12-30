//! 5-pass monitor matching (EDID-swap tolerant), topology snapshot/rollback, and 3-step `SetDisplayConfig`.

use std::collections::{HashMap, HashSet};

use ailand_core::ProfileMonitorSpec;
use windows::Win32::Devices::Display::{
    SetDisplayConfig, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_PIXELFORMAT_32BPP, DISPLAYCONFIG_RATIONAL,
    DISPLAYCONFIG_ROTATION, DISPLAYCONFIG_ROTATION_IDENTITY, DISPLAYCONFIG_SCALING_PREFERRED,
    DISPLAYCONFIG_SCANLINE_ORDERING, DISPLAYCONFIG_SOURCE_MODE, QDC_ALL_PATHS,
    QDC_ONLY_ACTIVE_PATHS, SDC_ALLOW_CHANGES, SDC_ALLOW_PATH_ORDER_CHANGES, SDC_APPLY,
    SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_SUPPLIED, SDC_USE_SUPPLIED_DISPLAY_CONFIG, SDC_VALIDATE,
};
use windows::Win32::Foundation::POINTL;

use super::edid::{
    extract_hw_id, extract_mfg_prefix, extract_port_instance, get_target_name, is_generic_name,
    query_config,
};

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 1;
const INVALID_MODE_IDX: u32 = u32::MAX;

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

pub(super) struct TopologySnapshot {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn match_monitors_to_targets<'a>(
    saved: &'a [ProfileMonitorSpec],
    live: &'a [LiveTarget],
) -> Vec<(&'a ProfileMonitorSpec, &'a LiveTarget)> {
    let mut used = HashSet::new();
    let mut matched: HashMap<usize, &'a LiveTarget> = HashMap::new();

    for (idx, mon) in saved.iter().enumerate() {
        let sp = mon.device_path.trim().to_ascii_lowercase();
        if !sp.is_empty() {
            if let Some(t) = live.iter().find(|t| !used.contains(&t.key) && t.device_path.trim().to_ascii_lowercase() == sp) {
                matched.insert(idx, t);
                used.insert(t.key);
            }
        }
    }
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) { continue; }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() }.to_ascii_lowercase();
        if !shw.is_empty() {
            if let Some(t) = live.iter().find(|t| !used.contains(&t.key) && (t.hw_id.to_ascii_lowercase() == shw || t.device_path.to_ascii_lowercase().contains(&shw))) {
                matched.insert(idx, t);
                used.insert(t.key);
            }
        }
    }
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) { continue; }
        let sport = if mon.port_instance.is_empty() { extract_port_instance(&mon.device_path) } else { mon.port_instance.clone() }.to_ascii_uppercase();
        if sport.is_empty() { continue; }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() };
        let smfg = extract_mfg_prefix(&shw);
        let sname = mon.name.trim().to_ascii_lowercase();
        if let Some(t) = live.iter().find(|t| {
            !used.contains(&t.key)
                && t.port_instance.to_ascii_uppercase() == sport
                && ((!smfg.is_empty() && extract_mfg_prefix(&t.hw_id) == smfg)
                    || (!sname.is_empty() && !is_generic_name(&sname) && t.name.trim().to_ascii_lowercase() == sname))
        }) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) { continue; }
        let sname = mon.name.trim().to_ascii_lowercase();
        if sname.is_empty() || is_generic_name(&sname) { continue; }
        let shw = if mon.hw_id.is_empty() { extract_hw_id(&mon.device_path) } else { mon.hw_id.clone() };
        let smfg = extract_mfg_prefix(&shw);
        if let Some(t) = live.iter().find(|t| {
            !used.contains(&t.key)
                && t.name.trim().to_ascii_lowercase() == sname
                && (smfg.is_empty() || extract_mfg_prefix(&t.hw_id).is_empty() || smfg == extract_mfg_prefix(&t.hw_id))
        }) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }
    for (idx, mon) in saved.iter().enumerate() {
        if matched.contains_key(&idx) || mon.target_id == 0 { continue; }
        if let Some(t) = live.iter().find(|t| !used.contains(&t.key) && t.target_id == mon.target_id) {
            matched.insert(idx, t);
            used.insert(t.key);
        }
    }

    (0..saved.len()).filter_map(|i| matched.get(&i).map(|&t| (&saved[i], t))).collect()
}

pub(super) fn snapshot_active_topology() -> Option<TopologySnapshot> {
    let (paths, modes) = query_config(QDC_ONLY_ACTIVE_PATHS).ok()?;
    (!paths.is_empty()).then_some(TopologySnapshot { paths, modes })
}

fn verify_expected_targets_active(expected_keys: &[(u32, i32, u32)]) -> bool {
    let Ok((act_paths, _)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return false;
    };
    if act_paths.is_empty() {
        return false;
    }
    expected_keys.iter().all(|k| {
        act_paths.iter().any(|p| {
            (p.targetInfo.adapterId.LowPart, p.targetInfo.adapterId.HighPart, p.targetInfo.id) == *k
        })
    })
}

fn persist_active_topology() {
    if let Ok((act_paths, act_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) {
        if !act_paths.is_empty() {
            let modes_opt = (!act_modes.is_empty()).then_some(act_modes.as_slice());
            unsafe {
                let _ = SetDisplayConfig(
                    Some(&act_paths),
                    modes_opt,
                    SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE,
                );
            }
        }
    }
}

fn restore_topology_snapshot(snap: &TopologySnapshot) -> i32 {
    let modes_opt = (!snap.modes.is_empty()).then_some(snap.modes.as_slice());
    let rc = unsafe {
        SetDisplayConfig(Some(&snap.paths), modes_opt, SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE)
    };
    if rc == 0 { 0 } else {
        unsafe { SetDisplayConfig(Some(&snap.paths), None, SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES) }
    }
}

fn collect_active_live_targets(act_paths: &[DISPLAYCONFIG_PATH_INFO]) -> Vec<LiveTarget> {
    act_paths.iter().map(|p| {
        let (aid, tid) = (p.targetInfo.adapterId, p.targetInfo.id);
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
    }).collect()
}

fn is_topology_already_active(saved: &[ProfileMonitorSpec]) -> bool {
    if saved.is_empty() { return false; }
    let Ok((act_paths, act_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else { return false };
    if act_paths.len() != saved.len() { return false; }
    let live = collect_active_live_targets(&act_paths);
    let pairs = match_monitors_to_targets(saved, &live);
    if pairs.len() != saved.len() { return false; }
    let prim_spec = saved.iter().find(|m| m.primary).unwrap_or(&saved[0]);
    let (base_x, base_y) = (prim_spec.pos_x, prim_spec.pos_y);
    for (spec, target) in &pairs {
        let Some(mode) = act_modes.get(target.mode_idx) else { return false };
        if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE { return false; }
        let sm = unsafe { mode.Anonymous.sourceMode };
        let exp_x = spec.pos_x - base_x;
        let exp_y = spec.pos_y - base_y;
        if sm.position.x != exp_x || sm.position.y != exp_y {
            return false;
        }
        if spec.width >= 640 && spec.height >= 480 && (sm.width != spec.width || sm.height != spec.height) {
            return false;
        }
        let live_rot = target.paths[0].targetInfo.rotation.0.max(1) as u32;
        if spec.rotation >= 1 && spec.rotation <= 4 && live_rot != spec.rotation {
            return false;
        }
    }
    true
}

fn ensure_primary_monitor(primary_mon: &ProfileMonitorSpec) -> i32 {
    let Ok((act_paths, mut act_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else { return -1 };
    let live = collect_active_live_targets(&act_paths);
    let slice = [primary_mon.clone()];
    let pairs = match_monitors_to_targets(&slice, &live);
    let Some((_, target)) = pairs.first() else { return 0 };
    let Some(pm) = act_modes.get(target.mode_idx) else { return 0 };
    if pm.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE { return 0; }
    let sm = unsafe { pm.Anonymous.sourceMode };
    let (px, py) = (sm.position.x, sm.position.y);
    if px == 0 && py == 0 { return 0; }
    for mode in &mut act_modes {
        if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            unsafe {
                mode.Anonymous.sourceMode.position.x -= px;
                mode.Anonymous.sourceMode.position.y -= py;
            }
        }
    }
    unsafe { SetDisplayConfig(Some(&act_paths), Some(&act_modes), SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE) }
}

pub(super) fn apply_display_topology(
    saved: &[ProfileMonitorSpec],
    prev_snapshot: Option<&TopologySnapshot>,
) -> (bool, String) {
    if saved.is_empty() { return (false, "Perfil sin monitores configurados".into()); }
    if is_topology_already_active(saved) { return (true, "already_active".into()); }
    let (all_paths, _) = match query_config(QDC_ALL_PATHS) {
        Ok(res) => res,
        Err(rc) => return (false, format!("QueryDisplayConfig falló (rc={rc})")),
    };

    let mut targets_map: HashMap<(u32, i32, u32), LiveTarget> = HashMap::new();
    for p in &all_paths {
        if !p.targetInfo.targetAvailable.as_bool() { continue; }
        let (aid, tid) = (p.targetInfo.adapterId, p.targetInfo.id);
        let key = (aid.LowPart, aid.HighPart, tid);
        targets_map.entry(key).and_modify(|e| e.paths.push(*p)).or_insert_with(|| {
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

    let mut chosen_paths = Vec::new();
    let mut chosen_specs = Vec::new();
    let mut expected_keys = Vec::new();
    // Assign sourceInfo.id independently per GPU adapter LUID to avoid multi-GPU collisions.
    let mut next_source_per_adapter: HashMap<(u32, i32), u32> = HashMap::new();
    for (spec, target) in &pairs {
        let adapter_key = (target.key.0, target.key.1);
        let sid_slot = next_source_per_adapter.entry(adapter_key).or_insert(0);
        let sid = *sid_slot;
        *sid_slot += 1;
        if let Some(p) = target.paths.iter().find(|p| p.sourceInfo.id == sid).or_else(|| target.paths.first()) {
            let mut copy = *p;
            copy.sourceInfo.id = sid;
            chosen_paths.push(copy);
            chosen_specs.push(*spec);
            expected_keys.push(target.key);
        }
    }
    if chosen_paths.is_empty() || (saved.len() == 1 && chosen_paths.len() != 1) {
        return (false, "Monitor destino no disponible o desconectado".into());
    }
    let primary_spec = chosen_specs.iter().copied().find(|m| m.primary).unwrap_or(chosen_specs[0]);

    let mut topo_paths = chosen_paths.clone();
    for p in &mut topo_paths {
        p.flags = DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.targetInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.sourceInfo.statusFlags = 0;
        p.targetInfo.statusFlags = 0;
    }
    let rc1 = unsafe { SetDisplayConfig(Some(&topo_paths), None, SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES) };
    if rc1 == 0 {
        if !verify_expected_targets_active(&expected_keys) {
            if let Some(snap) = prev_snapshot { restore_topology_snapshot(snap); }
            return (false, "El monitor destino no se activó; se restauró la configuración previa".into());
        }
        if chosen_paths.len() > 1 && ensure_primary_monitor(primary_spec) != 0
            && !verify_expected_targets_active(&expected_keys)
        {
            if let Some(snap) = prev_snapshot { restore_topology_snapshot(snap); }
            return (false, "No se pudo fijar monitor principal; se restauró la configuración previa".into());
        }
        return (true, "topology_supplied".into());
    }

    let (base_x, base_y) = (primary_spec.pos_x, primary_spec.pos_y);
    let mut src_paths = chosen_paths.clone();
    let mut src_modes = Vec::with_capacity(chosen_paths.len());
    for (i, (p, spec)) in src_paths.iter_mut().zip(chosen_specs.iter()).enumerate() {
        p.flags = DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = i as u32;
        p.sourceInfo.statusFlags = 0;
        p.targetInfo.Anonymous.modeInfoIdx = INVALID_MODE_IDX;
        p.targetInfo.statusFlags = 0;
        p.targetInfo.rotation = DISPLAYCONFIG_ROTATION(spec.rotation.clamp(1, 4) as i32);
        p.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
        p.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL { Numerator: 0, Denominator: 0 };
        p.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING(0);
        let mut mode = DISPLAYCONFIG_MODE_INFO { infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, id: p.sourceInfo.id, adapterId: p.sourceInfo.adapterId, ..Default::default() };
        mode.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE { width: spec.width.max(640), height: spec.height.max(480), pixelFormat: DISPLAYCONFIG_PIXELFORMAT_32BPP, position: POINTL { x: spec.pos_x - base_x, y: spec.pos_y - base_y } };
        src_modes.push(mode);
    }
    let val2 = unsafe { SetDisplayConfig(Some(&src_paths), Some(&src_modes), SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES) };
    let rc2 = if val2 == 0 {
        unsafe { SetDisplayConfig(Some(&src_paths), Some(&src_modes), SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES) }
    } else {
        val2
    };
    if rc2 == 0 {
        if verify_expected_targets_active(&expected_keys) {
            persist_active_topology();
            return (true, "supplied_with_modes".into());
        }
        if let Some(snap) = prev_snapshot { restore_topology_snapshot(snap); }
        return (false, "Topología con modos no quedó activa; se restauró la configuración previa".into());
    }

    let mut fallback_paths = topo_paths;
    for p in &mut fallback_paths {
        p.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL { Numerator: 0, Denominator: 0 };
        p.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
        p.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
        p.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING(0);
    }
    let val3 = unsafe { SetDisplayConfig(Some(&fallback_paths), None, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES) };
    let rc3 = if val3 == 0 {
        unsafe { SetDisplayConfig(Some(&fallback_paths), None, SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES) }
    } else {
        val3
    };
    if rc3 == 0 {
        if verify_expected_targets_active(&expected_keys) {
            if chosen_paths.len() > 1 { let _ = ensure_primary_monitor(primary_spec); }
            persist_active_topology();
            return (true, "supplied_fallback".into());
        }
        if let Some(snap) = prev_snapshot { restore_topology_snapshot(snap); }
        return (false, "Topología de respaldo no quedó activa; se restauró la configuración previa".into());
    }
    if !verify_expected_targets_active(&expected_keys) {
        if let Some(snap) = prev_snapshot { restore_topology_snapshot(snap); }
    }
    (false, format!("SetDisplayConfig falló (rc1={rc1}, rc2={rc2}, rc3={rc3})"))
}
