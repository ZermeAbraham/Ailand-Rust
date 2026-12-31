//! Event-driven laptop battery / AC power monitor (`WM_POWERBROADCAST` + `GetSystemPowerStatus`)
//! and Windows Battery Saver notifier (`GUID_POWER_SAVING_STATUS`).
//! Completely silent on desktop PCs without a battery; 0 threads, 0 timers.

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
    HPOWERNOTIFY, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
use windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerAlert {
    PluggedIn(u8),
    OnBattery(u8),
    LowBattery(u8),
    CriticalBattery(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PowerSnapshot {
    has_battery: bool,
    ac_online: bool,
    percent: u8,
    battery_saver: bool,
}

pub struct PowerSaverNotifyGuard {
    handle: HPOWERNOTIFY,
}

impl PowerSaverNotifyGuard {
    pub fn register(hwnd: HWND) -> Option<Self> {
        let handle = unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_POWER_SAVING_STATUS,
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

impl Drop for PowerSaverNotifyGuard {
    fn drop(&mut self) {
        if self.handle.0 != 0 {
            unsafe {
                let _ = UnregisterPowerSettingNotification(self.handle);
            }
        }
    }
}

/// Parses a `POWERBROADCAST_SETTING` pointer from `WM_POWERBROADCAST` `lparam`.
/// Returns `Some(enabled)` only when the GUID is `GUID_POWER_SAVING_STATUS`.
pub fn parse_power_saver_broadcast(lparam: isize) -> Option<bool> {
    if lparam == 0 {
        return None;
    }
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting != GUID_POWER_SAVING_STATUS || setting.DataLength < 4 {
        return None;
    }
    let raw_bytes = unsafe { std::slice::from_raw_parts(setting.Data.as_ptr(), 4) };
    let val = u32::from_le_bytes([raw_bytes[0], raw_bytes[1], raw_bytes[2], raw_bytes[3]]);
    Some(val != 0)
}

pub struct PowerMonitor {
    last: Option<PowerSnapshot>,
    warned_low: bool,
    warned_critical: bool,
}

impl Default for PowerMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl PowerMonitor {
    pub fn new() -> Self {
        let mut mon = Self {
            last: None,
            warned_low: false,
            warned_critical: false,
        };
        mon.last = read_system_power();
        mon
    }

    pub fn is_battery_saver_active(&self) -> bool {
        self.last.is_some_and(|s| s.battery_saver)
    }

    pub fn set_battery_saver(&mut self, enabled: bool) {
        if let Some(ref mut snap) = self.last {
            snap.battery_saver = enabled;
        } else {
            self.last = Some(PowerSnapshot {
                has_battery: false,
                ac_online: true,
                percent: 100,
                battery_saver: enabled,
            });
        }
    }

    pub fn on_power_broadcast(&mut self) -> Option<PowerAlert> {
        let cur = read_system_power()?;
        self.evaluate(cur)
    }

    fn evaluate(&mut self, cur: PowerSnapshot) -> Option<PowerAlert> {
        if !cur.has_battery {
            self.last = Some(cur);
            return None;
        }
        let prev = self.last.replace(cur)?;
        if !prev.has_battery {
            return None;
        }
        if prev.ac_online != cur.ac_online {
            if cur.ac_online {
                self.warned_low = false;
                self.warned_critical = false;
                return Some(PowerAlert::PluggedIn(cur.percent));
            }
            return Some(PowerAlert::OnBattery(cur.percent));
        }
        if !cur.ac_online {
            if cur.percent <= 10 && !self.warned_critical {
                self.warned_critical = true;
                self.warned_low = true;
                return Some(PowerAlert::CriticalBattery(cur.percent));
            }
            if cur.percent <= 20 && !self.warned_low {
                self.warned_low = true;
                return Some(PowerAlert::LowBattery(cur.percent));
            }
        }
        None
    }
}

fn read_system_power() -> Option<PowerSnapshot> {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return None;
    }
    let has_battery = s.BatteryFlag != 128 && s.BatteryLifePercent != 255;
    let ac_online = s.ACLineStatus == 1;
    let percent = if has_battery {
        s.BatteryLifePercent.min(100)
    } else {
        100
    };
    let battery_saver = s.SystemStatusFlag != 0;
    Some(PowerSnapshot {
        has_battery,
        ac_online,
        percent,
        battery_saver,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_is_silent_and_laptop_transitions_fire_once() {
        let mut desk = PowerMonitor { last: None, warned_low: false, warned_critical: false };
        assert_eq!(desk.evaluate(PowerSnapshot { has_battery: false, ac_online: true, percent: 100, battery_saver: false }), None);
        assert!(!desk.is_battery_saver_active());
        desk.set_battery_saver(true);
        assert!(desk.is_battery_saver_active());

        let mut lap = PowerMonitor {
            last: Some(PowerSnapshot { has_battery: true, ac_online: true, percent: 90, battery_saver: false }),
            warned_low: false,
            warned_critical: false,
        };
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 89, battery_saver: false }), Some(PowerAlert::OnBattery(89)));
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 20, battery_saver: true }), Some(PowerAlert::LowBattery(20)));
        assert!(lap.is_battery_saver_active());
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 19, battery_saver: true }), None);
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 9, battery_saver: true }), Some(PowerAlert::CriticalBattery(9)));
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: true, percent: 12, battery_saver: false }), Some(PowerAlert::PluggedIn(12)));
        assert!(!lap.is_battery_saver_active());
    }
}
