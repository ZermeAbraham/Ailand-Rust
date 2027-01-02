//! Native IMAP IDLE (RFC 2177) watcher service (0 threads / 0 MB when disabled).
//! Protocol parsing lives in `protocol.rs`, IDLE loop in `idle.rs`.

mod idle;
mod magic_link;
mod mime;
mod mime_decode;
mod protocol;
mod tls;
mod tls_handshake;

use std::fmt;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ailand_core::is_imap_provider_available;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use self::idle::run_idle_session;
use self::protocol::sanitize_err;
pub use self::magic_link::{extract_magic_link, validate_https_magic_url, MagicLinkCandidate};
pub use self::protocol::{probe_imap_diagnostics, test_imap_connection};

#[derive(Clone)]
pub struct ImapConfig {
    pub provider: String,
    pub host: String,
    pub port: u16,
    pub email: String,
    pub password: String,
    pub initial_uidvalidity: Option<u64>,
    pub initial_last_uid: Option<u64>,
}

impl fmt::Debug for ImapConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImapConfig")
            .field("provider", &self.provider)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("email", &self.email)
            .field("password", &"<redacted>")
            .field("initial_uidvalidity", &self.initial_uidvalidity)
            .field("initial_last_uid", &self.initial_last_uid)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub enum ImapEvent {
    Status {
        text: String,
        connected: bool,
    },
    EmailArrived {
        uid: u32,
        source: String,
        subject: String,
        body: String,
        message_id: String,
        is_seen: bool,
        magic_link: Option<MagicLinkCandidate>,
    },
    CursorUpdated {
        uidvalidity: u64,
        last_uid: u64,
    },
}

pub struct ImapOtpWatcher {
    rx: Receiver<ImapEvent>,
    stop: Arc<AtomicBool>,
    wake: Arc<AtomicBool>,
    force_reconnect: Arc<AtomicBool>,
    suspended: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    active_sock: Arc<Mutex<Option<Arc<TcpStream>>>>,
    done: Arc<(Mutex<bool>, Condvar)>,
    stop_event: HANDLE,
    wake_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for ImapOtpWatcher {}

impl ImapOtpWatcher {
    pub fn start(cfg: ImapConfig, hwnd_raw: isize, notify_msg: u32) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(AtomicBool::new(false));
        let force_reconnect = Arc::new(AtomicBool::new(false));
        let suspended = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(false));
        let active_sock = Arc::new(Mutex::new(None));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_event = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
        let wake_event = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
        let (stop_raw, wake_raw) = (stop_event.0 as isize, wake_event.0 as isize);
        let (s2, w2, fr2, su2, c2, as2, d2) = (
            Arc::clone(&stop),
            Arc::clone(&wake),
            Arc::clone(&force_reconnect),
            Arc::clone(&suspended),
            Arc::clone(&connected),
            Arc::clone(&active_sock),
            Arc::clone(&done),
        );
        let worker = thread::Builder::new()
            .name("ailand-imap".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_watcher_loop(
                    cfg,
                    hwnd_raw,
                    notify_msg,
                    tx,
                    s2,
                    w2,
                    fr2,
                    su2,
                    c2,
                    as2,
                    HANDLE(stop_raw as *mut _),
                    HANDLE(wake_raw as *mut _),
                );
                let (lock, cv) = &*d2;
                if let Ok(mut finished) = lock.lock() {
                    *finished = true;
                    cv.notify_all();
                }
            })
            .ok();
        Self { rx, stop, wake, force_reconnect, suspended, connected, active_sock, done, stop_event, wake_event, worker }
    }

    pub fn drain(&self) -> Vec<ImapEvent> { self.rx.try_iter().collect() }

    pub fn trigger_instant_check(&self) {
        self.wake.store(true, Ordering::Relaxed);
        if !self.wake_event.is_invalid() && !self.wake_event.0.is_null() {
            unsafe { let _ = SetEvent(self.wake_event); }
        }
    }

    /// Wakes `WaitForMultipleObjects` without triggering a mail check so IDLE can
    /// immediately recalculate its adaptive window after a foreground window switch.
    pub fn notify_foreground_changed(&self) {
        if !self.wake_event.is_invalid() && !self.wake_event.0.is_null() {
            unsafe { let _ = SetEvent(self.wake_event); }
        }
    }

    pub fn reconnect_now(&self) {
        self.force_reconnect.store(true, Ordering::Relaxed);
        if let Some(sock) = self.active_sock.lock().ok().and_then(|g| g.clone()) {
            let _ = sock.shutdown(Shutdown::Both);
        }
        if !self.wake_event.is_invalid() && !self.wake_event.0.is_null() {
            unsafe { let _ = SetEvent(self.wake_event); }
        }
    }

    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::Relaxed);
        if !suspended {
            self.trigger_instant_check();
        }
    }

    /// Raw Win32 event handle signaled to wake IDLE immediately (e.g. on foreground/tab change).
    /// Callers MUST unregister this handle before dropping `ImapOtpWatcher`.
    pub fn wake_event_raw(&self) -> isize {
        self.wake_event.0 as isize
    }

    pub fn is_connected(&self) -> bool { self.connected.load(Ordering::Relaxed) }
}

