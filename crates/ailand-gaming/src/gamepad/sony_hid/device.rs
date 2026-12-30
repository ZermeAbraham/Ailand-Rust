//! Heap-pinned overlapped Sony HID device handle and rumble writer.

use std::ffi::c_void;

use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED,
    HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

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
            self.read_pending = true;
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

    pub(super) fn poll_input(&mut self, api: &HidApi) -> Option<UnifiedGamepadInput> {
        if self.disconnected {
            return None;
        }
        if self.sync_ready_bytes > 0 {
            let n = self.sync_ready_bytes;
            self.sync_ready_bytes = 0;
            self.read_pending = false;
            self.record_report(n);
            unsafe { let _ = (api.flush_queue)(self.handle); }
            self.arm_read();
            return self.last_input;
        }
        if !self.read_pending {
            self.arm_read();
            return self.last_input;
        }
        if unsafe { WaitForSingleObject(self.read_event, 0) } != WAIT_OBJECT_0 {
            return self.last_input;
        }
        let mut n_read = 0u32;
        if unsafe { GetOverlappedResult(self.handle, &*self.read_ov, &mut n_read, false) }.is_err() {
            let err = unsafe { GetLastError() };
            self.last_err_code = err.0;
            if err == ERROR_IO_INCOMPLETE {
                return self.last_input;
            }
            if err == ERROR_OPERATION_ABORTED {
                self.read_pending = false;
                self.arm_read();
                return self.last_input;
            }
            self.read_pending = false;
            self.disconnected = true;
            return None;
        }
        self.read_pending = false;
        self.last_err_code = 0;
        if n_read == 0 {
            self.disconnected = true;
            return None;
        }
        self.record_report(n_read as usize);
        unsafe { let _ = (api.flush_queue)(self.handle); }
        self.arm_read();
        self.last_input
    }

    pub(super) fn is_alive(&mut self, api: &HidApi) -> bool {
        if self.disconnected {
            return false;
        }
        let mut attrs = HiddAttributes { size: std::mem::size_of::<HiddAttributes>() as u32, ..Default::default() };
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

fn write_hid_once(h: HANDLE, buf: &[u8]) -> bool {
    unsafe {
        let Ok(ev) = CreateEventW(None, true, false, None) else { return false };
        let mut ov = Box::new(OVERLAPPED { hEvent: ev, ..Default::default() });
        let mut written = 0u32;
        let res = WriteFile(h, Some(buf), Some(&mut written), Some(&mut *ov));
        let ok = if res.is_ok() {
            true
        } else if GetLastError() == ERROR_IO_PENDING {
            let wait = WaitForSingleObject(ev, 40) == WAIT_OBJECT_0;
            if !wait {
                let _ = CancelIoEx(h, Some(&*ov));
                let mut n = 0u32;
                let _ = GetOverlappedResult(h, &*ov, &mut n, true);
            }
            wait
        } else {
            false
        };
        let _ = CloseHandle(ev);
        ok
    }
}

pub(in crate::gamepad) fn write_sony_rumble(
    handle_raw: isize,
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
    if write_hid_once(h, &buf) {
        return;
    }
    if output_len > buf.len() && output_len <= 640 {
        buf.resize(output_len, 0);
        let _ = write_hid_once(h, &buf);
    }
}
