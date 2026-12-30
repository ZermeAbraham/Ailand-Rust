//! Native Win32 DisplayConfig public API, profile capture/load/save, and post-EDID audio switching.

mod audio;
mod edid;
mod hdr;
mod oled;
mod topology;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use ailand_core::{
    parse_profiles_json, serialize_profiles_json, DisplayAudioProfile, DisplayMonitorInfo,
    ProfileMonitorSpec,
};
use ailand_storage::Storage;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, QDC_ONLY_ACTIVE_PATHS,
};

pub use audio::{list_audio_devices, set_default_audio_device};
pub(crate) use edid::{extract_hw_id, extract_port_instance};
use edid::{get_target_name, query_config};
pub use hdr::{set_monitor_hdr, toggle_monitor_hdr};
pub use oled::{is_oled_display_detected, is_oled_name};
use topology::{apply_display_topology, snapshot_active_topology};

const DISPLAY_MAX_RETRIES: usize = 2;
const DISPLAY_RETRY_DELAY_MS: u64 = 1000;
const EDID_SETTLE_DELAY_MS: u64 = 1500;
const AUDIO_MAX_RETRIES: usize = 4;
const AUDIO_RETRY_DELAY_MS: u64 = 1000;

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
        let (hdr_supported, hdr_enabled) = hdr::query_hdr_state(aid, tid);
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

pub fn apply_profile(profile: &DisplayAudioProfile) -> (bool, String) {
    let mut display_method = String::new();
    if !profile.monitors.is_empty() {
        // Capture pre-switch snapshot ONCE before retries so a failed intermediate attempt
        // never overwrites the known-good configuration.
        let prev_snapshot = snapshot_active_topology();
        let mut last_err = String::new();
        let mut ok = false;
        for attempt in 0..=DISPLAY_MAX_RETRIES {
            let (success, detail) =
                apply_display_topology(&profile.monitors, prev_snapshot.as_ref());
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
            return (false, format!("«{}»: pantalla OK, audio falló ({audio_err})", profile.name));
        }
    }
    (true, format!("Perfil «{}» aplicado", profile.name))
}
