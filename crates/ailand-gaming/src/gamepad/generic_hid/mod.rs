//! Generic HID gamepad backend (`hid.dll` + `setupapi.dll`) for non-Sony, non-XInput pads.
//! Loaded lazily ONLY when `raw_devices::has_any_hid_gamepad_raw()` is true.

mod device;

use std::ptr;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::System::Threading::CreateEventW;

use super::parser::UnifiedGamepadInput;
use super::sony_hid::hid_api::{HidApi, HiddAttributes, HidpCaps, SpDeviceInterfaceData};
use super::ControllerSnapshot;
use device::{read_axis_ranges, GenericHidDevice};

const SONY_VID: u16 = 0x054C;
const DIGCF_PRESENT: u32 = 0x02;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;

pub(super) struct GenericHidBackend {
    api: HidApi,
    devices: Vec<GenericHidDevice>,
}

impl Drop for GenericHidBackend {
    fn drop(&mut self) {
        for d in &mut self.devices {
            d.close(&self.api);
        }
    }
}

impl GenericHidBackend {
    pub(super) fn try_load() -> Option<Self> {
        let api = HidApi::try_load()?;
        let mut backend = Self { api, devices: Vec::new() };
        backend.rescan();
        Some(backend)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    pub(super) fn rescan(&mut self) {
        let api = &self.api;
        self.devices.retain_mut(|d| {
            let alive = d.is_alive(api);
            if !alive {
                d.close(api);
            }
            alive
        });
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
                if low.contains("ig_") || self.devices.iter().any(|d| d.path_low == low) {
                    continue;
                }
                let mut wide_path = path_u16;
                wide_path.push(0);
                let Ok(h_dev) = CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    GENERIC_READ.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                ) else {
                    continue;
                };
                let mut attrs = HiddAttributes { size: std::mem::size_of::<HiddAttributes>() as u32, ..Default::default() };
                if (self.api.get_attrs)(h_dev, &mut attrs) == 0 || attrs.vendor_id == SONY_VID {
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let mut preparsed = ptr::null_mut();
                if (self.api.get_preparsed)(h_dev, &mut preparsed) == 0 || preparsed.is_null() {
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let mut caps = HidpCaps::default();
                let st = (self.api.get_caps)(preparsed, &mut caps);
                if st < 0 || caps.usage_page != 0x01 || (caps.usage != 0x04 && caps.usage != 0x05) {
                    let _ = (self.api.free_preparsed)(preparsed);
                    let _ = CloseHandle(h_dev);
                    continue;
                }
                let (x_range, y_range, hat_min) =
                    read_axis_ranges(&self.api, preparsed, caps.rest[2]);
                let mut prod_buf = [0u16; 64];
                let name = if (self.api.get_product_string)(h_dev, prod_buf.as_mut_ptr().cast(), (prod_buf.len() * 2) as u32) != 0 {
                    let l = prod_buf.iter().position(|&c| c == 0).unwrap_or(prod_buf.len());
                    let s = String::from_utf16_lossy(&prod_buf[..l]).trim().to_string();
                    if s.is_empty() { format!("Mando HID {:04X}:{:04X}", attrs.vendor_id, attrs.product_id) } else { s }
                } else {
                    format!("Mando HID {:04X}:{:04X}", attrs.vendor_id, attrs.product_id)
                };
                let Ok(read_event) = CreateEventW(None, true, false, None) else {
                    let _ = (self.api.free_preparsed)(preparsed);
                    let _ = CloseHandle(h_dev);
                    continue;
                };
                let is_bt = low.contains("{00001124-") || low.contains("bthenum");
                let buf_len = (caps.input_report_byte_length as usize).max(16);
                self.devices.push(GenericHidDevice {
                    path_low: low,
                    name,
                    is_bt,
                    handle: h_dev,
                    preparsed,
                    x_range,
                    y_range,
                    hat_min,
                    read_event,
                    read_ov: Box::new(OVERLAPPED::default()),
                    read_buf: vec![0u8; buf_len].into_boxed_slice(),
                    read_pending: false,
                    sync_ready_bytes: 0,
                    disconnected: false,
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
        let mut any_disc = false;
        for d in &mut self.devices {
            if let Some(inp) = d.poll_input(&self.api) {
                merged = Some(match merged {
                    Some(prev) => prev.merge(inp),
                    None => inp,
                });
            }
            if d.disconnected { any_disc = true; }
        }
        (merged, any_disc)
    }

    pub(super) fn prune_disconnected(&mut self) {
        let api = &self.api;
        self.devices.retain_mut(|d| {
            if d.disconnected {
                d.close(api);
                false
            } else {
                true
            }
        });
    }

    pub(super) fn device_snapshots(&self) -> Vec<ControllerSnapshot> {
        self.devices.iter().filter(|d| !d.disconnected)
            .map(|d| ControllerSnapshot {
                key: format!("hid:{}", d.path_low),
                name: d.name.clone(),
                transport: if d.is_bt { "Bluetooth HID" } else { "USB HID" },
                battery_percent: None,
                battery_charging: false,
            })
            .collect()
    }

    pub(super) fn summary(&self) -> Option<String> {
        self.devices.first().map(|d| d.name.clone())
    }
}
