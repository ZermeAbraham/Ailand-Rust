//! Single-worker monotonic haptic engine (preemptable pulses, zero thread storms).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use super::sony_hid::write_sony_rumble;
use super::xinput::{SetStateFn, XInputVibration};

/// Calibrated tactile feedback patterns for Game Bar & controller navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapticPattern {
    Open,
    Close,
    Nav,
    Tab,
    Confirm,
    Toggle,
    Alert,
}

impl HapticPattern {
    fn steps(self) -> &'static [(f32, f32, u64)] {
        match self {
            HapticPattern::Open => &[(0.44, 0.62, 52), (0.0, 0.0, 26), (0.20, 0.34, 42)],
            HapticPattern::Close => &[(0.24, 0.16, 42)],
            HapticPattern::Nav => &[(0.14, 0.34, 32)],
            HapticPattern::Tab => &[(0.22, 0.42, 38)],
            HapticPattern::Confirm => &[(0.38, 0.56, 52)],
            HapticPattern::Toggle => &[(0.28, 0.54, 46)],
            HapticPattern::Alert => &[(0.48, 0.48, 52), (0.0, 0.0, 48), (0.48, 0.48, 52)],
        }
    }
}

struct HapticCommand {
    seq: u64,
    pattern: HapticPattern,
    xinput_set_addr: Option<usize>,
    xinput_slots: Vec<u32>,
    sony_targets: Vec<(isize, bool, bool, usize)>,
}

enum WorkerMsg {
    Play(HapticCommand),
    StopAll {
        xinput_set_addr: Option<usize>,
        xinput_slots: Vec<u32>,
        sony_targets: Vec<(isize, bool, bool, usize)>,
    },
    Shutdown,
}

fn apply_rumble(
    xinput_set_addr: Option<usize>,
    xinput_slots: &[u32],
    sony_targets: &[(isize, bool, bool, usize)],
    left: f32,
    right: f32,
) {
    if let Some(addr) = xinput_set_addr {
        let f: SetStateFn = unsafe { std::mem::transmute(addr) };
        let vib = XInputVibration {
            left_motor_speed: (left.clamp(0.0, 1.0) * 65535.0) as u16,
            right_motor_speed: (right.clamp(0.0, 1.0) * 65535.0) as u16,
        };
        for &slot in xinput_slots {
            unsafe {
                let _ = f(slot, &vib);
            }
        }
    }
    for &(h, is_ds, is_bt, out_len) in sony_targets {
        write_sony_rumble(h, is_ds, is_bt, out_len, left, right);
    }
}

pub(super) struct HapticEngine {
    seq: Arc<AtomicU64>,
    tx: Option<Sender<WorkerMsg>>,
}

impl HapticEngine {
    pub(super) fn new() -> Self {
        let seq = Arc::new(AtomicU64::new(0));
        let seq_w = Arc::clone(&seq);
        let (tx, rx) = mpsc::channel::<WorkerMsg>();

        let spawned = std::thread::Builder::new()
            .name("ailand-haptics".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut current: Option<HapticCommand> = None;
                let mut step_idx = 0usize;
                loop {
                    let wait = if let Some(ref cmd) = current {
                        if let Some(&(l, r, ms)) = cmd.pattern.steps().get(step_idx) {
                            if cmd.seq == seq_w.load(Ordering::Relaxed) {
                                apply_rumble(cmd.xinput_set_addr, &cmd.xinput_slots, &cmd.sony_targets, l, r);
                            }
                            step_idx += 1;
                            Some(Duration::from_millis(ms))
                        } else {
                            apply_rumble(cmd.xinput_set_addr, &cmd.xinput_slots, &cmd.sony_targets, 0.0, 0.0);
                            current = None;
                            step_idx = 0;
                            None
                        }
                    } else {
                        None
                    };

                    let msg = match wait {
                        Some(d) => match rx.recv_timeout(d) {
                            Ok(m) => Some(m),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        },
                        None => match rx.recv() {
                            Ok(m) => Some(m),
                            Err(_) => break,
                        },
                    };

                    if let Some(m) = msg {
                        match m {
                            WorkerMsg::Play(cmd) => {
                                current = Some(cmd);
                                step_idx = 0;
                            }
                            WorkerMsg::StopAll {
                                xinput_set_addr,
                                xinput_slots,
                                sony_targets,
                            } => {
                                current = None;
                                step_idx = 0;
                                apply_rumble(xinput_set_addr, &xinput_slots, &sony_targets, 0.0, 0.0);
                            }
                            WorkerMsg::Shutdown => {
                                if let Some(ref c) = current {
                                    apply_rumble(c.xinput_set_addr, &c.xinput_slots, &c.sony_targets, 0.0, 0.0);
                                }
                                break;
                            }
                        }
                    }
                }
            });

        Self {
            seq,
            tx: spawned.ok().map(|_| tx),
        }
    }

    pub(super) fn trigger(
        &self,
        pattern: HapticPattern,
        xinput_set_addr: Option<usize>,
        xinput_slots: Vec<u32>,
        sony_targets: Vec<(isize, bool, bool, usize)>,
    ) {
        if xinput_slots.is_empty() && sony_targets.is_empty() {
            return;
        }
        let next = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(ref tx) = self.tx {
            let _ = tx.send(WorkerMsg::Play(HapticCommand {
                seq: next,
                pattern,
                xinput_set_addr,
                xinput_slots,
                sony_targets,
            }));
        }
    }

    pub(super) fn stop_all(
        &self,
        xinput_set_addr: Option<usize>,
        xinput_slots: Vec<u32>,
        sony_targets: Vec<(isize, bool, bool, usize)>,
    ) {
        self.seq.fetch_add(1, Ordering::Relaxed);
        if let Some(ref tx) = self.tx {
            let _ = tx.send(WorkerMsg::StopAll {
                xinput_set_addr,
                xinput_slots,
                sony_targets,
            });
        }
    }
}

impl Drop for HapticEngine {
    fn drop(&mut self) {
        self.seq.fetch_add(1, Ordering::Relaxed);
        if let Some(ref tx) = self.tx {
            let _ = tx.send(WorkerMsg::Shutdown);
        }
    }
}
