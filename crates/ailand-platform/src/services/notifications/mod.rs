//! Notification reader service (opt-in; 0 threads / 0 MB when off).
//! Prefers passive read-only `wpndatabase.db` + `ReadDirectoryChangesW` (zero COM polling)
//! and falls back cleanly to WinRT `UserNotificationListener` only if unavailable.

mod extract;
mod wpn_db;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{UserNotificationChangedEventArgs, UserNotificationChangedKind};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use self::extract::{fetch_notification_by_id, scan_all_notifications};

#[derive(Debug, Clone)]
pub struct IncomingNotification {
    pub aumid: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub enum NotificationEvent {
    Status(String),
    AccessStatus(String),
    Incoming(IncomingNotification),
}

pub struct NotificationService {
    rx: Receiver<NotificationEvent>,
    stop_event: HANDLE,
    wake_event: HANDLE,
    suspended: Arc<AtomicBool>,
    fast_poll: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for NotificationService {}

impl NotificationService {
    pub fn start(hwnd_raw: isize, notify_msg: u32, fast_poll_enabled: bool) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let wake_event = unsafe { CreateEventW(None, true, false, None).ok() }.or_else(|| {
            unsafe { let _ = CloseHandle(stop_event); }
            None
        })?;
        let stop_raw = stop_event.0 as isize;
        let wake_raw = wake_event.0 as isize;
        let suspended = Arc::new(AtomicBool::new(false));
        let fast_poll = Arc::new(AtomicBool::new(fast_poll_enabled));
        let sus_bg = Arc::clone(&suspended);
        let fp_bg = Arc::clone(&fast_poll);
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("ailand-notifs".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_listener_loop(
                    hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), HANDLE(wake_raw as *mut _),
                    sus_bg, fp_bg, tx,
                );
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(wake_event);
                    let _ = CloseHandle(stop_event);
                }
                return None;
            }
        };
        Some(Self { rx, stop_event, wake_event, suspended, fast_poll, worker: Some(worker) })
    }

    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::Relaxed);
        unsafe { let _ = SetEvent(self.wake_event); }
    }

    pub fn set_fast_poll(&self, enabled: bool) {
        self.fast_poll.store(enabled, Ordering::Relaxed);
        unsafe { let _ = SetEvent(self.wake_event); }
    }

    pub fn drain(&self) -> Vec<NotificationEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for NotificationService {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
            let _ = SetEvent(self.wake_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.wake_event);
            let _ = CloseHandle(self.stop_event);
        }
    }
}

pub(super) fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn run_listener_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    wake_event: HANDLE,
    suspended: Arc<AtomicBool>,
    fast_poll: Arc<AtomicBool>,
    tx: Sender<NotificationEvent>,
) {
    // Prefer passive read-only wpndatabase.db (zero 250 ms WinRT COM polling!).
    if wpn_db::run_wpndb_loop(hwnd_raw, notify_msg, stop_event, wake_event, &suspended, &tx) {
        return;
    }

    let Ok(listener) = UserNotificationListener::Current() else {
        let _ = tx.send(NotificationEvent::AccessStatus("No disponible".into()));
        let _ = tx.send(NotificationEvent::Status("UserNotificationListener no disponible".into()));
        post_notify(hwnd_raw, notify_msg);
        return;
    };

    let mut access = listener
        .GetAccessStatus()
        .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
    if access == UserNotificationListenerAccessStatus::Unspecified {
        if let Ok(op) = listener.RequestAccessAsync() {
            access = op.join().unwrap_or(UserNotificationListenerAccessStatus::Denied);
        }
    }
    if access != UserNotificationListenerAccessStatus::Allowed {
        let _ = tx.send(NotificationEvent::AccessStatus("Denegado".into()));
        let _ = tx.send(NotificationEvent::Status("Permiso denegado (Privacidad → Notificaciones)".into()));
        post_notify(hwnd_raw, notify_msg);
        return;
    }

    let _ = tx.send(NotificationEvent::AccessStatus("Concedido".into()));
    let mut seen_sigs: HashMap<u32, u64> = HashMap::new();
    scan_all_notifications(&listener, &mut seen_sigs, false, hwnd_raw, notify_msg, &tx);

    let pending_ids: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let pending_cb = Arc::clone(&pending_ids);
    let wake_raw = wake_event.0 as isize;
    let token = listener
        .NotificationChanged(&TypedEventHandler::<
            UserNotificationListener,
            UserNotificationChangedEventArgs,
        >::new(move |_sender_opt, args_opt| {
            if let Some(args) = args_opt.as_ref() {
                if args.ChangeKind().ok() == Some(UserNotificationChangedKind::Added) {
                    if let Ok(nid) = args.UserNotificationId() {
                        if let Ok(mut q) = pending_cb.lock() {
                            if q.len() < 64 { q.push(nid); }
                        }
                    }
                    unsafe { let _ = SetEvent(HANDLE(wake_raw as *mut _)); }
                }
            }
            Ok(())
        }))
        .ok();

    let mode_msg = if token.is_some() {
        "Notificaciones WinRT activas (eventos 0 Hz)"
    } else {
        "Notificaciones WinRT activas (modo Win32 rápido)"
    };
    let _ = tx.send(NotificationEvent::Status(mode_msg.into()));
    post_notify(hwnd_raw, notify_msg);

    let handles = [stop_event, wake_event];
    loop {
        let wait_ms = if token.is_some() {
            INFINITE
        } else if suspended.load(Ordering::Relaxed) {
            8_000
        } else if fast_poll.load(Ordering::Relaxed) {
            250
        } else {
            1_500
        };
        let res = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        unsafe { let _ = ResetEvent(wake_event); }
        if suspended.load(Ordering::Relaxed) {
            if let Ok(mut q) = pending_ids.lock() { q.clear(); }
            continue;
        }
        if token.is_some() {
            let ids: Vec<u32> = pending_ids.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
            if ids.is_empty() { continue; }
            for nid in ids {
                fetch_notification_by_id(&listener, nid, &mut seen_sigs, hwnd_raw, notify_msg, &tx);
            }
        } else {
            scan_all_notifications(&listener, &mut seen_sigs, true, hwnd_raw, notify_msg, &tx);
        }
    }

    if let Some(tok) = token {
        let _ = listener.RemoveNotificationChanged(tok);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn notification_service_drop_completes_without_deadlock() {
        let svc = NotificationService::start(0, 0, true).expect("start notification service");
        std::thread::sleep(Duration::from_millis(150));
        let t0 = Instant::now();
        drop(svc);
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "NotificationService::drop took too long: {:?}",
            t0.elapsed()
        );
    }
}
