//! Dynamic Sony HID backend (DualSense / DualShock 4 via SetupAPI + `hid.dll`, overlapped non-blocking).

use std::ffi::c_void;
use std::ptr;

use windows::core::{s, w, GUID, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, FreeLibrary, GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, GENERIC_READ,
    GENERIC_WRITE, HANDLE, HMODULE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use super::parser::{
    build_dualsense_rumble_report, build_dualshock4_rumble_report, parse_dualsense_report,
    parse_dualshock4_report, UnifiedGamepadInput,
};
use super::ControllerSnapshot;

const SONY_VID: u16 = 0x054C;
const DIGCF_PRESENT: u32 = 0x02;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;
const MAX_DRAIN_PACKETS: usize = 8;

fn sony_pid_info(pid: u16) -> Option<(&'static str, bool)> {
    match pid {
        0x0CE6 => Some(("DualSense", true)),
        0x0DF2 => Some(("DualSense Edge", true)),
        0x05C4 | 0x09CC => Some(("DualShock 4", false)),
        _ => None,
    }
}

#[repr(C)]
#[derive(Default)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: GUID,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
#[derive(Default)]
struct HiddAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

/// Win32 `HIDP_CAPS` = 32 `u16` fields (64 bytes exact).
#[repr(C)]
#[derive(Default)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_byte_length: u16,
    output_report_byte_length: u16,
    feature_report_byte_length: u16,
    reserved: [u16; 17],
    rest: [u16; 10],
}

const _: () = assert!(std::mem::size_of::<HidpCaps>() == 64);

type SetupDiGetClassDevsWFn =
    unsafe extern "system" fn(*const GUID, PCWSTR, *mut c_void, u32) -> HANDLE;
type SetupDiEnumDeviceInterfacesFn =
    unsafe extern "system" fn(HANDLE, *const c_void, *const GUID, u32, *mut SpDeviceInterfaceData) -> i32;
type SetupDiGetDeviceInterfaceDetailWFn =
    unsafe extern "system" fn(HANDLE, *const SpDeviceInterfaceData, *mut c_void, u32, *mut u32, *mut c_void) -> i32;
type SetupDiDestroyDeviceInfoListFn = unsafe extern "system" fn(HANDLE) -> i32;

type HidDGetHidGuidFn = unsafe extern "system" fn(*mut GUID);
type HidDGetAttributesFn = unsafe extern "system" fn(HANDLE, *mut HiddAttributes) -> i32;
type HidDGetPreparsedDataFn = unsafe extern "system" fn(HANDLE, *mut *mut c_void) -> i32;
type HidDFreePreparsedDataFn = unsafe extern "system" fn(*mut c_void) -> i32;
type HidPGetCapsFn = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
type HidDGetFeatureFn = unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> i32;

struct HidApi {
    _setupapi: HMODULE,
    _hid: HMODULE,
    get_class_devs: SetupDiGetClassDevsWFn,
    enum_ifaces: SetupDiEnumDeviceInterfacesFn,
    get_detail: SetupDiGetDeviceInterfaceDetailWFn,
    destroy_list: SetupDiDestroyDeviceInfoListFn,
    get_hid_guid: HidDGetHidGuidFn,
    get_attrs: HidDGetAttributesFn,
    get_preparsed: HidDGetPreparsedDataFn,
    free_preparsed: HidDFreePreparsedDataFn,
    get_caps: HidPGetCapsFn,
    get_feature: HidDGetFeatureFn,
}

impl HidApi {
    fn try_load() -> Option<Self> {
        unsafe {
            let setupapi = LoadLibraryW(w!("setupapi.dll")).ok()?;
            let hid = match LoadLibraryW(w!("hid.dll")) {
                Ok(h) => h,
                Err(_) => {
                    let _ = FreeLibrary(setupapi);
                    return None;
                }
            };
            macro_rules! load_fn {
                ($lib:expr, $name:literal, $ty:ty) => {
                    match GetProcAddress($lib, s!($name)) {
                        Some(p) => {
                            std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
                        }
                        None => {
                            let _ = FreeLibrary(hid);
                            let _ = FreeLibrary(setupapi);
                            return None;
                        }
                    }
                };
            }
            Some(Self {
                _setupapi: setupapi,
                _hid: hid,
                get_class_devs: load_fn!(setupapi, "SetupDiGetClassDevsW", SetupDiGetClassDevsWFn),
                enum_ifaces: load_fn!(setupapi, "SetupDiEnumDeviceInterfaces", SetupDiEnumDeviceInterfacesFn),
                get_detail: load_fn!(setupapi, "SetupDiGetDeviceInterfaceDetailW", SetupDiGetDeviceInterfaceDetailWFn),
                destroy_list: load_fn!(setupapi, "SetupDiDestroyDeviceInfoList", SetupDiDestroyDeviceInfoListFn),
                get_hid_guid: load_fn!(hid, "HidD_GetHidGuid", HidDGetHidGuidFn),
                get_attrs: load_fn!(hid, "HidD_GetAttributes", HidDGetAttributesFn),
                get_preparsed: load_fn!(hid, "HidD_GetPreparsedData", HidDGetPreparsedDataFn),
                free_preparsed: load_fn!(hid, "HidD_FreePreparsedData", HidDFreePreparsedDataFn),
                get_caps: load_fn!(hid, "HidP_GetCaps", HidPGetCapsFn),
                get_feature: load_fn!(hid, "HidD_GetFeature", HidDGetFeatureFn),
            })
        }
    }
}

