//! Unified gamepad input combining XInput (4 slots) + Sony HID (DualSense/DS4) + monotonic haptics.

mod generic_hid;
mod haptics;
mod parser;
mod raw_devices;
mod sony_hid;
mod xinput;

use std::time::{Duration, Instant};

use generic_hid::GenericHidBackend;
pub use haptics::HapticPattern;
use haptics::HapticEngine;
pub use parser::is_raw_consumer_home_report;
use parser::UnifiedGamepadInput;
use raw_devices::has_any_hid_gamepad_raw;
use sony_hid::SonyHidBackend;
use xinput::XInputBackend;

const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_INTERVAL: Duration = Duration::from_millis(125);
const COMBO_HOLD: Duration = Duration::from_millis(450);
const GUIDE_DEBOUNCE: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerSnapshot {
    pub key: String,
    pub name: String,
    pub transport: &'static str,
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControllerEvent {
    Connected(ControllerSnapshot),
    Disconnected(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GamepadAction {
    NavLeft,
    NavRight,
    NavUp,
    NavDown,
    Confirm,
    Back,
    TabPrev,
    TabNext,
    ToggleGameBar,
    Scrub(f32),
}

pub struct GamepadInput {
    // Declared FIRST so `HapticEngine::drop` joins worker BEFORE `xinput`/`sony` close handles/DLLs!
    haptics: HapticEngine,
    xinput: Option<XInputBackend>,
    sony: Option<SonyHidBackend>,
    generic: Option<GenericHidBackend>,
    known_devices: Vec<ControllerSnapshot>,
    prev_confirm: bool,
    prev_back: bool,
    prev_tab_prev: bool,
    prev_tab_next: bool,
    prev_guide: bool,
    last_guide_fire: Option<Instant>,
    active_dir: Option<u8>,
    next_repeat: Instant,
    combo_start: Option<Instant>,
    combo_latched: bool,
}

impl GamepadInput {
    pub fn try_load() -> Option<Self> {
        let xinput = XInputBackend::try_load();
        // Zero-DLL pre-check: skip loading `setupapi.dll` (4.6 MB) + `hid.dll` when 0 HID pads are connected.
        let (sony, generic) = if has_any_hid_gamepad_raw() {
            (SonyHidBackend::try_load(), GenericHidBackend::try_load())
        } else {
            (None, None)
        };
        if xinput.is_none() && sony.is_none() && generic.is_none() {
            return None;
        }
        let mut gp = Self {
            haptics: HapticEngine::new(),
            xinput,
            sony,
            generic,
            known_devices: Vec::new(),
            prev_confirm: false,
            prev_back: false,
            prev_tab_prev: false,
            prev_tab_next: false,
            prev_guide: false,
            last_guide_fire: None,
            active_dir: None,
            next_repeat: Instant::now(),
            combo_start: None,
            combo_latched: false,
        };
        gp.known_devices = gp.current_snapshots();
        Some(gp)
    }

    fn current_snapshots(&self) -> Vec<ControllerSnapshot> {
        let mut out = Vec::new();
        if let Some(ref s) = self.sony {
            out.extend(s.device_snapshots());
        }
        if let Some(ref g) = self.generic {
            out.extend(g.device_snapshots());
        }
        if let Some(ref x) = self.xinput {
            out.extend(x.slot_snapshots());
        }
        out
    }

    pub fn rescan_and_diff(&mut self) -> Vec<ControllerEvent> {
        let mut sony_barrier_ok = true;
        if let Some(ref s) = self.sony {
            for dev in &s.devices {
                dev.cancel_pending_io();
            }
            // Keep existing Sony handles alive if the worker stalls on a dead BT write,
            // but NEVER abort discovering generic HID (e.g. GameSir) or XInput devices.
            sony_barrier_ok = self.haptics.stop_and_barrier();
        }
        if has_any_hid_gamepad_raw() {
            if sony_barrier_ok {
                if let Some(ref mut s) = self.sony {
                    s.rescan();
                } else {
                    self.sony = SonyHidBackend::try_load();
                }
            }
            if let Some(ref mut g) = self.generic {
                g.rescan();
            } else {
                self.generic = GenericHidBackend::try_load();
            }
        } else {
            // Unload `setupapi.dll`/`hid.dll` when no HID gamepad is attached.
            if sony_barrier_ok {
                self.sony = None;
            }
            self.generic = None;
        }
        let now = self.current_snapshots();
        let mut events = Vec::new();
        for cur in &now {
            if !self.known_devices.iter().any(|old| old.key == cur.key) {
                events.push(ControllerEvent::Connected(cur.clone()));
            }
        }
        for old in &self.known_devices {
            if !now.iter().any(|cur| cur.key == old.key) {
                events.push(ControllerEvent::Disconnected(old.name.clone()));
            }
        }
        self.known_devices = now;
        events
    }

    pub fn rescan_devices(&mut self) {
        let _ = self.rescan_and_diff();
    }

    pub fn has_any_connected(&self) -> bool {
        self.xinput.as_ref().is_some_and(|x| x.connected_count() > 0)
            || self.sony.as_ref().is_some_and(|s| !s.devices.is_empty())
            || self.generic.as_ref().is_some_and(|g| !g.is_empty())
    }

    /// Returns precise native battery readings (Sony HID & Generic HID prioritized over XInput).
    pub fn battery_readings(&self) -> Vec<ailand_core::PeripheralBattery> {
        let mut out = Vec::new();
        if let Some(ref s) = self.sony {
            for snap in s.device_snapshots() {
                if let Some(pct) = snap.battery_percent {
                    out.push(ailand_core::PeripheralBattery {
                        key: snap.key,
                        name: snap.name,
                        percent: pct,
                        charging: snap.battery_charging,
                        source: ailand_core::BatterySourceKind::GamepadHid,
                    });
                }
            }
        }
        if let Some(ref g) = self.generic {
            for snap in g.device_snapshots() {
                if let Some(pct) = snap.battery_percent {
                    out.push(ailand_core::PeripheralBattery {
                        key: snap.key,
                        name: snap.name,
                        percent: pct,
                        charging: snap.battery_charging,
                        source: ailand_core::BatterySourceKind::GamepadHid,
                    });
                }
            }
        }
        if let Some(ref x) = self.xinput {
            for snap in x.slot_snapshots() {
                if let Some(pct) = snap.battery_percent {
                    out.push(ailand_core::PeripheralBattery {
                        key: snap.key,
                        name: snap.name,
                        percent: pct,
                        charging: snap.battery_charging,
                        source: ailand_core::BatterySourceKind::GamepadXInput,
                    });
                }
            }
        }
        out
    }

    pub fn connected_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref s) = self.sony {
            if let Some(label) = s.summary() {
                parts.push(label);
            }
        }
        if let Some(ref g) = self.generic {
            if let Some(label) = g.summary() {
                parts.push(label);
            }
        }
        if let Some(ref x) = self.xinput {
            let n = x.connected_count();
            if n > 0 {
                parts.push(format!("XInput ({n})"));
            }
        }
        if parts.is_empty() {
            String::from("Sin mando conectado")
        } else {
            parts.join(" + ")
        }
    }

    /// Reads ALL XInput slots AND ALL Sony/Generic HID devices simultaneously without short-circuiting.
    fn read_unified(&mut self) -> Option<UnifiedGamepadInput> {
        let x_inp = self.xinput.as_ref().and_then(XInputBackend::read_all);
        let s_inp = if let Some(ref mut s) = self.sony {
            let (inp, any_disconnected) = s.poll_all_no_drop();
            if any_disconnected {
                self.haptics.stop_and_barrier();
                s.prune_disconnected();
            }
            inp
        } else {
            None
        };
        let g_inp = if let Some(ref mut g) = self.generic {
            let (inp, any_disconnected) = g.poll_all_no_drop();
            if any_disconnected {
                g.prune_disconnected();
            }
            inp
        } else {
            None
        };
        let mut merged = match (x_inp, s_inp) {
            (Some(a), Some(b)) => Some(a.merge(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(c) = g_inp {
            merged = Some(match merged {
                Some(prev) => prev.merge(c),
                None => c,
            });
        }
        merged
    }

    fn check_guide_edge(&mut self, guide: bool) -> bool {
        let rising = guide && !self.prev_guide;
        self.prev_guide = guide;
        if rising {
            let now = Instant::now();
            let cooled = self
                .last_guide_fire
                .is_none_or(|t| now.duration_since(t) >= GUIDE_DEBOUNCE);
            if cooled {
                self.last_guide_fire = Some(now);
                return true;
            }
        }
        false
    }

    /// Triggers immediately on Guide/PS/Home rising edge (350 ms debounce) OR 450 ms button combo.
    pub fn poll_combo(&mut self) -> bool {
        let Some(inp) = self.read_unified() else {
            self.prev_guide = false;
            self.combo_start = None;
            self.combo_latched = false;
            return false;
        };
        if self.check_guide_edge(inp.guide_pressed) {
            return true;
        }
        if inp.combo_held {
            if let Some(t0) = self.combo_start {
                if !self.combo_latched && t0.elapsed() >= COMBO_HOLD {
                    self.combo_latched = true;
                    return true;
                }
            } else {
                self.combo_start = Some(Instant::now());
            }
        } else {
            self.combo_start = None;
            self.combo_latched = false;
        }
        false
    }

    /// Polls D-Pad, Left Stick, Right Stick scrubbing, LB/RB/L1/R1 tabs, A/Cross, B/Circle, and Guide/PS.
    pub fn poll_navigation(&mut self) -> Vec<GamepadAction> {
        let mut actions = Vec::new();
        let Some(inp) = self.read_unified() else {
            self.prev_confirm = false;
            self.prev_back = false;
            self.prev_tab_prev = false;
            self.prev_tab_next = false;
            self.prev_guide = false;
            self.active_dir = None;
            return actions;
        };

        if self.check_guide_edge(inp.guide_pressed) {
            actions.push(GamepadAction::ToggleGameBar);
        }
        if inp.tab_prev && !self.prev_tab_prev {
            actions.push(GamepadAction::TabPrev);
        }
        if inp.tab_next && !self.prev_tab_next {
            actions.push(GamepadAction::TabNext);
        }
        if inp.confirm && !self.prev_confirm {
            actions.push(GamepadAction::Confirm);
        }
        if inp.back && !self.prev_back {
            actions.push(GamepadAction::Back);
        }
        self.prev_tab_prev = inp.tab_prev;
        self.prev_tab_next = inp.tab_next;
        self.prev_confirm = inp.confirm;
        self.prev_back = inp.back;

        let now = Instant::now();
        if inp.dir != self.active_dir {
            self.active_dir = inp.dir;
            if let Some(d) = inp.dir {
                actions.push(match d {
                    1 => GamepadAction::NavLeft,
                    2 => GamepadAction::NavRight,
                    3 => GamepadAction::NavUp,
                    _ => GamepadAction::NavDown,
                });
                self.next_repeat = now + REPEAT_DELAY;
            }
        } else if let Some(d) = inp.dir {
            if now >= self.next_repeat {
                actions.push(match d {
                    1 => GamepadAction::NavLeft,
                    2 => GamepadAction::NavRight,
                    3 => GamepadAction::NavUp,
                    _ => GamepadAction::NavDown,
                });
                self.next_repeat = now + REPEAT_INTERVAL;
            }
        }

        if inp.rstick_x.abs() > 0.25 {
            actions.push(GamepadAction::Scrub(inp.rstick_x * 0.14));
        }
        actions
    }

    pub fn reset_nav_edges(&mut self) {
        self.prev_confirm = true;
        self.prev_back = true;
        self.prev_tab_prev = false;
        self.prev_tab_next = false;
        self.prev_guide = true;
        self.active_dir = None;
    }

    pub fn trigger_haptic(&mut self, pattern: HapticPattern) {
        let (x_addr, x_slots) = match self.xinput {
            Some(ref x) => (x.set_state_addr(), x.active_slots()),
            None => (None, Vec::new()),
        };
        let sony_targets = match self.sony {
            Some(ref s) => s.writable_targets(),
            None => Vec::new(),
        };
        self.haptics.trigger(pattern, x_addr, x_slots, sony_targets);
    }

    pub fn stop_rumble(&self) {
        let (x_addr, x_slots) = match self.xinput {
            Some(ref x) => (x.set_state_addr(), x.active_slots()),
            None => (None, Vec::new()),
        };
        let sony_targets = match self.sony {
            Some(ref s) => s.writable_targets(),
            None => Vec::new(),
        };
        self.haptics.stop_all(x_addr, x_slots, sony_targets);
    }

    /// Runs a lightweight diagnostic probe printing connected controllers and 10 live polls.
    pub fn probe_report(&mut self) -> String {
        let mut lines = vec![format!("SUMMARY | {}", self.connected_summary())];
        for i in 0..10 {
            let inp = self.read_unified();
            let sony_info = self
                .sony
                .as_ref()
                .map(SonyHidBackend::debug_lines)
                .unwrap_or_default()
                .join(" ; ");
            lines.push(format!(
                "POLL {i} | active={} | dir={:?} guide={:?} bat={:?} | sony=[{sony_info}]",
                inp.is_some(),
                inp.and_then(|v| v.dir),
                inp.map(|v| v.guide_pressed),
                inp.and_then(|v| v.battery_percent),
            ));
            std::thread::sleep(Duration::from_millis(25));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_edge_fires_repeatedly_after_reset_nav_edges() {
        let mut gp = GamepadInput {
            haptics: HapticEngine::new(),
            xinput: None,
            sony: None,
            generic: None,
            known_devices: Vec::new(),
            prev_confirm: false,
            prev_back: false,
            prev_tab_prev: false,
            prev_tab_next: false,
            prev_guide: false,
            last_guide_fire: None,
            active_dir: None,
            next_repeat: Instant::now(),
            combo_start: None,
            combo_latched: false,
        };
        let past = Instant::now() - Duration::from_secs(1);

        // Press 1 -> opens GameBar
        assert!(gp.check_guide_edge(true));
        // Still held -> does not re-fire
        assert!(!gp.check_guide_edge(true));
        // Exiting GameBar calls reset_nav_edges() (sets prev_guide = true to absorb release/bounce)
        gp.reset_nav_edges();
        assert!(!gp.check_guide_edge(true));
        // User releases button
        assert!(!gp.check_guide_edge(false));
        // After debounce expires, Press 2 MUST fire again
        gp.last_guide_fire = Some(past);
        assert!(gp.check_guide_edge(true));

        // Repeat cycle a 3rd time
        gp.reset_nav_edges();
        assert!(!gp.check_guide_edge(false));
        gp.last_guide_fire = Some(past);
        assert!(gp.check_guide_edge(true));
    }
}
