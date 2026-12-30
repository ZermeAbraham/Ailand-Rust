//! Precision battery alerts controller: prioritizes Ailand's native DualSense/DS4/XInput
//! readings and supplements with passive `DEVPKEY_Bluetooth_Battery` for headphones/mice/keyboards.

use ailand_core::{BatteryAlert, BatteryAlertKind, BatterySourceKind, ColorRgba, IslandState, ToastKind};
use ailand_gaming::{BluetoothBatteryService, HapticPattern};

use super::{AppState, WM_APP_BT_BATTERY};

impl AppState {
    pub(super) fn sync_battery_monitor(&mut self) {
        let want = self.model.settings.battery_alerts && !self.demo_mode;
        if want && self.bt_battery_service.is_none() {
            self.bt_battery_service =
                BluetoothBatteryService::start(self.hwnd.0 as isize, WM_APP_BT_BATTERY);
            self.check_gamepad_battery_readings();
        } else if !want && self.bt_battery_service.is_some() {
            self.bt_battery_service = None;
        }
    }

    pub(super) fn stop_battery_monitor(&mut self) {
        self.bt_battery_service = None;
    }

    pub(super) fn on_bt_battery_events(&mut self) {
        if !self.model.settings.battery_alerts {
            return;
        }
        let Some(latest) = self
            .bt_battery_service
            .as_ref()
            .and_then(BluetoothBatteryService::drain_latest)
        else {
            return;
        };
        let alerts = self
            .battery_tracker
            .update_source(BatterySourceKind::BluetoothPeripheral, latest);
        self.emit_battery_alerts(alerts);
    }

    fn update_gamepad_sources(&mut self) -> Vec<BatteryAlert> {
        let readings = self
            .gamepad
            .as_ref()
            .map(|gp| gp.battery_readings())
            .unwrap_or_default();
        let mut hid = Vec::new();
        let mut xinput = Vec::new();
        for r in readings {
            if r.source == BatterySourceKind::GamepadHid {
                hid.push(r);
            } else {
                xinput.push(r);
            }
        }
        let mut alerts = self
            .battery_tracker
            .update_source(BatterySourceKind::GamepadHid, hid);
        alerts.extend(
            self.battery_tracker
                .update_source(BatterySourceKind::GamepadXInput, xinput),
        );
        alerts
    }

    pub(super) fn check_gamepad_battery_readings(&mut self) {
        if !self.model.settings.battery_alerts {
            return;
        }
        let alerts = self.update_gamepad_sources();
        self.emit_battery_alerts(alerts);
    }

    pub(super) fn check_prelaunch_battery_alerts(&mut self) {
        if !self.model.settings.battery_alerts {
            return;
        }
        let mut combined = self.update_gamepad_sources();
        if let Some(ref svc) = self.bt_battery_service {
            svc.refresh_now();
        }
        let pre = self.battery_tracker.collect_prelaunch_warnings();
        for alert in pre {
            if !combined.iter().any(|existing| existing.key == alert.key) {
                combined.push(alert);
            }
        }
        self.emit_battery_alerts(combined);
    }

    fn emit_battery_alerts(&mut self, alerts: Vec<BatteryAlert>) {
        if alerts.is_empty()
            || self.model.in_game_hidden
            || matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk)
        {
            return;
        }
        let mut pulsed = false;
        for alert in alerts {
            if alert.is_gamepad && !pulsed {
                pulsed = true;
                self.haptic(HapticPattern::Toggle);
            }
            let (title, sub, accent, kind) = match alert.kind {
                BatteryAlertKind::Critical => (
                    format!("Batería crítica · {}", alert.name),
                    format!("Queda {}% · Conecta el cargador", alert.percent),
                    ColorRgba::from_hex(0xF87171, 1.0),
                    if alert.is_gamepad { ToastKind::Gamepad } else { ToastKind::Power },
                ),
                BatteryAlertKind::Low => (
                    format!("Batería baja · {}", alert.name),
                    format!("Queda {}%", alert.percent),
                    ColorRgba::from_hex(0xFB923C, 1.0),
                    if alert.is_gamepad { ToastKind::Gamepad } else { ToastKind::Power },
                ),
            };
            self.trigger_toast_kind(&title, &sub, 3.8, kind, Some(accent), None);
        }
    }
}
