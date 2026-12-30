//! Zero-DLL RawInput discovery (`user32.dll`) to skip `setupapi.dll`/`hid.dll` when idle
//! and map XInput slots to friendly controller names by VID/PID.

use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICEINFO,
    RIDI_DEVICENAME, RID_DEVICE_INFO, RIM_TYPEHID,
};

fn parse_vid_pid(path_low: &str) -> Option<(u16, u16)> {
    let v_idx = path_low.find("vid_")?;
    let p_idx = path_low.find("pid_")?;
    let vid = u16::from_str_radix(path_low.get(v_idx + 4..v_idx + 8)?, 16).ok()?;
    let pid = u16::from_str_radix(path_low.get(p_idx + 4..p_idx + 8)?, 16).ok()?;
    Some((vid, pid))
}

fn friendly_name_from_vid_pid(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        (0x045E, 0x028E | 0x028F | 0x0719) => Some("Xbox 360"),
        (0x045E, 0x02D1 | 0x02DD | 0x02E0 | 0x02EA | 0x02FD) => Some("Xbox One"),
        (0x045E, 0x0B00 | 0x0B05 | 0x0B22) => Some("Xbox Elite"),
        (0x045E, 0x0B12 | 0x0B13 | 0x0B20) => Some("Xbox Series"),
        (0x045E, _) => Some("Xbox"),
        (0x054C, 0x0CE6) => Some("DualSense"),
        (0x054C, 0x0DF2) => Some("DualSense Edge"),
        (0x054C, 0x05C4 | 0x09CC) => Some("DualShock 4"),
        (0x057E, 0x2009) => Some("Switch Pro"),
        (0x2DC8, _) => Some("8BitDo"),
        (0x046D, _) => Some("Logitech"),
        (0x20D6, _) => Some("PowerA"),
        (0x0E6F, _) => Some("PDP"),
        (0x1532, _) => Some("Razer"),
        _ => None,
    }
}

fn list_raw_devices() -> Vec<RAWINPUTDEVICELIST> {
    unsafe {
        let mut count = 0u32;
        let sz = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
        if GetRawInputDeviceList(None, &mut count, sz) == u32::MAX || count == 0 {
            return Vec::new();
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let written = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, sz);
        if written == u32::MAX {
            return Vec::new();
        }
        list.truncate(written as usize);
        list
    }
}

fn is_gamepad_hid(dev: &RAWINPUTDEVICELIST) -> bool {
    if dev.dwType != RIM_TYPEHID {
        return false;
    }
    unsafe {
        let mut info = RID_DEVICE_INFO {
            cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32,
            ..Default::default()
        };
        let mut sz = info.cbSize;
        let ret = GetRawInputDeviceInfoW(
            Some(dev.hDevice),
            RIDI_DEVICEINFO,
            Some((&mut info as *mut RID_DEVICE_INFO).cast()),
            &mut sz,
        );
        if ret == u32::MAX || ret == 0 {
            return false;
        }
        let hid = info.Anonymous.hid;
        hid.usUsagePage == 0x01 && (hid.usUsage == 0x04 || hid.usUsage == 0x05)
    }
}

fn raw_device_path_low(dev: &RAWINPUTDEVICELIST) -> Option<String> {
    unsafe {
        let mut chars = 0u32;
        let r0 = GetRawInputDeviceInfoW(Some(dev.hDevice), RIDI_DEVICENAME, None, &mut chars);
        if r0 == u32::MAX || chars == 0 || chars > 1024 {
            return None;
        }
        let mut buf = vec![0u16; chars as usize];
        let r1 = GetRawInputDeviceInfoW(
            Some(dev.hDevice),
            RIDI_DEVICENAME,
            Some(buf.as_mut_ptr().cast()),
            &mut chars,
        );
        if r1 == u32::MAX || r1 == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]).to_ascii_lowercase())
    }
}

/// Returns `true` if ANY non-XInput HID gamepad/joystick is present right now.
/// Uses ONLY `user32.dll` (`GetRawInputDeviceList`) — 0 MB extra DLL footprint!
pub(super) fn has_any_hid_gamepad_raw() -> bool {
    for dev in list_raw_devices() {
        if !is_gamepad_hid(&dev) {
            continue;
        }
        if let Some(low) = raw_device_path_low(&dev) {
            if !low.contains("ig_") {
                return true;
            }
        }
    }
    false
}

fn parse_ig_index(path_low: &str) -> Option<u32> {
    let idx = path_low.find("ig_")?;
    let digits: String = path_low[idx + 3..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// Resolves friendly names for all active XInput slots in ONE RawInput enumeration.
/// Keeps unknown VID/PID `IG_` entries so indices never shift.
pub(super) fn friendly_xinput_names(active_slots: &[u32]) -> Vec<(u32, String)> {
    if active_slots.is_empty() {
        return Vec::new();
    }
    let mut seen_paths = std::collections::HashSet::new();
    let mut ig_devices: Vec<(Option<u32>, Option<&'static str>)> = Vec::new();
    for dev in list_raw_devices() {
        if !is_gamepad_hid(&dev) {
            continue;
        }
        let Some(low) = raw_device_path_low(&dev) else { continue };
        if !low.contains("ig_") || !seen_paths.insert(low.clone()) {
            continue;
        }
        let ig_idx = parse_ig_index(&low);
        let name = parse_vid_pid(&low).and_then(|(v, p)| friendly_name_from_vid_pid(v, p));
        ig_devices.push((ig_idx, name));
    }

    let distinct_ig = {
        let mut s = std::collections::HashSet::new();
        ig_devices.iter().all(|(idx, _)| idx.is_some_and(|i| s.insert(i)))
            && ig_devices.len() > 1
    };
    let multi = active_slots.len() > 1;
    let mut out = Vec::with_capacity(active_slots.len());
    for (ord, &slot) in active_slots.iter().enumerate() {
        let matched = if distinct_ig {
            ig_devices.iter().find(|(idx, _)| *idx == Some(slot)).and_then(|(_, n)| *n)
        } else if active_slots.len() == 1 && ig_devices.len() == 1 {
            ig_devices[0].1
        } else {
            ig_devices.get(ord).and_then(|(_, n)| *n)
        };
        let label = match matched {
            Some(name) if multi => format!("{name} #{}", slot + 1),
            Some(name) => name.to_string(),
            None => format!("Mando XInput {}", slot + 1),
        };
        out.push((slot, label));
    }
    out
}
