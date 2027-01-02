//! Heap-pinned overlapped Sony HID device handle and rumble writer.

use std::collections::HashSet;
use std::ffi::c_void;

use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED,
    HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{ResetEvent, WaitForSingleObject};

use super::super::parser::{
    build_dualsense_rumble_report, build_dualshock4_rumble_report, parse_dualsense_report,
    parse_dualshock4_report, UnifiedGamepadInput,
};
use super::hid_api::{HidApi, HiddAttributes};

pub(in crate::gamepad) struct SonyHidDevice {
    pub path_low: String,
    pub handle: HANDLE,
    pub name: &'static str,
    pub is_dualsense: bool,
    pub is_bt: bool,
    pub can_write: bool,
    pub output_len: usize,
    pub feature_report_len: usize,
    pub read_event: HANDLE,
    pub read_ov: Box<OVERLAPPED>,
    pub read_buf: Box<[u8]>,
    pub read_pending: bool,
    pub sync_ready_bytes: usize,
    pub disconnected: bool,
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
    pub last_err_code: u32,
    pub last_report_id: u8,
    pub last_input: Option<UnifiedGamepadInput>,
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

    fn record_report(&mut self, n: usize) {
        let len = n.min(self.read_buf.len());
        if len == 0 {
            return;
        }
        self.last_report_id = self.read_buf[0];
        if let Some(parsed) = self.parse_slice(&self.read_buf[..len]) {
            if parsed.battery_percent.is_some() {
                self.battery_percent = parsed.battery_percent;
                self.battery_charging = parsed.battery_charging;
            }
            self.last_input = Some(parsed);
        }
    }

    pub fn cancel_pending_io(&self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CancelIoEx(self.handle, None);
            }
        }
    }

    pub fn arm_read(&mut self) {
        if self.disconnected {
            return;
        }
        self.sync_ready_bytes = 0;
        unsafe { let _ = ResetEvent(self.read_event); }
        *self.read_ov = OVERLAPPED { hEvent: self.read_event, ..Default::default() };
        let mut n_read = 0u32;
        let ov_ptr: *mut OVERLAPPED = &mut *self.read_ov;
        let res = unsafe { ReadFile(self.handle, Some(&mut *self.read_buf), Some(&mut n_read), Some(ov_ptr)) };
        if res.is_ok() {
            self.sync_ready_bytes = n_read as usize;
            self.read_pending = false;
            self.last_err_code = 0;
        } else {
            let err = unsafe { GetLastError() };
            self.last_err_code = err.0;
            if err == ERROR_IO_PENDING {
                self.read_pending = true;
            } else {
                self.read_pending = false;
                self.disconnected = true;
            }
        }
    }

    pub(super) fn poll_input(&mut self, _api: &HidApi) -> Option<UnifiedGamepadInput> {
        if self.disconnected {
            return None;
        }
        let mut combined: Option<UnifiedGamepadInput> = None;
        for _ in 0..16 {
            let n_read = if self.sync_ready_bytes > 0 {
                let n = self.sync_ready_bytes;
                self.sync_ready_bytes = 0;
                self.read_pending = false;
                n
            } else if !self.read_pending {
                self.arm_read();
                if self.sync_ready_bytes == 0 {
                    break;
                }
                continue;
            } else if unsafe { WaitForSingleObject(self.read_event, 0) } != WAIT_OBJECT_0 {
                break;
            } else {
                let mut n = 0u32;
                if unsafe { GetOverlappedResult(self.handle, &*self.read_ov, &mut n, false) }.is_err() {
                    let err = unsafe { GetLastError() };
                    self.last_err_code = err.0;
                    if err == ERROR_IO_INCOMPLETE {
                        break;
                    }
                    if err == ERROR_OPERATION_ABORTED {
                        self.read_pending = false;
                        self.arm_read();
                        break;
                    }
                    self.read_pending = false;
                    self.disconnected = true;
                    return None;
                }
                self.read_pending = false;
                self.last_err_code = 0;
                n as usize
            };
            if n_read == 0 {
                self.disconnected = true;
                return None;
            }
            self.record_report(n_read);
            if let Some(inp) = self.last_input {
                combined = Some(match combined {
                    Some(prev) => prev.merge(inp),
                    None => inp,
                });
            }
            self.arm_read();
        }
        combined.or(self.last_input)
    }

    pub(super) fn is_alive(&mut self, api: &HidApi, present_paths: &HashSet<String>) -> bool {
        if self.disconnected || !present_paths.contains(&self.path_low) {
            self.disconnected = true;
            return false;
        }
        let mut attrs = HiddAttributes { size: std::mem::size_of::<HiddAttributes>() as u32, ..Default::default() };
        if unsafe { (api.get_attrs)(self.handle, &mut attrs) } == 0 {
            self.disconnected = true;
            return false;
        }
        if self.is_bt && !probe_sony_bt_feature(api, self.handle, self.is_dualsense, self.feature_report_len) {
            self.disconnected = true;
            return false;
        }
        true
    }
}