impl Drop for HidApi {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self._hid);
            let _ = FreeLibrary(self._setupapi);
        }
    }
}

pub(super) struct SonyHidDevice {
    pub(super) path_low: String,
    pub(super) handle: HANDLE,
    pub(super) name: &'static str,
    pub(super) is_dualsense: bool,
    pub(super) is_bt: bool,
    pub(super) can_write: bool,
    read_event: HANDLE,
    read_ov: OVERLAPPED,
    read_buf: Vec<u8>,
    read_pending: bool,
    pub(super) disconnected: bool,
    pub(super) battery_percent: Option<u8>,
    pub(super) battery_charging: bool,
    last_input: Option<UnifiedGamepadInput>,
}

unsafe impl Send for SonyHidDevice {}

impl SonyHidDevice {
    fn parse_slice(&self, slice: &[u8]) -> Option<UnifiedGamepadInput> {
        if self.is_dualsense {
            parse_dualsense_report(slice, self.is_bt)
        } else {
            parse_dualshock4_report(slice, self.is_bt)
        }
    }

    fn arm_read(&mut self) {
        if self.disconnected {
            return;
        }
        unsafe {
            let _ = ResetEvent(self.read_event);
        }
        self.read_ov = OVERLAPPED {
            hEvent: self.read_event,
            ..Default::default()
        };
        let mut n_read = 0u32;
        let res = unsafe {
            ReadFile(
                self.handle,
                Some(&mut self.read_buf),
                Some(&mut n_read),
                Some(&mut self.read_ov),
            )
        };
        if res.is_ok() {
            // Completed synchronously; process right away on next poll check.
            self.read_pending = true;
        } else if unsafe { GetLastError() } == ERROR_IO_PENDING {
            self.read_pending = true;
        } else {
            self.read_pending = false;
            self.disconnected = true;
        }
    }

    fn poll_input(&mut self) -> Option<UnifiedGamepadInput> {
        if self.disconnected {
            return None;
        }
        for _ in 0..MAX_DRAIN_PACKETS {
            if !self.read_pending {
                self.arm_read();
                if !self.read_pending {
                    break;
                }
            }
            if unsafe { WaitForSingleObject(self.read_event, 0) } != WAIT_OBJECT_0 {
                break;
            }
            let mut n_read = 0u32;
            let ok = unsafe { GetOverlappedResult(self.handle, &self.read_ov, &mut n_read, false) };
            if ok.is_err() {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_INCOMPLETE {
                    // Spurious wakeup or still completing — keep read armed.
                    break;
                }
                self.read_pending = false;
                self.disconnected = true;
                return None;
            }
            self.read_pending = false;
            if n_read == 0 {
                self.disconnected = true;
                return None;
            }
            let slice = &self.read_buf[..(n_read as usize).min(self.read_buf.len())];
            if let Some(parsed) = self.parse_slice(slice) {
                if parsed.battery_percent.is_some() {
                    self.battery_percent = parsed.battery_percent;
                    self.battery_charging = parsed.battery_charging;
                }
                self.last_input = Some(parsed);
            }
            self.arm_read();
        }
        self.last_input
    }

    fn is_alive(&mut self, api: &HidApi) -> bool {
        if self.disconnected {
            return false;
        }
        let mut attrs = HiddAttributes {
            size: std::mem::size_of::<HiddAttributes>() as u32,
            ..Default::default()
        };
        if unsafe { (api.get_attrs)(self.handle, &mut attrs) } == 0 {
            self.disconnected = true;
            return false;
        }
        true
    }
}

impl Drop for SonyHidDevice {
    fn drop(&mut self) {
        unsafe {
            if self.read_pending {
                let _ = CancelIoEx(self.handle, Some(&self.read_ov));
                let _ = WaitForSingleObject(self.read_event, 80);
                self.read_pending = false;
            }
            if !self.handle.is_invalid() {
                let _ = CloseHandle(self.handle);
            }
            if !self.read_event.is_invalid() {
                let _ = CloseHandle(self.read_event);
            }
        }
    }
}

