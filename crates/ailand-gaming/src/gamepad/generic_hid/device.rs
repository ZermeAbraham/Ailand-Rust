//! Overlapped Generic HID gamepad device handle, axis-range normalization, and report draining.

use std::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::ReadFile;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{ResetEvent, WaitForSingleObject};

use super::super::parser::UnifiedGamepadInput;
use super::super::sony_hid::hid_api::{HidApi, HiddAttributes, HidpValueCaps};

pub(super) const HIDP_INPUT: i32 = 0;

#[derive(Clone, Copy, Debug)]
pub(super) struct AxisRange {
    pub min: i32,
    pub max: i32,
    pub bits: u16,
}

impl Default for AxisRange {
    fn default() -> Self {
        Self { min: 0, max: 255, bits: 8 }
    }
}

pub(super) fn read_axis_ranges(
    api: &HidApi,
    preparsed: *mut c_void,
    num_value_caps: u16,
) -> (AxisRange, AxisRange, i32) {
    let mut x_range = AxisRange::default();
    let mut y_range = AxisRange::default();
    let mut hat_min = 0i32;
    if num_value_caps == 0 || preparsed.is_null() {
        return (x_range, y_range, hat_min);
    }
    let mut count = num_value_caps.min(64);
    let mut caps = vec![HidpValueCaps::default(); count as usize];
    let st = unsafe { (api.get_value_caps)(HIDP_INPUT, caps.as_mut_ptr(), &mut count, preparsed) };
    if st < 0 {
        return (x_range, y_range, hat_min);
    }
    for cap in &caps[..(count as usize).min(caps.len())] {
        if cap.usage_page != 0x01 || cap.logical_max <= cap.logical_min {
            continue;
        }
        let u_min = cap.usage_min;
        let u_max = if cap.is_range != 0 { cap.usage_max } else { cap.usage_min };
        if (u_min..=u_max).contains(&0x30) {
            x_range = AxisRange { min: cap.logical_min, max: cap.logical_max, bits: cap.bit_size };
        }
        if (u_min..=u_max).contains(&0x31) {
            y_range = AxisRange { min: cap.logical_min, max: cap.logical_max, bits: cap.bit_size };
        }
        if (u_min..=u_max).contains(&0x39) {
            hat_min = cap.logical_min;
        }
    }
    (x_range, y_range, hat_min)
}

pub(super) fn normalize_axis(raw: u32, range: AxisRange) -> f32 {
    let signed = if range.min < 0 && range.bits > 0 && range.bits < 32 {
        let sign_bit = 1u32 << (range.bits - 1);
        let mask = (1u32 << range.bits) - 1;
        let v = raw & mask;
        if (v & sign_bit) != 0 {
            (v | !mask) as i32
        } else {
            v as i32
        }
    } else {
        raw as i32
    };
    let span = (range.max as f64 - range.min as f64).max(1.0);
    let mid = (range.min as f64 + range.max as f64) * 0.5;
    ((signed as f64 - mid) / (span * 0.5)).clamp(-1.0, 1.0) as f32
}

pub(super) struct GenericHidDevice {
    pub path_low: String,
    pub name: String,
    pub is_bt: bool,
    pub handle: HANDLE,
    pub preparsed: *mut c_void,
    pub x_range: AxisRange,
    pub y_range: AxisRange,
    pub hat_min: i32,
    pub read_event: HANDLE,
    pub read_ov: Box<OVERLAPPED>,
    pub read_buf: Box<[u8]>,
    pub read_pending: bool,
    pub sync_ready_bytes: usize,
    pub disconnected: bool,
    pub last_input: Option<UnifiedGamepadInput>,
}

unsafe impl Send for GenericHidDevice {}