/// Revalidates Bluetooth DualSense (`0x05` / 41B) or DS4 (`0x02` / 37B) feature report so
/// phantom HidHide/Bluetooth PDOs are evicted even when `HidD_GetAttributes` still returns `TRUE`.
pub(super) fn probe_sony_bt_feature(
    api: &HidApi,
    handle: HANDLE,
    is_dualsense: bool,
    feature_report_len: usize,
) -> bool {
    let exact_len = if is_dualsense { 41usize } else { 37usize };
    let mut feat = vec![0u8; exact_len];
    feat[0] = if is_dualsense { 0x05 } else { 0x02 };
    let mut ok = unsafe { (api.get_feature)(handle, feat.as_mut_ptr().cast(), exact_len as u32) };
    if ok == 0 && unsafe { GetLastError().0 } == 1784 && feature_report_len > exact_len {
        feat.resize(feature_report_len, 0);
        feat[0] = if is_dualsense { 0x05 } else { 0x02 };
        ok = unsafe { (api.get_feature)(handle, feat.as_mut_ptr().cast(), feature_report_len as u32) };
    }
    if ok == 0 {
        let err = unsafe { GetLastError().0 };
        // 1167=NOT_CONNECTED, 31=GEN_FAILURE, 121=SEM_TIMEOUT, 1168=NOT_FOUND, 2=FILE_NOT_FOUND
        if matches!(err, 1167 | 31 | 121 | 1168 | 2) {
            return false;
        }
    }
    true
}

impl Drop for SonyHidDevice {
    fn drop(&mut self) {
        unsafe {
            if self.read_pending && self.sync_ready_bytes == 0 {
                let _ = CancelIoEx(self.handle, Some(&*self.read_ov));
                let mut tmp = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.read_ov, &mut tmp, true);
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

fn write_hid_once(h: HANDLE, write_ev: HANDLE, buf: &[u8]) -> bool {
    if write_ev.is_invalid() || write_ev.0.is_null() {
        return false;
    }
    unsafe {
        let _ = ResetEvent(write_ev);
        let mut ov = Box::new(OVERLAPPED { hEvent: write_ev, ..Default::default() });
        let mut written = 0u32;
        let res = WriteFile(h, Some(buf), Some(&mut written), Some(&mut *ov));
        if res.is_ok() {
            return written > 0;
        }
        if GetLastError() == ERROR_IO_PENDING {
            if WaitForSingleObject(write_ev, 40) == WAIT_OBJECT_0 {
                let got = GetOverlappedResult(h, &*ov, &mut written, false).is_ok();
                return got && written > 0;
            }
            let _ = CancelIoEx(h, Some(&*ov));
            let mut n = 0u32;
            let _ = GetOverlappedResult(h, &*ov, &mut n, true);
        }
        false
    }
}

pub(in crate::gamepad) fn write_sony_rumble(
    handle_raw: isize,
    write_ev: HANDLE,
    is_dualsense: bool,
    is_bt: bool,
    output_len: usize,
    left: f32,
    right: f32,
) {
    if handle_raw == 0 {
        return;
    }
    let mut buf = if is_dualsense {
        build_dualsense_rumble_report(left, right, is_bt)
    } else {
        build_dualshock4_rumble_report(left, right, is_bt)
    };
    let h = HANDLE(handle_raw as *mut c_void);
    if write_hid_once(h, write_ev, &buf) {
        return;
    }
    if output_len > buf.len() && output_len <= 640 {
        buf.resize(output_len, 0);
        let _ = write_hid_once(h, write_ev, &buf);
    }
}
