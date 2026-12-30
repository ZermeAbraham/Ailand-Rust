//! Dynamic Sony HID backend (DualSense / DualShock 4 via SetupAPI + `hid.dll`, overlapped).

mod device;
pub(super) mod hid_api;

use std::ptr;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::System::Threading::CreateEventW;

use super::parser::UnifiedGamepadInput;
use super::ControllerSnapshot;
use device::SonyHidDevice;
pub(super) use device::write_sony_rumble;
use hid_api::{HidApi, HiddAttributes, HidpCaps, SpDeviceInterfaceData};

const SONY_VID: u16 = 0x054C;
const DIGCF_PRESENT: u32 = 0x02;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;

fn sony_pid_info(pid: u16) -> Option<(&'static str, bool)> {
    match pid {
        0x0CE6 => Some(("DualSense", true)),
        0x0DF2 => Some(("DualSense Edge", true)),
        0x05C4 | 0x09CC => Some(("DualShock 4", false)),
        _ => None,
    }
}

pub(super) struct SonyHidBackend {
    api: HidApi,
    pub(super) devices: Vec<SonyHidDevice>,
}

impl SonyHidBackend {
    pub(super) fn try_load() -> Option<Self> {
        let api = HidApi::try_load()?;
        let mut backend = Self { api, devices: Vec::new() };
        backend.rescan();
        Some(backend)
    }

