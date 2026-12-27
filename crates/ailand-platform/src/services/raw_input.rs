//! Lightweight RawInput (`AC Home` 0x0223) + `RegisterDeviceNotificationW` helpers.

use ailand_gaming::is_raw_consumer_home_report;
use windows::core::GUID;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEHID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    RegisterDeviceNotificationW, UnregisterDeviceNotification, DBT_DEVTYP_DEVICEINTERFACE,
    DEVICE_NOTIFY_ALL_INTERFACE_CLASSES, DEVICE_NOTIFY_WINDOW_HANDLE, HDEVNOTIFY,
};

#[repr(C)]
struct DevBroadcastDeviceInterfaceW {
    dbcc_size: u32,
    dbcc_devicetype: u32,
    dbcc_reserved: u32,
    dbcc_classguid: GUID,
    dbcc_name: [u16; 1],
}

pub fn register_gamepad_raw_input(hwnd: HWND) {
    let devs = [
        // Consumer Control (AC Home from wireless/BT controllers)
        RAWINPUTDEVICE {
            usUsagePage: 0x0C,
            usUsage: 0x01,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        // Gamepad
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x05,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
    ];
    unsafe {
        let _ = RegisterRawInputDevices(&devs, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    }
}

pub fn unregister_gamepad_raw_input() {
    let devs = [
        RAWINPUTDEVICE {
            usUsagePage: 0x0C,
            usUsage: 0x01,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x05,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        },
    ];
    unsafe {
        let _ = RegisterRawInputDevices(&devs, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    }
}

pub fn register_device_notifications(hwnd: HWND) -> Option<isize> {
    let filter = DevBroadcastDeviceInterfaceW {
        dbcc_size: std::mem::size_of::<DevBroadcastDeviceInterfaceW>() as u32,
        dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE.0,
        dbcc_reserved: 0,
        dbcc_classguid: GUID::zeroed(),
        dbcc_name: [0],
    };
    let flags = DEVICE_NOTIFY_WINDOW_HANDLE | DEVICE_NOTIFY_ALL_INTERFACE_CLASSES;
    let h = unsafe {
        RegisterDeviceNotificationW(
            HANDLE(hwnd.0),
            (&filter as *const DevBroadcastDeviceInterfaceW).cast(),
            flags,
        )
    }
    .ok()?;
    Some(h.0 as isize)
}

pub fn unregister_device_notifications(raw: isize) {
    if raw != 0 {
        unsafe {
            let _ = UnregisterDeviceNotification(HDEVNOTIFY(raw as *mut _));
        }
    }
}

/// Returns true if a `WM_INPUT` message carries a HID Consumer Control `AC Home` (`0x0223`) press.
pub fn raw_input_is_consumer_home(lparam: LPARAM) -> bool {
    let hraw = HRAWINPUT(lparam.0 as *mut _);
    let header_sz = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let mut size = 0u32;
    let res = unsafe { GetRawInputData(hraw, RID_INPUT, None, &mut size, header_sz) };
    if res != 0 || size == 0 || size > 512 {
        return false;
    }
    let mut buf = vec![0u8; size as usize];
    let copied = unsafe {
        GetRawInputData(
            hraw,
            RID_INPUT,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            header_sz,
        )
    };
    if copied == u32::MAX || (copied as usize) < header_sz as usize {
        return false;
    }
    let ri = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
    if ri.header.dwType != RIM_TYPEHID.0 {
        return false;
    }
    let hid_offset = header_sz as usize + 8; // dwSizeHid (4) + dwCount (4)
    let dw_size_hid = unsafe { ri.data.hid.dwSizeHid } as usize;
    let dw_count = unsafe { ri.data.hid.dwCount } as usize;
    if dw_size_hid == 0 || dw_count == 0 {
        return false;
    }
    for i in 0..dw_count.min(4) {
        let start = hid_offset + i * dw_size_hid;
        let end = start + dw_size_hid;
        if end <= buf.len() && is_raw_consumer_home_report(&buf[start..end]) {
            return true;
        }
    }
    false
}
