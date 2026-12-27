//! Unified gamepad input combining XInput (4 slots) + Sony HID (DualSense/DS4) + monotonic haptics.

mod haptics;
mod parser;
mod sony_hid;
mod xinput;

use std::time::{Duration, Instant};

pub use haptics::HapticPattern;
use haptics::HapticEngine;
use parser::UnifiedGamepadInput;
use sony_hid::SonyHidBackend;
use xinput::XInputBackend;

const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_INTERVAL: Duration = Duration::from_millis(125);
const COMBO_HOLD: Duration = Duration::from_millis(450);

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
    Scrub(f32),
}

pub struct GamepadInput {
    xinput: Option<XInputBackend>,
    sony: Option<SonyHidBackend>,
    haptics: HapticEngine,
    prev_confirm: bool,
    prev_back: bool,
    prev_tab_prev: bool,
    prev_tab_next: bool,
    active_dir: Option<u8>,
    next_repeat: Instant,
    combo_start: Option<Instant>,
    combo_latched: bool,
}

impl GamepadInput {
    pub fn try_load() -> Option<Self> {
        let xinput = XInputBackend::try_load();
        let sony = SonyHidBackend::try_load();
        if xinput.is_none() && sony.is_none() {
            return None;
        }
        Some(Self {
            xinput,
            sony,
            haptics: HapticEngine::new(),
            prev_confirm: false,
            prev_back: false,
            prev_tab_prev: false,
            prev_tab_next: false,
            active_dir: None,
            next_repeat: Instant::now(),
            combo_start: None,
            combo_latched: false,
        })
    }

    pub fn rescan_devices(&mut self) {
        if let Some(ref mut s) = self.sony {
            s.rescan();
        }
    }

    pub fn has_any_connected(&self) -> bool {
        self.xinput.as_ref().is_some_and(|x| x.connected_count() > 0)
            || self.sony.as_ref().is_some_and(|s| !s.devices.is_empty())
    }

    pub fn connected_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref s) = self.sony {
            if let Some(label) = s.summary() {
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

    fn read_unified(&mut self) -> Option<UnifiedGamepadInput> {
        if let Some(ref x) = self.xinput {
            if let Some(inp) = x.read_first() {
                return Some(inp);
            }
        }
        if let Some(ref mut s) = self.sony {
            return s.poll_first();
        }
        None
    }

    /// Detects `LB+RB+Back` / `Back+Start` / `Create+Options` / `PS` held for 450 ms.
    pub fn poll_combo(&mut self) -> bool {
        let Some(inp) = self.read_unified() else {
            self.combo_start = None;
            self.combo_latched = false;
            return false;
        };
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

    /// Polls D-Pad, Left Stick, Right Stick scrubbing, LB/RB/L1/R1 tabs, A/Cross confirm, B/Circle close.
    pub fn poll_navigation(&mut self) -> Vec<GamepadAction> {
        let mut actions = Vec::new();
        let Some(inp) = self.read_unified() else {
            self.prev_confirm = false;
            self.prev_back = false;
            self.prev_tab_prev = false;
            self.prev_tab_next = false;
            self.active_dir = None;
            return actions;
        };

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
        self.active_dir = None;
    }

    pub fn trigger_haptic(&self, pattern: HapticPattern) {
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
}