impl Drop for ImapOtpWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.store(true, Ordering::Relaxed);
        if !self.stop_event.is_invalid() && !self.stop_event.0.is_null() {
            unsafe { let _ = SetEvent(self.stop_event); }
        }
        if !self.wake_event.is_invalid() && !self.wake_event.0.is_null() {
            unsafe { let _ = SetEvent(self.wake_event); }
        }
        if let Some(sock) = self.active_sock.lock().ok().and_then(|mut g| g.take()) {
            let _ = sock.shutdown(Shutdown::Both);
        }
        // Bounded 1.5s shutdown wait so Drop never blocks UI for 8s during TLS connect.
        let (lock, cv) = &*self.done;
        let finished = if let Ok(guard) = lock.lock() {
            cv.wait_timeout_while(guard, Duration::from_millis(1500), |f| !*f)
                .map(|(g, _)| *g)
                .unwrap_or(false)
        } else {
            false
        };
        if let Some(h) = self.worker.take() {
            if finished {
                let _ = h.join();
                unsafe {
                    if !self.wake_event.is_invalid() && !self.wake_event.0.is_null() {
                        let _ = CloseHandle(self.wake_event);
                    }
                    if !self.stop_event.is_invalid() && !self.stop_event.0.is_null() {
                        let _ = CloseHandle(self.stop_event);
                    }
                }
            } else {
                // Worker is still finishing connect/DNS; leak the two tiny event handles rather
                // than risking a use-after-close while WaitForMultipleObjects runs.
                drop(h);
            }
        }
    }
}

pub(super) fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe { let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0)); }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_watcher_loop(
    cfg: ImapConfig,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: Sender<ImapEvent>,
    stop: Arc<AtomicBool>,
    wake: Arc<AtomicBool>,
    force_reconnect: Arc<AtomicBool>,
    suspended: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    active_sock: Arc<Mutex<Option<Arc<TcpStream>>>>,
    stop_event: HANDLE,
    wake_event: HANDLE,
) {
    if let Err(reason) = is_imap_provider_available(&cfg.provider, &cfg.host) {
        let _ = tx.send(ImapEvent::Status { text: reason.into(), connected: false });
        post_notify(hwnd_raw, notify_msg);
        return;
    }
    let backoffs = [5u64, 15, 45, 120, 300];
    let mut attempt = 0usize;
    while !stop.load(Ordering::Relaxed) {
        force_reconnect.store(false, Ordering::Relaxed);
        let _ = tx.send(ImapEvent::Status {
            text: format!("Conectando IMAP ({})…", cfg.host),
            connected: false,
        });
        post_notify(hwnd_raw, notify_msg);
        let auth_rejected = match run_idle_session(
            &cfg, hwnd_raw, notify_msg, &tx, &stop, &wake, &force_reconnect, &suspended,
            &connected, &active_sock, &mut attempt, stop_event, wake_event,
        ) {
            Ok(()) => break,
            Err(err) => {
                connected.store(false, Ordering::Relaxed);
                if let Ok(mut g) = active_sock.lock() { *g = None; }
                let rejected = err.contains("Login IMAP rechazado")
                    || err.contains("caracteres de control inválidos");
                let _ = tx.send(ImapEvent::Status {
                    text: sanitize_err(&err, &cfg.password),
                    connected: false,
                });
                post_notify(hwnd_raw, notify_msg);
                rejected
            }
        };
        if force_reconnect.swap(false, Ordering::Relaxed) {
            attempt = 0;
            continue;
        }
        if auth_rejected {
            // Stop hammering the server on invalid credentials until user reconnects/updates them.
            break;
        }
        let wait_s = backoffs[attempt.min(backoffs.len() - 1)];
        attempt = attempt.saturating_add(1);
        for _ in 0..(wait_s * 5) {
            if stop.load(Ordering::Relaxed) || force_reconnect.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    connected.store(false, Ordering::Relaxed);
    if let Ok(mut g) = active_sock.lock() { *g = None; }
}
