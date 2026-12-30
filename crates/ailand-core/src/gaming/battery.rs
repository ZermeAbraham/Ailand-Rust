//! Pure Rust peripheral battery model & hysteresis alert tracker (zero OS deps).
//! Gives Ailand's native HID/XInput gamepad readings strict precedence over generic BT readings.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySourceKind {
    GamepadHid,
    GamepadXInput,
    BluetoothPeripheral,
}

impl BatterySourceKind {
    pub const fn is_gamepad(self) -> bool {
        matches!(self, Self::GamepadHid | Self::GamepadXInput)
    }

    pub const fn priority(self) -> u8 {
        match self {
            Self::GamepadHid => 3,
            Self::GamepadXInput => 2,
            Self::BluetoothPeripheral => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeripheralBattery {
    pub key: String,
    pub name: String,
    pub percent: u8,
    pub charging: bool,
    pub source: BatterySourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryAlertKind {
    Low,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryAlert {
    pub key: String,
    pub name: String,
    pub percent: u8,
    pub kind: BatteryAlertKind,
    pub is_gamepad: bool,
}

#[derive(Debug, Clone)]
struct TrackedBattery {
    reading: PeripheralBattery,
    warned_low: bool,
    warned_critical: bool,
}

pub const BATTERY_LOW_THRESHOLD: u8 = 20;
pub const BATTERY_CRITICAL_THRESHOLD: u8 = 10;
pub const BATTERY_RESET_THRESHOLD: u8 = 30;

fn looks_like_gamepad_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "dualsense",
        "dualshock",
        "wireless controller",
        "xbox",
        "gamepad",
        "joystick",
        "pro controller",
        "8bitdo",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

fn eval_alert(entry: &mut TrackedBattery) -> Option<BatteryAlert> {
    let r = &entry.reading;
    if r.charging || r.percent >= BATTERY_RESET_THRESHOLD {
        entry.warned_low = false;
        entry.warned_critical = false;
        return None;
    }
    if r.percent <= BATTERY_CRITICAL_THRESHOLD && !entry.warned_critical {
        entry.warned_critical = true;
        entry.warned_low = true;
        return Some(BatteryAlert {
            key: r.key.clone(),
            name: r.name.clone(),
            percent: r.percent,
            kind: BatteryAlertKind::Critical,
            is_gamepad: r.source.is_gamepad(),
        });
    }
    if r.percent <= BATTERY_LOW_THRESHOLD && !entry.warned_low {
        entry.warned_low = true;
        return Some(BatteryAlert {
            key: r.key.clone(),
            name: r.name.clone(),
            percent: r.percent,
            kind: BatteryAlertKind::Low,
            is_gamepad: r.source.is_gamepad(),
        });
    }
    None
}

/// Tracks battery levels across native gamepads and Bluetooth peripherals with deduplication
/// and hysteresis (`<= 20%` Low, `<= 10%` Critical, reset on charging or `>= 30%`).
#[derive(Debug, Default)]
pub struct BatteryAlertTracker {
    devices: HashMap<String, TrackedBattery>,
}

impl BatteryAlertTracker {
    pub fn new() -> Self {
        Self::default()
    }

    fn has_native_gamepad_reading(&self) -> bool {
        self.devices
            .values()
            .any(|d| d.reading.source.is_gamepad())
    }

    fn is_shadowed_by_gamepad(&self, reading: &PeripheralBattery) -> bool {
        if reading.source != BatterySourceKind::BluetoothPeripheral {
            return false;
        }
        self.has_native_gamepad_reading() && looks_like_gamepad_name(&reading.name)
    }

    /// Replaces all readings for a given source family (`Gamepad*` or `BluetoothPeripheral`)
    /// and returns newly triggered alerts.
    pub fn update_source(&mut self, is_gamepad_source: bool, readings: Vec<PeripheralBattery>) -> Vec<BatteryAlert> {
        let keys_seen: std::collections::HashSet<String> =
            readings.iter().map(|r| r.key.clone()).collect();
        self.devices.retain(|k, d| {
            let same_group = d.reading.source.is_gamepad() == is_gamepad_source;
            !same_group || keys_seen.contains(k)
        });

        let mut alerts = Vec::new();
        for mut r in readings {
            r.percent = r.percent.min(100);
            if self.is_shadowed_by_gamepad(&r) {
                continue;
            }
            if let Some(entry) = self.devices.get_mut(&r.key) {
                if r.source.priority() >= entry.reading.source.priority() {
                    entry.reading = r;
                    if let Some(a) = eval_alert(entry) {
                        alerts.push(a);
                    }
                }
            } else {
                let mut entry = TrackedBattery {
                    reading: r,
                    warned_low: false,
                    warned_critical: false,
                };
                if let Some(a) = eval_alert(&mut entry) {
                    alerts.push(a);
                }
                self.devices.insert(entry.reading.key.clone(), entry);
            }
        }
        alerts
    }

    /// Returns pre-launch alerts for all active non-charging devices currently `<= 20%`,
    /// suppressing any BT peripheral shadowed by a native gamepad reading.
    pub fn collect_prelaunch_warnings(&mut self) -> Vec<BatteryAlert> {
        let has_native_gp = self.has_native_gamepad_reading();
        let mut out = Vec::new();
        for entry in self.devices.values_mut() {
            if entry.reading.source == BatterySourceKind::BluetoothPeripheral
                && has_native_gp
                && looks_like_gamepad_name(&entry.reading.name)
            {
                continue;
            }
            if let Some(a) = eval_alert(entry) {
                out.push(a);
            }
        }
        out
    }

    /// Returns a compact summary of tracked devices (native gamepads first, then BT peripherals).
    pub fn snapshot_all(&self) -> Vec<PeripheralBattery> {
        let has_native_gp = self.has_native_gamepad_reading();
        let mut out: Vec<PeripheralBattery> = self
            .devices
            .values()
            .filter(|d| {
                !(d.reading.source == BatterySourceKind::BluetoothPeripheral
                    && has_native_gp
                    && looks_like_gamepad_name(&d.reading.name))
            })
            .map(|d| d.reading.clone())
            .collect();
        out.sort_by(|a, b| {
            b.source
                .priority()
                .cmp(&a.source.priority())
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(key: &str, name: &str, pct: u8, chg: bool, src: BatterySourceKind) -> PeripheralBattery {
        PeripheralBattery {
            key: key.into(),
            name: name.into(),
            percent: pct,
            charging: chg,
            source: src,
        }
    }

    #[test]
    fn hysteresis_fires_once_and_resets_when_charging_or_high() {
        let mut tr = BatteryAlertTracker::new();
        let a1 = tr.update_source(true, vec![reading("sony:0", "DualSense", 25, false, BatterySourceKind::GamepadHid)]);
        assert!(a1.is_empty());

        let a2 = tr.update_source(true, vec![reading("sony:0", "DualSense", 18, false, BatterySourceKind::GamepadHid)]);
        assert_eq!(a2.len(), 1);
        assert_eq!(a2[0].kind, BatteryAlertKind::Low);
        assert!(a2[0].is_gamepad);

        // No duplicate low warning
        assert!(tr.update_source(true, vec![reading("sony:0", "DualSense", 15, false, BatterySourceKind::GamepadHid)]).is_empty());

        // Critical fires once
        let a3 = tr.update_source(true, vec![reading("sony:0", "DualSense", 10, false, BatterySourceKind::GamepadHid)]);
        assert_eq!(a3.len(), 1);
        assert_eq!(a3[0].kind, BatteryAlertKind::Critical);
        assert!(tr.update_source(true, vec![reading("sony:0", "DualSense", 8, false, BatterySourceKind::GamepadHid)]).is_empty());

        // Charging resets flags
        assert!(tr.update_source(true, vec![reading("sony:0", "DualSense", 12, true, BatterySourceKind::GamepadHid)]).is_empty());
        let a4 = tr.update_source(true, vec![reading("sony:0", "DualSense", 19, false, BatterySourceKind::GamepadHid)]);
        assert_eq!(a4.len(), 1);
        assert_eq!(a4[0].kind, BatteryAlertKind::Low);

        // >= 30% resets flags
        assert!(tr.update_source(true, vec![reading("sony:0", "DualSense", 35, false, BatterySourceKind::GamepadHid)]).is_empty());
        let a5 = tr.update_source(true, vec![reading("sony:0", "DualSense", 20, false, BatterySourceKind::GamepadHid)]);
        assert_eq!(a5.len(), 1);
        assert_eq!(a5[0].kind, BatteryAlertKind::Low);
    }

    #[test]
    fn native_gamepad_shadows_duplicate_bluetooth_reading() {
        let mut tr = BatteryAlertTracker::new();
        let _ = tr.update_source(
            true,
            vec![reading("sony:0", "DualSense", 45, false, BatterySourceKind::GamepadHid)],
        );
        // Generic BT reports stale/low value for the same DualSense name + valid headphones
        let alerts = tr.update_source(
            false,
            vec![
                reading("bt:1", "DualSense Wireless Controller", 10, false, BatterySourceKind::BluetoothPeripheral),
                reading("bt:2", "WH-1000XM5", 15, false, BatterySourceKind::BluetoothPeripheral),
            ],
        );
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].name, "WH-1000XM5");
        assert!(!alerts[0].is_gamepad);
        let snap = tr.snapshot_all();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].name, "DualSense");
        assert_eq!(snap[1].name, "WH-1000XM5");
    }
}
