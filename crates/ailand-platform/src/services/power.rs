//! Event-driven laptop battery / AC power monitor (`WM_POWERBROADCAST` + `GetSystemPowerStatus`).
//! Completely silent on desktop PCs without a battery; 0 threads, 0 timers.

use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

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
    Some(PowerSnapshot {
        has_battery,
        ac_online,
        percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_is_silent_and_laptop_transitions_fire_once() {
        let mut desk = PowerMonitor { last: None, warned_low: false, warned_critical: false };
        assert_eq!(desk.evaluate(PowerSnapshot { has_battery: false, ac_online: true, percent: 100 }), None);

        let mut lap = PowerMonitor {
            last: Some(PowerSnapshot { has_battery: true, ac_online: true, percent: 90 }),
            warned_low: false,
            warned_critical: false,
        };
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 89 }), Some(PowerAlert::OnBattery(89)));
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 20 }), Some(PowerAlert::LowBattery(20)));
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 19 }), None);
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: false, percent: 9 }), Some(PowerAlert::CriticalBattery(9)));
        assert_eq!(lap.evaluate(PowerSnapshot { has_battery: true, ac_online: true, percent: 12 }), Some(PowerAlert::PluggedIn(12)));
    }
}