    pub(super) fn rescan(&mut self) {
        self.devices.retain_mut(|d| d.is_alive(&self.api));
        unsafe {
            let mut guid = GUID::default();
            (self.api.get_hid_guid)(&mut guid);
            let h_info = (self.api.get_class_devs)(
                &guid,
                PCWSTR::null(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            );
            if h_info == INVALID_HANDLE_VALUE || h_info.0.is_null() {
                return;
            }
            let mut idx = 0u32;
            let mut iface = SpDeviceInterfaceData {
                cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
                ..Default::default()
            };
            while (self.api.enum_ifaces)(h_info, ptr::null(), &guid, idx, &mut iface) != 0 {
                idx += 1;
                let mut req = 0u32;
                let _ = (self.api.get_detail)(h_info, &iface, ptr::null_mut(), 0, &mut req, ptr::null_mut());
                if req <= 4 { continue; }
                let mut buf = vec![0u8; req as usize];
                let cb_detail: u32 = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
                buf[0..4].copy_from_slice(&cb_detail.to_le_bytes());
                if (self.api.get_detail)(h_info, &iface, buf.as_mut_ptr().cast(), req, ptr::null_mut(), ptr::null_mut()) == 0 {
                    continue;
                }
                let path_u16: Vec<u16> = buf[4..].as_chunks::<2>().0.iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&w| w != 0)
                    .collect();
                let low = String::from_utf16_lossy(&path_u16).to_ascii_lowercase();
                if !low.contains("054c")
                    || (!low.contains("0ce6") && !low.contains("0df2") && !low.contains("05c4") && !low.contains("09cc"))
                    || self.devices.iter().any(|d| d.path_low == low)
                {
                    continue;
                }
                let mut wide_path = path_u16;
                wide_path.push(0);
                let (h_dev, can_write) = match CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                ) {
                    Ok(h) => (h, true),
                    Err(_) => match CreateFileW(
                        PCWSTR(wide_path.as_ptr()),
                        GENERIC_READ.0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAG_OVERLAPPED,
                        None,
                    ) {
                        Ok(h) => (h, false),
                        Err(_) => continue,
                    },
                };
                let mut attrs = HiddAttributes { size: std::mem::size_of::<HiddAttributes>() as u32, ..Default::default() };
                if (self.api.get_attrs)(h_dev, &mut attrs) == 0 || attrs.vendor_id != SONY_VID {
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let Some((name, is_dualsense)) = sony_pid_info(attrs.product_id) else {
                    let _ = CloseHandle(h_dev);
                    continue;
                };
                let mut preparsed = ptr::null_mut();
                if (self.api.get_preparsed)(h_dev, &mut preparsed) == 0 {
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let mut caps = HidpCaps::default();
                let st = (self.api.get_caps)(preparsed, &mut caps);
                let _ = (self.api.free_preparsed)(preparsed);
                if st < 0 || caps.usage_page != 0x01 || caps.usage != 0x05 {
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let is_bt = caps.input_report_byte_length > 64 || low.contains("{00001124-") || low.contains("bthenum");
                if is_bt {
                    // Exact feature report lengths for DualSense (0x05 -> 41B) and DS4 (0x02 -> 37B).
                    let exact_len = if is_dualsense { 41usize } else { 37usize };
                    let mut feat = vec![0u8; exact_len];
                    feat[0] = if is_dualsense { 0x05 } else { 0x02 };
                    let mut ok = (self.api.get_feature)(h_dev, feat.as_mut_ptr().cast(), exact_len as u32);
                    if ok == 0 && GetLastError().0 == 1784 && (caps.feature_report_byte_length as usize) > exact_len {
                        let fb_len = caps.feature_report_byte_length as usize;
                        feat.resize(fb_len, 0);
                        feat[0] = if is_dualsense { 0x05 } else { 0x02 };
                        ok = (self.api.get_feature)(h_dev, feat.as_mut_ptr().cast(), fb_len as u32);
                    }
                    if ok == 0 {
                        let err = GetLastError().0;
                        // Filter disconnected Bluetooth ghost PDOs (1167=NOT_CONNECTED, 31=GEN_FAILURE, 121=SEM_TIMEOUT).
                        if matches!(err, 1167 | 31 | 121) {
                            let _ = CloseHandle(h_dev);
                            continue;
                        }
                    }
                }
                let Ok(read_event) = CreateEventW(None, true, false, None) else {
                    let _ = CloseHandle(h_dev);
                    continue;
                };
                let buf_len = (caps.input_report_byte_length as usize).max(64);
                self.devices.push(SonyHidDevice {
                    path_low: low,
                    handle: h_dev,
                    name,
                    is_dualsense,
                    is_bt,
                    can_write,
                    output_len: caps.output_report_byte_length as usize,
                    read_event,
                    read_ov: Box::new(OVERLAPPED::default()),
                    read_buf: vec![0u8; buf_len].into_boxed_slice(),
                    read_pending: false,
                    sync_ready_bytes: 0,
                    disconnected: false,
                    battery_percent: None,
                    battery_charging: false,
                    last_err_code: 0,
                    last_report_id: 0,
                    last_input: None,
                });
                if let Some(inserted) = self.devices.last_mut() {
                    inserted.arm_read();
                }
            }
            let _ = (self.api.destroy_list)(h_info);
        }
    }

    pub(super) fn poll_all_no_drop(&mut self) -> (Option<UnifiedGamepadInput>, bool) {
        let mut merged: Option<UnifiedGamepadInput> = None;
        let mut any_disconnected = false;
        for d in &mut self.devices {
            if let Some(inp) = d.poll_input(&self.api) {
                merged = Some(match merged {
                    Some(prev) => prev.merge(inp),
                    None => inp,
                });
            }
            if d.disconnected { any_disconnected = true; }
        }
        (merged, any_disconnected)
    }

    pub(super) fn prune_disconnected(&mut self) {
        self.devices.retain(|d| !d.disconnected);
    }

    pub(super) fn writable_targets(&self) -> Vec<(isize, bool, bool, usize)> {
        self.devices.iter().filter(|d| !d.disconnected && d.can_write)
            .map(|d| (d.handle.0 as isize, d.is_dualsense, d.is_bt, d.output_len))
            .collect()
    }

    pub(super) fn device_snapshots(&self) -> Vec<ControllerSnapshot> {
        self.devices.iter().filter(|d| !d.disconnected)
            .map(|d| ControllerSnapshot {
                key: format!("sony:{}", d.path_low),
                name: d.name.to_string(),
                transport: if d.is_bt { "Bluetooth" } else { "USB" },
                battery_percent: d.battery_percent,
                battery_charging: d.battery_charging,
            })
            .collect()
    }

    pub(super) fn summary(&self) -> Option<String> {
        self.devices.first().map(|d| format!("{} ({})", d.name, if d.is_bt { "BT" } else { "USB" }))
    }

    pub(super) fn debug_lines(&self) -> Vec<String> {
        self.devices.iter().map(|d| {
            format!(
                "name={} bt={} rw={} out_len={} disc={} err={} rep=0x{:02X} bat={:?} chg={} dir={:?} ps={:?}",
                d.name, d.is_bt, d.can_write, d.output_len, d.disconnected, d.last_err_code, d.last_report_id,
                d.battery_percent, d.battery_charging,
                d.last_input.map(|i| i.dir),
                d.last_input.map(|i| i.guide_pressed)
            )
        }).collect()
    }
}
