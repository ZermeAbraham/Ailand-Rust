//! WinRT `UserNotificationListener` service (opt-in; 0 threads / 0 MB when off).
//! Supports BOTH event-driven `NotificationChanged` (MSIX) AND a lightweight adaptive fallback
//! (`WaitForMultipleObjects`, 1.5s / 8s in games) so unpackaged Win32 EXEs NEVER miss an OTP!

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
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
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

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
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for NotificationService {}

impl NotificationService {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let wake_event = unsafe { CreateEventW(None, true, false, None).ok() }.or_else(|| {
            unsafe { let _ = CloseHandle(stop_event); }
            None
        })?;
        let stop_raw = stop_event.0 as isize;
        let wake_raw = wake_event.0 as isize;
        let suspended = Arc::new(AtomicBool::new(false));
        let sus_bg = Arc::clone(&suspended);
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ailand-notifs".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_listener_loop(
                    hwnd_raw,
                    notify_msg,
                    HANDLE(stop_raw as *mut _),
                    HANDLE(wake_raw as *mut _),
                    sus_bg,
                    tx,
                );
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok()?;
        Some(Self {
            rx,
            stop_event,
            wake_event,
            suspended,
            worker: Some(worker),
        })
    }

    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::Relaxed);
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

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn extract_notification(notif: &UserNotification) -> Option<(u64, IncomingNotification)> {
    let (aumid, app_name) = notif
        .AppInfo()
        .map(|a| {
            let id = a.AppUserModelId().map(|s| s.to_string()).unwrap_or_default();
            let name = a
                .DisplayInfo()
                .and_then(|d| d.DisplayName())
                .map(|s| s.to_string())
                .unwrap_or_else(|_| "Sistema".into());
            (id, name)
        })
        .unwrap_or_else(|_| (String::new(), "Sistema".into()));

    let visual = notif.Notification().ok()?.Visual().ok()?;
    let mut texts: Vec<String> = Vec::new();
    if let Ok(binding_name) = KnownNotificationBindings::ToastGeneric() {
        if let Ok(binding) = visual.GetBinding(&binding_name) {
            if let Ok(elems) = binding.GetTextElements() {
                let count = elems.Size().unwrap_or(0);
                for i in 0..count {
                    if let Ok(t) = elems.GetAt(i).and_then(|e| e.Text()) {
                        let s = t.to_string();
                        let trim = s.trim();
                        if !trim.is_empty() && texts.last().map(String::as_str) != Some(trim) {
                            texts.push(trim.to_string());
                        }
                    }
                }
            }
        }
    }
    if texts.is_empty() {
        if let Ok(bindings) = visual.Bindings() {
            let b_count = bindings.Size().unwrap_or(0);
            for bi in 0..b_count {
                if let Ok(binding) = bindings.GetAt(bi) {
                    if let Ok(elems) = binding.GetTextElements() {
                        let count = elems.Size().unwrap_or(0);
                        for i in 0..count {
                            if let Ok(t) = elems.GetAt(i).and_then(|e| e.Text()) {
                                let s = t.to_string();
                                let trim = s.trim();
                                if !trim.is_empty() && texts.last().map(String::as_str) != Some(trim) {
                                    texts.push(trim.to_string());
                                }
                            }
                        }
                        if !texts.is_empty() {
                            break;
                        }
                    }
                }
            }
        }
    }
    if texts.is_empty() {
        return None;
    }
    let title = texts[0].clone();
    let body = if texts.len() > 1 {
        texts[1..].join(" · ")
    } else {
        String::new()
    };
    let sig_input = format!("{aumid}\0{app_name}\0{title}\0{body}");
    let sig = fnv1a_64(sig_input.as_bytes());
    Some((
        sig,
        IncomingNotification {
            aumid,
            app_name,
            title,
            body,
        },
    ))
}

fn scan_all_notifications(
    listener: &UserNotificationListener,
    seen_sigs: &mut HashMap<u32, u64>,
    emit: bool,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<NotificationEvent>,
) {
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else {
        return;
    };
    let Ok(list) = op.join() else {
        return;
    };
    let count = list.Size().unwrap_or(0);
    let mut fresh_sigs = HashMap::with_capacity(count as usize);
    let mut emitted_any = false;
    for i in 0..count {
        let Ok(item) = list.GetAt(i) else { continue };
        let Ok(id) = item.Id() else { continue };
        let Some((sig, inc)) = extract_notification(&item) else {
            continue;
        };
        fresh_sigs.insert(id, sig);
        if seen_sigs.get(&id).copied() == Some(sig) {
            continue;
        }
        seen_sigs.insert(id, sig);
        if emit && !inc.app_name.eq_ignore_ascii_case("ailand") {
            let _ = tx.send(NotificationEvent::Incoming(inc));
            emitted_any = true;
        }
    }
    if seen_sigs.len() > 400 {
        *seen_sigs = fresh_sigs;
    }
    if emitted_any {
        post_notify(hwnd_raw, notify_msg);
    }
}

fn run_listener_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    wake_event: HANDLE,
    suspended: Arc<AtomicBool>,
    tx: Sender<NotificationEvent>,
) {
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
            access = op
                .join()
                .unwrap_or(UserNotificationListenerAccessStatus::Denied);
        }
    }
    if access != UserNotificationListenerAccessStatus::Allowed {
        let _ = tx.send(NotificationEvent::AccessStatus("Denegado".into()));
        let _ = tx.send(NotificationEvent::Status(
            "Permiso denegado (Privacidad → Notificaciones)".into(),
        ));
        post_notify(hwnd_raw, notify_msg);
        return;
    }

    let _ = tx.send(NotificationEvent::AccessStatus("Concedido".into()));
    let mut seen_sigs: HashMap<u32, u64> = HashMap::new();
    // Seed existing Action Center notifications without spamming on startup.
    scan_all_notifications(&listener, &mut seen_sigs, false, hwnd_raw, notify_msg, &tx);

    let wake_raw = wake_event.0 as isize;
    let token = listener
        .NotificationChanged(&TypedEventHandler::<
            UserNotificationListener,
            UserNotificationChangedEventArgs,
        >::new(move |_sender_opt, args_opt| {
            if let Some(args) = args_opt.as_ref() {
                if args.ChangeKind().ok() == Some(UserNotificationChangedKind::Added) {
                    unsafe {
                        let _ = SetEvent(HANDLE(wake_raw as *mut _));
                    }
                }
            }
            Ok(())
        }))
        .ok();

    let mode_msg = if token.is_some() {
        "Notificaciones WinRT activas (eventos + respaldo)"
    } else {
        "Notificaciones WinRT activas (modo Win32 sin MSIX)"
    };
    let _ = tx.send(NotificationEvent::Status(mode_msg.into()));
    post_notify(hwnd_raw, notify_msg);

    // Hybrid event + lightweight unpackaged fallback (1.5s active, 8s during games).
    let handles = [stop_event, wake_event];
    loop {
        let wait_ms = if suspended.load(Ordering::Relaxed) {
            8_000
        } else {
            1_500
        };
        let res = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        unsafe {
            let _ = ResetEvent(wake_event);
        }
        if !suspended.load(Ordering::Relaxed) {
            scan_all_notifications(&listener, &mut seen_sigs, true, hwnd_raw, notify_msg, &tx);
        }
    }

    if let Some(tok) = token {
        let _ = listener.RemoveNotificationChanged(tok);
    }
}
