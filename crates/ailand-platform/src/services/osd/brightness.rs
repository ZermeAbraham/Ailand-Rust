//! Event-driven laptop/panel brightness listener via `RegisterPowerSettingNotification`.
//! Silently does nothing on desktop monitors that do not emit `GUID_VIDEO_BRIGHTNESS`.

use windows::core::GUID;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS;

/// `WM_POWERBROADCAST` sub-code for power setting notifications.
pub const PBT_POWERSETTINGCHANGE: usize = 0x8013;

/// Windows `GUID_VIDEO_BRIGHTNESS` (`{ADED5E82-B909-4619-9949-F5D71DAC0BCB}`).
const GUID_VIDEO_BRIGHTNESS: GUID = GUID::from_u128(0xADED5E82_B909_4619_9949_F5D71DAC0BCB);

pub struct BrightnessNotifyGuard {
    handle: HPOWERNOTIFY,
}

impl BrightnessNotifyGuard {
    pub fn register(hwnd: HWND) -> Option<Self> {
        let handle = unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_VIDEO_BRIGHTNESS,
                REGISTER_NOTIFICATION_FLAGS(0),
            )
            .ok()?
        };
        if handle.0 == 0 {
            return None;
        }
        Some(Self { handle })
    }
}

impl Drop for BrightnessNotifyGuard {
    fn drop(&mut self) {
        if self.handle.0 != 0 {
            unsafe {
                let _ = UnregisterPowerSettingNotification(self.handle);
            }
        }
    }
}

/// Parses a `POWERBROADCAST_SETTING` pointer from `WM_POWERBROADCAST` `lparam`.
/// Returns `Some(0..=100)` only when the GUID is `GUID_VIDEO_BRIGHTNESS`.
pub fn parse_brightness_broadcast(lparam: isize) -> Option<u8> {
    if lparam == 0 {
        return None;
    }
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting != GUID_VIDEO_BRIGHTNESS || setting.DataLength < 4 {
        return None;
    }
    let raw_bytes = unsafe { std::slice::from_raw_parts(setting.Data.as_ptr(), 4) };
    let val = u32::from_le_bytes([raw_bytes[0], raw_bytes[1], raw_bytes[2], raw_bytes[3]]);
    Some(val.min(100) as u8)
}
