//! `SmtcWorker` lifecycle handle with bounded shutdown wait (avoids teardown deadlock).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ailand_core::{MediaCommand, MediaSnapshot};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::{run_smtc_loop, SmtcMsg};

const SHUTDOWN_WAIT: Duration = Duration::from_millis(1_500);

pub struct SmtcWorker {
    tx: Sender<SmtcMsg>,
    stop_flag: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl SmtcWorker {
    pub fn start(
        hwnd_raw: isize,
        notify_msg: u32,
        shared_snap: Arc<Mutex<MediaSnapshot>>,
        on_playing_changed: impl Fn(bool) + Send + Sync + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let tx_clone = tx.clone();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_cb = Arc::clone(&stop_flag);
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let done_cb = Arc::clone(&done);
        let playing_cb = Arc::new(on_playing_changed);
        let thread = thread::Builder::new()
            .name("ailand-smtc".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_smtc_loop(
                    hwnd_raw,
                    notify_msg,
                    shared_snap,
                    rx,
                    tx_clone,
                    stop_cb,
                    playing_cb,
                );
                if com_ok {
                    unsafe { CoUninitialize() };
                }
                let (lock, cvar) = &*done_cb;
                if let Ok(mut finished) = lock.lock() {
                    *finished = true;
                    cvar.notify_all();
                }
            })
            .ok();
        Self {
            tx,
            stop_flag,
            done,
            thread,
        }
    }

    pub fn send_command(&self, cmd: MediaCommand) {
        let _ = self.tx.send(SmtcMsg::Command(cmd));
    }

    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        let _ = self.tx.send(SmtcMsg::Shutdown);
        let Some(handle) = self.thread.take() else {
            return;
        };
        let (lock, cvar) = &*self.done;
        let finished = lock
            .lock()
            .ok()
            .and_then(|g| {
                let deadline = Instant::now() + SHUTDOWN_WAIT;
                let mut cur = g;
                while !*cur {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return Some(false);
                    }
                    let (next, _) = cvar.wait_timeout(cur, rem).ok()?;
                    cur = next;
                }
                Some(true)
            })
            .unwrap_or(false);
        if finished {
            let _ = handle.join();
        }
    }
}

impl Drop for SmtcWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}
