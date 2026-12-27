//! Dynamic zero-overhead XInput backend (`xinput1_4.dll` fallback `xinput1_3`/`xinput9_1_0`).

use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use super::parser::UnifiedGamepadInput;

const ERROR_SUCCESS: u32 = 0;
pub(super) const XINPUT_MAX_SLOTS: u32 = 4;
const STICK_DEADZONE: i16 = 8500;

const BTN_DPAD_UP: u16 = 0x0001;
const BTN_DPAD_DOWN: u16 = 0x0002;
const BTN_DPAD_LEFT: u16 = 0x0004;
const BTN_DPAD_RIGHT: u16 = 0x0008;
const BTN_START: u16 = 0x0010;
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
pub(super) struct XInputVibration {
    pub left_motor_speed: u16,
    pub right_motor_speed: u16,
}

type GetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
pub(super) type SetStateFn = unsafe extern "system" fn(u32, *const XInputVibration) -> u32;

pub(super) struct XInputBackend {
    lib: HMODULE,
    get_state: GetStateFn,
    set_state: Option<SetStateFn>,
}

impl XInputBackend {
    pub(super) fn try_load() -> Option<Self> {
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
            })
        }
    }

    pub(super) fn connected_count(&self) -> usize {
        let mut count = 0usize;
        for slot in 0..XINPUT_MAX_SLOTS {
            let mut st = XInputState::default();
            if unsafe { (self.get_state)(slot, &mut st) } == ERROR_SUCCESS {
                count += 1;
            }
        }
        count
    }

    pub(super) fn set_state_addr(&self) -> Option<usize> {
        self.set_state.map(|f| f as usize)
    }

    pub(super) fn active_slots(&self) -> Vec<u32> {
        let mut slots = Vec::new();
        for slot in 0..XINPUT_MAX_SLOTS {
            let mut st = XInputState::default();
            if unsafe { (self.get_state)(slot, &mut st) } == ERROR_SUCCESS {
                slots.push(slot);
            }
        }
        slots
    }

    pub(super) fn read_first(&self) -> Option<UnifiedGamepadInput> {
        for slot in 0..XINPUT_MAX_SLOTS {
            let mut st = XInputState::default();
            if unsafe { (self.get_state)(slot, &mut st) } == ERROR_SUCCESS {
                let gp = st.gamepad;
                let btns = gp.buttons;
                let dir = if (btns & BTN_DPAD_LEFT) != 0 || gp.thumb_lx < -STICK_DEADZONE {
                    Some(1)
                } else if (btns & BTN_DPAD_RIGHT) != 0 || gp.thumb_lx > STICK_DEADZONE {
                    Some(2)
                } else if (btns & BTN_DPAD_UP) != 0 || gp.thumb_ly > STICK_DEADZONE {
                    Some(3)
                } else if (btns & BTN_DPAD_DOWN) != 0 || gp.thumb_ly < -STICK_DEADZONE {
                    Some(4)
                } else {
                    None
                };
                let combo_lbrb =
                    (btns & (BTN_LB | BTN_RB | BTN_BACK)) == (BTN_LB | BTN_RB | BTN_BACK);
                let combo_bs = (btns & (BTN_BACK | BTN_START)) == (BTN_BACK | BTN_START);
                let rstick_x = if gp.thumb_rx.abs() > STICK_DEADZONE {
                    (gp.thumb_rx as f32 / 32767.0).clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                return Some(UnifiedGamepadInput {
                    dir,
                    confirm: (btns & BTN_A) != 0,
                    back: (btns & BTN_B) != 0,
                    tab_prev: (btns & BTN_LB) != 0,
                    tab_next: (btns & BTN_RB) != 0,
                    combo_held: combo_lbrb || combo_bs,
                    rstick_x,
                });
            }
        }
        None
    }

    pub(super) fn stop_all_rumble(&self) {
        if let Some(set_fn) = self.set_state {
            let zero = XInputVibration::default();
            for slot in 0..XINPUT_MAX_SLOTS {
                unsafe {
                    let _ = set_fn(slot, &zero);
                }
            }
        }
    }
}

impl Drop for XInputBackend {
    fn drop(&mut self) {
        self.stop_all_rumble();
        unsafe {
            let _ = FreeLibrary(self.lib);
        }
    }
}