pub(super) fn write_sony_rumble(
    handle_raw: isize,
    is_dualsense: bool,
    is_bt: bool,
    left: f32,
    right: f32,
) {
    if handle_raw == 0 {
        return;
    }
    let buf = if is_dualsense {
        build_dualsense_rumble_report(left, right, is_bt)
    } else {
        build_dualshock4_rumble_report(left, right, is_bt)
    };
    let h = HANDLE(handle_raw as *mut c_void);
    unsafe {
        if let Ok(ev) = CreateEventW(None, true, false, None) {
            let mut ov = OVERLAPPED {
                hEvent: ev,
                ..Default::default()
            };
            let mut written = 0u32;
            let res = WriteFile(h, Some(&buf), Some(&mut written), Some(&mut ov));
            if res.is_err() && GetLastError() == ERROR_IO_PENDING {
                let _ = WaitForSingleObject(ev, 40);
            }
            let _ = CloseHandle(ev);
        }
    }
}

pub(super) struct SonyHidBackend {
    api: HidApi,
    pub(super) devices: Vec<SonyHidDevice>,
}

impl SonyHidBackend {
    pub(super) fn try_load() -> Option<Self> {
        let api = HidApi::try_load()?;
        let mut backend = Self {
            api,
            devices: Vec::new(),
        };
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
                let _ = (self.api.get_detail)(
                    h_info,
                    &iface,
                    ptr::null_mut(),
                    0,
                    &mut req,
                    ptr::null_mut(),
                );
                if req <= 4 {
                    continue;
                }
                let mut buf = vec![0u8; req as usize];
                let cb_detail: u32 = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
                buf[0..4].copy_from_slice(&cb_detail.to_le_bytes());
                if (self.api.get_detail)(
                    h_info,
                    &iface,
                    buf.as_mut_ptr().cast(),
                    req,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ) == 0
                {
                    continue;
                }
                let path_u16: Vec<u16> = buf[4..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&w| w != 0)
                    .collect();
                let path_str = String::from_utf16_lossy(&path_u16);
                let low = path_str.to_ascii_lowercase();
                if !low.contains("054c")
                    || (!low.contains("0ce6")
                        && !low.contains("0df2")
                        && !low.contains("05c4")
                        && !low.contains("09cc"))
                {
                    continue;
                }
                if self.devices.iter().any(|d| d.path_low == low) {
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
                let mut attrs = HiddAttributes {
                    size: std::mem::size_of::<HiddAttributes>() as u32,
                    ..Default::default()
                };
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
                let is_bt = caps.input_report_byte_length > 64
                    || low.contains("{00001124-")
                    || low.contains("bthenum");
                if is_bt {
                    let feat_len = (caps.feature_report_byte_length as usize)
                        .max(if is_dualsense { 41 } else { 37 });
                    let mut feat = vec![0u8; feat_len];
                    feat[0] = if is_dualsense { 0x05 } else { 0x02 };
                    let _ =
                        (self.api.get_feature)(h_dev, feat.as_mut_ptr().cast(), feat_len as u32);
                }
                let Ok(read_event) = CreateEventW(None, true, false, None) else {
                    let _ = CloseHandle(h_dev);
                    continue;
                };
                let mut dev = SonyHidDevice {
                    path_low: low,
                    handle: h_dev,
                    name,
                    is_dualsense,
                    is_bt,
                    can_write,
                    read_event,
                    read_ov: OVERLAPPED::default(),
                    read_buf: vec![0u8; (caps.input_report_byte_length as usize).max(64)],
                    read_pending: false,
                    disconnected: false,
                    battery_percent: None,
                    battery_charging: false,
                    last_input: None,
                };
                dev.arm_read();
                self.devices.push(dev);
            }
            let _ = (self.api.destroy_list)(h_info);
        }
    }

    pub(super) fn poll_all(&mut self) -> Option<UnifiedGamepadInput> {
        let mut merged: Option<UnifiedGamepadInput> = None;
        for d in &mut self.devices {
            if let Some(inp) = d.poll_input() {
                merged = Some(match merged {
                    Some(prev) => prev.merge(inp),
                    None => inp,
                });
            }
        }
        self.devices.retain(|d| !d.disconnected);
        merged
    }

    pub(super) fn writable_targets(&self) -> Vec<(isize, bool, bool)> {
        self.devices
            .iter()
            .filter(|d| !d.disconnected && d.can_write)
            .map(|d| (d.handle.0 as isize, d.is_dualsense, d.is_bt))
            .collect()
    }

    pub(super) fn device_snapshots(&self) -> Vec<ControllerSnapshot> {
        self.devices
            .iter()
            .filter(|d| !d.disconnected)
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
        self.devices
            .first()
            .map(|d| format!("{} ({})", d.name, if d.is_bt { "BT" } else { "USB" }))
    }
}
