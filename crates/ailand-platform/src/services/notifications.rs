//! Zero-polling WinRT `UserNotificationListener` service (opt-in; 0 threads / 0 MB when off).
//! Captures new toast notifications via `TypedEventHandler` and forwards them for OTP & display.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, UserNotification,
    UserNotificationChangedEventArgs, UserNotificationChangedKind,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug, Clone)]
pub struct IncomingNotification {
    pub app_name: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub enum NotificationEvent {
    Status(String),
    Incoming(IncomingNotification),
}

pub struct NotificationService {
    rx: Receiver<NotificationEvent>,
    stop_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for NotificationService {}

impl NotificationService {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ailand-notifs".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_listener_loop(hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok()?;
        Some(Self {
            rx,
            stop_event,
            worker: Some(worker),
        })
    }

    pub fn drain(&self) -> Vec<NotificationEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for NotificationService {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.stop_event);
        }
    }
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                msg,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn extract_notification(notif: &UserNotification) -> Option<IncomingNotification> {
    let app_name = notif
        .AppInfo()
        .and_then(|a| a.DisplayInfo())
        .and_then(|d| d.DisplayName())
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "Sistema".into());
    let binding_name = KnownNotificationBindings::ToastGeneric().ok()?;
    let visual = notif.Notification().ok()?.Visual().ok()?;
    let binding = visual.GetBinding(&binding_name).ok()?;
    let texts = binding.GetTextElements().ok()?;
    let count = texts.Size().ok()?;
    if count == 0 {
        return None;
    }
    let title = texts
        .GetAt(0)
        .and_then(|e| e.Text())
        .map(|s| s.to_string())
        .unwrap_or_default();
    let mut body_parts = Vec::new();
    for i in 1..count {
        if let Ok(t) = texts.GetAt(i).and_then(|e| e.Text()) {
            let s = t.to_string();
            if !s.trim().is_empty() {
                body_parts.push(s);
            }
        }
    }
    let body = body_parts.join(" · ");
    if title.trim().is_empty() && body.trim().is_empty() {
        return None;
    }
    Some(IncomingNotification {
        app_name,
        title,
        body,
    })
}

fn run_listener_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    tx: Sender<NotificationEvent>,
) {
    let Ok(listener) = UserNotificationListener::Current() else {
        let _ = tx.send(NotificationEvent::Status("UserNotificationListener no disponible".into()));
        post_notify(hwnd_raw, notify_msg);
        return;
    };

    let mut access = listener
        .GetAccessStatus()
        .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
    if access == UserNotificationListenerAccessStatus::Unspecified {
        if let Ok(op) = listener.RequestAccessAsync() {
            access = op
                .join()
                .unwrap_or(UserNotificationListenerAccessStatus::Denied);
        }
    }
    if access != UserNotificationListenerAccessStatus::Allowed {
        let _ = tx.send(NotificationEvent::Status(
            "Permiso denegado (Privacidad → Notificaciones)".into(),
        ));
        post_notify(hwnd_raw, notify_msg);
        return;
    }

    // Seed seen IDs so existing Action Center notifications do not spam on startup.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(HashSet::<u32>::new()));
    if let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) {
        if let Ok(list) = op.join() {
            if let Ok(mut g) = seen.lock() {
                let n = list.Size().unwrap_or(0);
                for i in 0..n {
                    if let Ok(item) = list.GetAt(i) {
                        if let Ok(id) = item.Id() {
                            g.insert(id);
                        }
                    }
                }
            }
        }
    }

    let tx_cb = tx.clone();
    let seen_cb = std::sync::Arc::clone(&seen);
    let token = listener.NotificationChanged(&TypedEventHandler::<
        UserNotificationListener,
        UserNotificationChangedEventArgs,
    >::new(move |sender_opt, args_opt| {
        let (Some(sender), Some(args)) = (sender_opt.as_ref(), args_opt.as_ref()) else {
            return Ok(());
        };
        let Ok(kind) = args.ChangeKind() else {
            return Ok(());
        };
        if kind != UserNotificationChangedKind::Added {
            return Ok(());
        }
        let Ok(id) = args.UserNotificationId() else {
            return Ok(());
        };
        let is_new = seen_cb.lock().map(|mut g| g.insert(id)).unwrap_or(false);
        if !is_new {
            return Ok(());
        }
        if let Ok(notif) = sender.GetNotification(id) {
            if let Some(inc) = extract_notification(&notif) {
                let _ = tx_cb.send(NotificationEvent::Incoming(inc));
                post_notify(hwnd_raw, notify_msg);
            }
        }
        Ok(())
    }));

    let Ok(tok) = token else {
        let _ = tx.send(NotificationEvent::Status("No se pudo suscribir a notificaciones".into()));
        post_notify(hwnd_raw, notify_msg);
        return;
    };

    let _ = tx.send(NotificationEvent::Status("Notificaciones WinRT activas".into()));
    post_notify(hwnd_raw, notify_msg);

    // Block in kernel wait until Drop signals `stop_event` — 0% CPU at idle!
    unsafe {
        let res = WaitForSingleObject(stop_event, INFINITE);
        let _ = res == WAIT_OBJECT_0;
    }
    let _ = listener.RemoveNotificationChanged(tok);
}
