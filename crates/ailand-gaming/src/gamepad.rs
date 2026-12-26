//! Dynamic zero-overhead XInput gamepad reader (`xinput1_4.dll` fallback `xinput1_3.dll`/`xinput9_1_0.dll`).

use std::time::{Duration, Instant};

use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const ERROR_SUCCESS: u32 = 0;
const XINPUT_MAX_SLOTS: u32 = 4;
const STICK_DEADZONE: i16 = 8500;
const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_INTERVAL: Duration = Duration::from_millis(125);
const COMBO_HOLD: Duration = Duration::from_millis(450);

const BTN_DPAD_UP: u16 = 0x0001;
const BTN_DPAD_DOWN: u16 = 0x0002;
const BTN_DPAD_LEFT: u16 = 0x0004;
const BTN_DPAD_RIGHT: u16 = 0x0008;
const BTN_BACK: u16 = 0x0020;
const BTN_LB: u16 = 0x0100;
const BTN_RB: u16 = 0x0200;
const BTN_A: u16 = 0x1000;
const BTN_B: u16 = 0x2000;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XInputVibration {
    left_motor_speed: u16,
    right_motor_speed: u16,
}

type GetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
type SetStateFn = unsafe extern "system" fn(u32, *const XInputVibration) -> u32;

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
    lib: HMODULE,
    get_state: GetStateFn,
    set_state: Option<SetStateFn>,
    prev_buttons: u16,
    active_dir: Option<u8>, // 1=L, 2=R, 3=U, 4=D
    next_repeat: Instant,
    combo_start: Option<Instant>,
    combo_latched: bool,
}

impl GamepadInput {
    pub fn try_load() -> Option<Self> {
        unsafe {
            let lib = LoadLibraryW(w!("xinput1_4.dll"))
                .or_else(|_| LoadLibraryW(w!("xinput1_3.dll")))
                .or_else(|_| LoadLibraryW(w!("xinput9_1_0.dll")))
                .ok()?;
            let Some(gs_raw) = GetProcAddress(lib, s!("XInputGetState")) else {
                let _ = FreeLibrary(lib);
                return None;
            };
            let get_state: GetStateFn = std::mem::transmute(gs_raw);
            let set_state: Option<SetStateFn> =
                GetProcAddress(lib, s!("XInputSetState")).map(|p| std::mem::transmute(p));
            Some(Self {
                lib,
                get_state,
                set_state,
                prev_buttons: 0,
                active_dir: None,
                next_repeat: Instant::now(),
                combo_start: None,
                combo_latched: false,
            })
        }
    }

    fn read_first_connected(&self) -> Option<(u32, XInputGamepad)> {
        for slot in 0..XINPUT_MAX_SLOTS {
            let mut st = XInputState::default();
            if unsafe { (self.get_state)(slot, &mut st) } == ERROR_SUCCESS {
                return Some((slot, st.gamepad));
            }
        }
        None
    }

    pub fn has_any_connected(&self) -> bool {
        self.read_first_connected().is_some()
    }

    /// Detects `LB + RB + Back` held for 450 ms to summon the lightweight Game Bar.
    pub fn poll_combo(&mut self) -> bool {
        let Some((_, gp)) = self.read_first_connected() else {
            self.combo_start = None;
            self.combo_latched = false;
            return false;
        };
        let held = (gp.buttons & (BTN_LB | BTN_RB | BTN_BACK)) == (BTN_LB | BTN_RB | BTN_BACK);
        if held {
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

    /// Polls D-Pad, Left Stick, Right Stick scrubbing, LB/RB tabs, A confirm, and B close.
    pub fn poll_navigation(&mut self) -> Vec<GamepadAction> {
        let mut actions = Vec::new();
        let Some((_, gp)) = self.read_first_connected() else {
            self.prev_buttons = 0;
            self.active_dir = None;
            return actions;
        };
        let btns = gp.buttons;
        let pressed = btns & !self.prev_buttons;
        self.prev_buttons = btns;

        if (pressed & BTN_LB) != 0 {
            actions.push(GamepadAction::TabPrev);
        }
        if (pressed & BTN_RB) != 0 {
            actions.push(GamepadAction::TabNext);
        }
        if (pressed & BTN_A) != 0 {
            actions.push(GamepadAction::Confirm);
        }
        if (pressed & BTN_B) != 0 {
            actions.push(GamepadAction::Back);
        }

        let dir = if (btns & BTN_DPAD_LEFT) != 0 || gp.thumb_lx < -STICK_DEADZONE {
            Some(1u8)
        } else if (btns & BTN_DPAD_RIGHT) != 0 || gp.thumb_lx > STICK_DEADZONE {
            Some(2u8)
        } else if (btns & BTN_DPAD_UP) != 0 || gp.thumb_ly > STICK_DEADZONE {
            Some(3u8)
        } else if (btns & BTN_DPAD_DOWN) != 0 || gp.thumb_ly < -STICK_DEADZONE {
            Some(4u8)
        } else {
            None
        };

        let now = Instant::now();
        if dir != self.active_dir {
            self.active_dir = dir;
            if let Some(d) = dir {
                actions.push(match d {
                    1 => GamepadAction::NavLeft,
                    2 => GamepadAction::NavRight,
                    3 => GamepadAction::NavUp,
                    _ => GamepadAction::NavDown,
                });
                self.next_repeat = now + REPEAT_DELAY;
            }
        } else if let Some(d) = dir {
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

        if gp.thumb_rx.abs() > STICK_DEADZONE {
            let norm = (gp.thumb_rx as f32 / 32767.0).clamp(-1.0, 1.0);
            actions.push(GamepadAction::Scrub(norm * 0.14));
        }

        actions
    }

    pub fn pulse_haptic(&self, left: f32, right: f32, duration_ms: u64) {
        let Some(set_fn) = self.set_state else {
            return;
        };
        let Some((slot, _)) = self.read_first_connected() else {
            return;
        };
        let vib = XInputVibration {
            left_motor_speed: (left.clamp(0.0, 1.0) * 65535.0) as u16,
            right_motor_speed: (right.clamp(0.0, 1.0) * 65535.0) as u16,
        };
        let addr = set_fn as usize;
        let _ = std::thread::Builder::new()
            .name("ailand-haptic".into())
            .spawn(move || {
                let f: SetStateFn = unsafe { std::mem::transmute(addr) };
                unsafe {
                    let _ = f(slot, &vib);
                }
                std::thread::sleep(Duration::from_millis(duration_ms.clamp(15, 160)));
                let zero = XInputVibration::default();
                unsafe {
                    let _ = f(slot, &zero);
                }
            });
    }
}

impl Drop for GamepadInput {
    fn drop(&mut self) {
        if let Some(set_fn) = self.set_state {
            let zero = XInputVibration::default();
            for slot in 0..XINPUT_MAX_SLOTS {
                unsafe {
                    let _ = set_fn(slot, &zero);
                }
            }
        }
        unsafe {
            let _ = FreeLibrary(self.lib);
        }
    }
}