impl GenericHidDevice {
    pub(super) fn close(&mut self, api: &HidApi) {
        unsafe {
            if self.read_pending && self.sync_ready_bytes == 0 {
                let _ = CancelIoEx(self.handle, Some(&*self.read_ov));
                let mut tmp = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.read_ov, &mut tmp, true);
                self.read_pending = false;
            }
            if !self.preparsed.is_null() {
                let _ = (api.free_preparsed)(self.preparsed);
                self.preparsed = ptr::null_mut();
            }
            if !self.handle.is_invalid() {
                let _ = CloseHandle(self.handle);
                self.handle = INVALID_HANDLE_VALUE;
            }
            if !self.read_event.is_invalid() {
                let _ = CloseHandle(self.read_event);
                self.read_event = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub(super) fn arm_read(&mut self) {
        if self.disconnected {
            return;
        }
        self.sync_ready_bytes = 0;
        unsafe { let _ = ResetEvent(self.read_event); }
        *self.read_ov = OVERLAPPED { hEvent: self.read_event, ..Default::default() };
        let mut n_read = 0u32;
        let res = unsafe {
            ReadFile(self.handle, Some(&mut *self.read_buf), Some(&mut n_read), Some(&mut *self.read_ov))
        };
        if res.is_ok() {
            self.sync_ready_bytes = n_read as usize;
            self.read_pending = false;
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                self.read_pending = true;
            } else {
                self.read_pending = false;
                self.disconnected = true;
            }
        }
    }

    fn parse_report(&self, api: &HidApi, len: usize) -> Option<UnifiedGamepadInput> {
        if len == 0 || self.preparsed.is_null() {
            return None;
        }
        let report_ptr = self.read_buf.as_ptr() as *mut u8;
        let report_len = len as u32;
        let mut usages = [0u16; 16];
        let mut count = usages.len() as u32;
        let st_btn = unsafe {
            (api.get_usages)(HIDP_INPUT, 0x09, 0, usages.as_mut_ptr(), &mut count, self.preparsed, report_ptr, report_len)
        };
        let (mut confirm, mut back, mut tab_prev, mut tab_next, mut b_sel, mut b_start) =
            (false, false, false, false, false, false);
        if st_btn >= 0 {
            for &u in &usages[..(count as usize).min(usages.len())] {
                match u {
                    1 => confirm = true,
                    2 => back = true,
                    5 => tab_prev = true,
                    6 => tab_next = true,
                    7 => b_sel = true,
                    8 => b_start = true,
                    _ => {}
                }
            }
        }
        let mut hat_val = 0u32;
        let ok_hat = unsafe {
            (api.get_usage_value)(HIDP_INPUT, 0x01, 0, 0x39, &mut hat_val, self.preparsed, report_ptr, report_len)
        } >= 0;
        let mut dir = if ok_hat {
            let h = (hat_val as i32).wrapping_sub(self.hat_min);
            match h { 0 | 1 | 7 => Some(3), 2 => Some(2), 3..=5 => Some(4), 6 => Some(1), _ => None }
        } else {
            None
        };
        if dir.is_none() {
            let mut x_val = 0u32;
            let mut y_val = 0u32;
            let ok_x = unsafe {
                (api.get_usage_value)(HIDP_INPUT, 0x01, 0, 0x30, &mut x_val, self.preparsed, report_ptr, report_len)
            } >= 0;
            let ok_y = unsafe {
                (api.get_usage_value)(HIDP_INPUT, 0x01, 0, 0x31, &mut y_val, self.preparsed, report_ptr, report_len)
            } >= 0;
            if ok_x && ok_y {
                let nx = normalize_axis(x_val, self.x_range);
                let ny = normalize_axis(y_val, self.y_range);
                if ny.abs() >= 0.5 && ny.abs() >= nx.abs() {
                    dir = Some(if ny < 0.0 { 3 } else { 4 });
                } else if nx.abs() >= 0.5 {
                    dir = Some(if nx > 0.0 { 2 } else { 1 });
                }
            }
        }
        Some(UnifiedGamepadInput {
            dir,
            confirm,
            back,
            tab_prev,
            tab_next,
            combo_held: b_sel && b_start,
            guide_pressed: false,
            rstick_x: 0.0,
            battery_percent: None,
            battery_charging: false,
        })
    }

    pub(super) fn poll_input(&mut self, api: &HidApi) -> Option<UnifiedGamepadInput> {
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
                    if err == ERROR_IO_INCOMPLETE {
                        break;
                    }
                    self.read_pending = false;
                    self.disconnected = true;
                    return None;
                }
                self.read_pending = false;
                n as usize
            };
            if n_read == 0 {
                self.disconnected = true;
                return None;
            }
            if let Some(inp) = self.parse_report(api, n_read.min(self.read_buf.len())) {
                self.last_input = Some(inp);
                combined = Some(match combined {
                    Some(prev) => prev.merge(inp),
                    None => inp,
                });
            }
            self.arm_read();
        }
        combined.or(self.last_input)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_8bit_16bit_unsigned_and_signed_axes() {
        let r8 = AxisRange { min: 0, max: 255, bits: 8 };
        assert!(normalize_axis(0, r8) < -0.95);
        assert!(normalize_axis(128, r8).abs() < 0.05);
        assert!(normalize_axis(255, r8) > 0.95);

        let r16u = AxisRange { min: 0, max: 65535, bits: 16 };
        assert!(normalize_axis(0, r16u) < -0.95);
        assert!(normalize_axis(32768, r16u).abs() < 0.05);
        assert!(normalize_axis(65535, r16u) > 0.95);

        let r16s = AxisRange { min: -32768, max: 32767, bits: 16 };
        assert!(normalize_axis(0x8000, r16s) < -0.95);
        assert!(normalize_axis(0, r16s).abs() < 0.05);
        assert!(normalize_axis(0x7FFF, r16s) > 0.95);
    }
}
