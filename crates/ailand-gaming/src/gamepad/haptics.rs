//! Single-worker monotonic haptic engine (preemptable pulses, zero thread storms).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::CreateEventW;

use super::sony_hid::write_sony_rumble;
use super::xinput::{SetStateFn, XInputVibration};

struct OwnedWriteEvent(HANDLE);

impl OwnedWriteEvent {
    fn new() -> Self {
        let h = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
        Self(h)
    }
}

impl Drop for OwnedWriteEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe { let _ = CloseHandle(self.0); }
        }
    }
}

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
        ack: Option<SyncSender<()>>,
    },
    Shutdown,
}

fn apply_rumble(
    xinput_set_addr: Option<usize>,
    xinput_slots: &[u32],
    sony_targets: &[(isize, bool, bool, usize)],
    write_ev: HANDLE,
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
        write_sony_rumble(h, write_ev, is_ds, is_bt, out_len, left, right);
    }
}

pub(super) struct HapticEngine {
    seq: Arc<AtomicU64>,
    tx: Option<Sender<WorkerMsg>>,
    worker: Option<JoinHandle<()>>,
}

impl HapticEngine {
    /// Lazy constructor: spawns ZERO threads until the first `trigger()` call.
    pub(super) fn new() -> Self {
        Self {
            seq: Arc::new(AtomicU64::new(0)),
            tx: None,
            worker: None,
        }
    }

    fn ensure_worker(&mut self) -> Option<&Sender<WorkerMsg>> {
        if self.tx.is_some() {
            return self.tx.as_ref();
        }
        let seq_w = Arc::clone(&self.seq);
        let (tx, rx) = mpsc::channel::<WorkerMsg>();

        let spawned = std::thread::Builder::new()
            .name("ailand-haptics".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let write_ev = OwnedWriteEvent::new();
                let mut current: Option<HapticCommand> = None;
                let mut step_idx = 0usize;
                loop {
                    let wait = if let Some(ref cmd) = current {
                        if let Some(&(l, r, ms)) = cmd.pattern.steps().get(step_idx) {
                            if cmd.seq == seq_w.load(Ordering::Relaxed) {
                                apply_rumble(cmd.xinput_set_addr, &cmd.xinput_slots, &cmd.sony_targets, write_ev.0, l, r);
                            }
                            step_idx += 1;
                            Some(Duration::from_millis(ms))
                        } else {
                            apply_rumble(cmd.xinput_set_addr, &cmd.xinput_slots, &cmd.sony_targets, write_ev.0, 0.0, 0.0);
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
                                // Zero previous command's motors if switching targets so rumble never sticks.
                                if let Some(ref prev) = current {
                                    if prev.sony_targets != cmd.sony_targets
                                        || prev.xinput_slots != cmd.xinput_slots
                                    {
                                        apply_rumble(
                                            prev.xinput_set_addr,
                                            &prev.xinput_slots,
                                            &prev.sony_targets,
                                            write_ev.0,
                                            0.0,
                                            0.0,
                                        );
                                    }
                                }
                                current = Some(cmd);
                                step_idx = 0;
                            }
                            WorkerMsg::StopAll {
                                xinput_set_addr,
                                xinput_slots,
                                sony_targets,
                                ack,
                            } => {
                                // Always zero the active command's targets before clearing `current`.
                                if let Some(ref prev) = current {
                                    apply_rumble(
                                        prev.xinput_set_addr,
                                        &prev.xinput_slots,
                                        &prev.sony_targets,
                                        write_ev.0,
                                        0.0,
                                        0.0,
                                    );
                                }
                                current = None;
                                step_idx = 0;
                                if !xinput_slots.is_empty() || !sony_targets.is_empty() {
                                    apply_rumble(xinput_set_addr, &xinput_slots, &sony_targets, write_ev.0, 0.0, 0.0);
                                }
                                if let Some(done) = ack {
                                    let _ = done.send(());
                                }
                            }
                            WorkerMsg::Shutdown => {
                                if let Some(ref c) = current {
                                    apply_rumble(c.xinput_set_addr, &c.xinput_slots, &c.sony_targets, write_ev.0, 0.0, 0.0);
                                }
                                break;
                            }
                        }
                    }
                }
            });

        if let Ok(handle) = spawned {
            self.worker = Some(handle);
            self.tx = Some(tx);
        }
        self.tx.as_ref()
    }

    pub(super) fn trigger(
        &mut self,
        pattern: HapticPattern,
        xinput_set_addr: Option<usize>,
        xinput_slots: Vec<u32>,
        sony_targets: Vec<(isize, bool, bool, usize)>,
    ) {
        if xinput_slots.is_empty() && sony_targets.is_empty() {
            return;
        }
        let next = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(tx) = self.ensure_worker() {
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
                ack: None,
            });
        }
    }

    /// Synchronously clears any in-flight command & waits for the worker to release handles.
    /// Returns `true` when the worker acknowledged the barrier cleanly.
    pub(super) fn stop_and_barrier(&self) -> bool {
        self.seq.fetch_add(1, Ordering::Relaxed);
        if let Some(ref tx) = self.tx {
            let (ack_tx, ack_rx) = mpsc::sync_channel(0);
            if tx
                .send(WorkerMsg::StopAll {
                    xinput_set_addr: None,
                    xinput_slots: Vec::new(),
                    sony_targets: Vec::new(),
                    ack: Some(ack_tx),
                })
                .is_ok()
            {
                return ack_rx.recv_timeout(Duration::from_millis(1500)).is_ok();
            }
        }
        true
    }
}

impl Drop for HapticEngine {
    fn drop(&mut self) {
        self.seq.fetch_add(1, Ordering::Relaxed);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WorkerMsg::Shutdown);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}
