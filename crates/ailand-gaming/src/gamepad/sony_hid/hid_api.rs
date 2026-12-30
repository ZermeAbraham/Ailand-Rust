//! Dynamic SetupAPI + `hid.dll` loader and Win32 HID FFI structs.

use std::ffi::c_void;

use windows::core::{s, w, GUID};
use windows::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

#[repr(C)]
#[derive(Default)]
pub(in crate::gamepad) struct SpDeviceInterfaceData {
    pub cb_size: u32,
    pub interface_class_guid: GUID,
    pub flags: u32,
    pub reserved: usize,
}

#[repr(C)]
#[derive(Default)]
pub(in crate::gamepad) struct HiddAttributes {
    pub size: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version_number: u16,
}

/// Win32 `HIDP_CAPS` = 32 `u16` fields (64 bytes exact).
/// `rest[2]` is `NumberInputValueCaps` (offset 48).
#[repr(C)]
#[derive(Default)]
pub(in crate::gamepad) struct HidpCaps {
    pub usage: u16,
    pub usage_page: u16,
    pub input_report_byte_length: u16,
    pub output_report_byte_length: u16,
    pub feature_report_byte_length: u16,
    pub reserved: [u16; 17],
    pub rest: [u16; 10],
}

const _: () = assert!(std::mem::size_of::<HidpCaps>() == 64);

/// Win32 `HIDP_VALUE_CAPS` (72 bytes exact).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(in crate::gamepad) struct HidpValueCaps {
    pub usage_page: u16,
    pub report_id: u8,
    pub is_alias: u8,
    pub bit_field: u16,
    pub link_collection: u16,
    pub link_usage: u16,
    pub link_usage_page: u16,
    pub is_range: u8,
    pub is_string_range: u8,
    pub is_designator_range: u8,
    pub is_absolute: u8,
    pub has_null: u8,
    pub reserved: u8,
    pub bit_size: u16,
    pub report_count: u16,
    pub reserved2: [u16; 5],
    pub units_exp: u32,
    pub units: u32,
    pub logical_min: i32,
    pub logical_max: i32,
    pub physical_min: i32,
    pub physical_max: i32,
    pub usage_min: u16,
    pub usage_max: u16,
    pub tail: [u16; 6],
}

const _: () = assert!(std::mem::size_of::<HidpValueCaps>() == 72);

pub(super) type SetupDiGetClassDevsWFn =
    unsafe extern "system" fn(*const GUID, windows::core::PCWSTR, *mut c_void, u32) -> HANDLE;
pub(super) type SetupDiEnumDeviceInterfacesFn =
    unsafe extern "system" fn(HANDLE, *const c_void, *const GUID, u32, *mut SpDeviceInterfaceData) -> i32;
pub(super) type SetupDiGetDeviceInterfaceDetailWFn =
    unsafe extern "system" fn(HANDLE, *const SpDeviceInterfaceData, *mut c_void, u32, *mut u32, *mut c_void) -> i32;
pub(super) type SetupDiDestroyDeviceInfoListFn = unsafe extern "system" fn(HANDLE) -> i32;

pub(super) type HidDGetHidGuidFn = unsafe extern "system" fn(*mut GUID);
pub(super) type HidDGetAttributesFn = unsafe extern "system" fn(HANDLE, *mut HiddAttributes) -> i32;
pub(super) type HidDGetPreparsedDataFn = unsafe extern "system" fn(HANDLE, *mut *mut c_void) -> i32;
pub(super) type HidDFreePreparsedDataFn = unsafe extern "system" fn(*mut c_void) -> i32;
pub(super) type HidPGetCapsFn = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
pub(super) type HidDGetFeatureFn = unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> i32;
pub(super) type HidDFlushQueueFn = unsafe extern "system" fn(HANDLE) -> i32;
pub(super) type HidDGetProductStringFn =
    unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> i32;
pub(super) type HidPGetUsagesFn = unsafe extern "system" fn(
    i32,
    u16,
    u16,
    *mut u16,
    *mut u32,
    *mut c_void,
    *mut u8,
    u32,
) -> i32;
pub(super) type HidPGetUsageValueFn = unsafe extern "system" fn(
    i32,
    u16,
    u16,
    u16,
    *mut u32,
    *mut c_void,
    *mut u8,
    u32,
) -> i32;
pub(super) type HidPGetValueCapsFn = unsafe extern "system" fn(
    i32,
    *mut HidpValueCaps,
    *mut u16,
    *mut c_void,
) -> i32;

pub(in crate::gamepad) struct HidApi {
    _setupapi: HMODULE,
    _hid: HMODULE,
    pub get_class_devs: SetupDiGetClassDevsWFn,
    pub enum_ifaces: SetupDiEnumDeviceInterfacesFn,
    pub get_detail: SetupDiGetDeviceInterfaceDetailWFn,
    pub destroy_list: SetupDiDestroyDeviceInfoListFn,
    pub get_hid_guid: HidDGetHidGuidFn,
    pub get_attrs: HidDGetAttributesFn,
    pub get_preparsed: HidDGetPreparsedDataFn,
    pub free_preparsed: HidDFreePreparsedDataFn,
    pub get_caps: HidPGetCapsFn,
    pub get_feature: HidDGetFeatureFn,
    #[allow(dead_code)]
    pub flush_queue: HidDFlushQueueFn,
    pub get_product_string: HidDGetProductStringFn,
    pub get_usages: HidPGetUsagesFn,
    pub get_usage_value: HidPGetUsageValueFn,
    pub get_value_caps: HidPGetValueCapsFn,
}

impl HidApi {
    pub(in crate::gamepad) fn try_load() -> Option<Self> {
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
                flush_queue: load_fn!(hid, "HidD_FlushQueue", HidDFlushQueueFn),
                get_product_string: load_fn!(hid, "HidD_GetProductString", HidDGetProductStringFn),
                get_usages: load_fn!(hid, "HidP_GetUsages", HidPGetUsagesFn),
                get_usage_value: load_fn!(hid, "HidP_GetUsageValue", HidPGetUsageValueFn),
                get_value_caps: load_fn!(hid, "HidP_GetValueCaps", HidPGetValueCapsFn),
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
