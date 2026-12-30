//! WinRT toast text extraction, FNV-1a deduplication signatures, and scan helpers.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use windows::UI::Notifications::Management::UserNotificationListener;
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

use super::{post_notify, IncomingNotification, NotificationEvent};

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
    let body = if texts.len() > 1 { texts[1..].join(" · ") } else { String::new() };
    let sig_input = format!("{aumid}\0{app_name}\0{title}\0{body}");
    let sig = fnv1a_64(sig_input.as_bytes());
    Some((sig, IncomingNotification { aumid, app_name, title, body }))
}

pub(super) fn scan_all_notifications(
    listener: &UserNotificationListener,
    seen_sigs: &mut HashMap<u32, u64>,
    emit: bool,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<NotificationEvent>,
) {
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else { return };
    let Ok(list) = op.join() else { return };
    let count = list.Size().unwrap_or(0);
    let mut fresh_sigs = HashMap::with_capacity(count as usize);
    let mut emitted_any = false;
    for i in 0..count {
        let Ok(item) = list.GetAt(i) else { continue };
        let Ok(id) = item.Id() else { continue };
        let Some((sig, inc)) = extract_notification(&item) else { continue };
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

pub(super) fn fetch_notification_by_id(
    listener: &UserNotificationListener,
    id: u32,
    seen_sigs: &mut HashMap<u32, u64>,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<NotificationEvent>,
) {
    let Ok(item) = listener.GetNotification(id) else { return };
    let Some((sig, inc)) = extract_notification(&item) else { return };
    if seen_sigs.get(&id).copied() == Some(sig) {
        return;
    }
    if seen_sigs.len() > 400 {
        seen_sigs.clear();
    }
    seen_sigs.insert(id, sig);
    if !inc.app_name.eq_ignore_ascii_case("ailand") {
        let _ = tx.send(NotificationEvent::Incoming(inc));
        post_notify(hwnd_raw, notify_msg);
    }
}
