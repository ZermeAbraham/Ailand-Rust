//! IMAP IDLE session loop, adaptive browser/login window, and protocol tests.

use std::collections::HashSet;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, ResetEvent, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

use super::protocol::{
    fetch_new_uids_since, fetch_seq_range_combined, fetch_uid_combined, has_recent_positive,
    line_has_fetch, line_is_bye, parse_exists_count, read_until_tag, search_new_uids,
    send_login_and_examine,
};
use super::tls::{SchannelStream, WaitOutcome};
use super::{post_notify, ImapConfig, ImapEvent};

const IDLE_RENEW_SEC: u64 = 780;
const IDLE_BROWSER_SEC: u64 = 4;
const IDLE_LOGIN_SEC: u64 = 2;
const LOOKBACK_UIDS: u32 = 10;
const LOOKBACK_MAX_AGE_SEC: i64 = 600;

fn maybe_shrink_buf(buf: &mut Vec<u8>) {
    if buf.is_empty() && buf.capacity() > 16_384 {
        buf.shrink_to(8_192);
    }
}

const BROWSER_EXES: &[&str] = &[
    "brave.exe", "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "vivaldi.exe", "arc.exe",
];

// Fast IDLE renewal ONLY while a login/verification/mail window (2 s) or browser (4 s) is focused;
// stays at 13 min (780 s) idle in desktop/games/IDEs and wakes instantly on foreground change.
const OTP_TITLE_HINTS: &[&str] = &[
    "2fa", "mfa", "otp", "two-factor", "two factor", "verification", "verify",
    "verificar", "verificación", "verificacion", "doble factor", "login", "log in",
    "sign in", "sign-in", "signin", "iniciar sesión", "iniciar sesion", "acceder",
    "confirm", "security", "seguridad", "passcode", "código", "codigo", "steam guard",
    "checkout", "campus", "uveg", "auth", "gmail", "outlook", "mail", "correo",
];

fn compute_idle_window_sec() -> u64 {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return IDLE_RENEW_SEC;
        }
        let mut title_buf = [0u16; 160];
        let tlen = GetWindowTextW(hwnd, &mut title_buf);
        if tlen > 0 {
            let title = String::from_utf16_lossy(&title_buf[..tlen as usize]).to_lowercase();
            if OTP_TITLE_HINTS.iter().any(|h| title.contains(h)) {
                return IDLE_LOGIN_SEC;
            }
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            if let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut path_buf = [0u16; 512];
                let mut len = path_buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    proc_h,
                    PROCESS_NAME_WIN32,
                    PWSTR(path_buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok();
                let _ = CloseHandle(proc_h);
                if ok && len > 0 {
                    let full = String::from_utf16_lossy(&path_buf[..len as usize]).to_lowercase();
                    if let Some(exe) = full.rsplit('\\').next() {
                        if BROWSER_EXES.contains(&exe) {
                            return IDLE_BROWSER_SEC;
                        }
                    }
                }
            }
        }
    }
    IDLE_RENEW_SEC
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct IdleSignal {
    pub triggered: bool,
    pub max_exists: Option<u32>,
}

fn wait_idle_ack(
    stream: &mut SchannelStream,
    idle_tag: &str,
    buf: &mut Vec<u8>,
) -> Result<IdleSignal, String> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let tag_prefix = format!("{idle_tag} ");
    let mut sig = IdleSignal::default();
    loop {
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let s = String::from_utf8_lossy(&line);
            if s.starts_with('+') {
                return Ok(sig);
            }
            if s.starts_with(&tag_prefix) {
                return Err("El servidor IMAP rechazó el comando IDLE".into());
            }
            if let Some(ex) = parse_exists_count(&s) {
                sig.triggered = true;
                sig.max_exists = Some(sig.max_exists.map_or(ex, |m| m.max(ex)));
            } else if has_recent_positive(&s) || line_has_fetch(&s) {
                sig.triggered = true;
            }
        }
        if Instant::now() >= deadline {
            return Err("El servidor IMAP no confirmó IDLE con '+'".into());
        }
        let _ = stream.read_some(buf)?;
    }
}

pub(super) fn drain_idle_lines_for_event(buf: &mut Vec<u8>) -> Result<IdleSignal, String> {
    let mut sig = IdleSignal::default();
    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buf.drain(..=pos).collect();
        let text = String::from_utf8_lossy(&line);
        if line_is_bye(&text) {
            return Err("Servidor IMAP envió BYE".into());
        }
        if let Some(ex) = parse_exists_count(&text) {
            sig.triggered = true;
            sig.max_exists = Some(sig.max_exists.map_or(ex, |m| m.max(ex)));
        } else if has_recent_positive(&text) || line_has_fetch(&text) {
            sig.triggered = true;
        }
    }
    Ok(sig)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_idle_session(
    cfg: &ImapConfig,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<ImapEvent>,
    stop: &Arc<AtomicBool>,
    wake: &Arc<AtomicBool>,
    force_reconnect: &Arc<AtomicBool>,
    suspended: &Arc<AtomicBool>,
    connected: &Arc<AtomicBool>,
    active_sock: &Arc<Mutex<Option<Arc<TcpStream>>>>,
    attempt: &mut usize,
    stop_event: HANDLE,
    wake_event: HANDLE,
) -> Result<(), String> {
    let mut stream = SchannelStream::connect(cfg.host.trim(), cfg.port, 8_000)?;
    if let Ok(mut g) = active_sock.lock() {
        *g = Some(stream.tcp_handle());
    }
    let mut buf = Vec::with_capacity(8192);
    let mb = send_login_and_examine(&mut stream, cfg, &mut buf)?;
    *attempt = 0;
    connected.store(true, Ordering::Relaxed);
    let _ = tx.send(ImapEvent::Status {
        text: format!("IMAP IDLE activo ({})", cfg.host),
        connected: true,
    });
    post_notify(hwnd_raw, notify_msg);

    let uidvalidity = mb.uidvalidity as u64;
    let mut last_exists = mb.exists;
    let mut last_uid = match (cfg.initial_uidvalidity, cfg.initial_last_uid) {
        (Some(uv), Some(lu)) if uv == uidvalidity && uidvalidity != 0 && lu > 0 => {
            (lu as u32).min(mb.uidnext.saturating_sub(1))
        }
        _ => mb.uidnext.saturating_sub(1),
    };
    let mut seen_uids: HashSet<u32> = HashSet::new();
    let mut seq = 10u32;

    if mb.uidnext.saturating_sub(1) > last_uid && !suspended.load(Ordering::Relaxed) {
        let gap_uids = search_new_uids(&mut stream, &mut buf, &mut seq, last_uid)?;
        let skip = gap_uids.len().saturating_sub(5);
        for uid in gap_uids.into_iter().skip(skip) {
            last_uid = last_uid.max(uid);
            seen_uids.insert(uid);
            if let Ok(Some(mail)) =
                fetch_uid_combined(&mut stream, &mut buf, &mut seq, uid, Some(LOOKBACK_MAX_AGE_SEC))
            {
                let _ = tx.send(ImapEvent::EmailArrived {
                    uid: if mail.uid > 0 { mail.uid } else { uid },
                    source: mail.source,
                    subject: mail.subject,
                    body: mail.body,
                    message_id: mail.message_id,
                    is_seen: mail.is_seen,
                    magic_link: mail.magic_link,
                });
                post_notify(hwnd_raw, notify_msg);
            }
        }
    } else if last_uid > 0 && !suspended.load(Ordering::Relaxed) {
        let start = last_uid.saturating_sub(LOOKBACK_UIDS.saturating_sub(1)).max(1);
        if let Ok(existing) =
            search_new_uids(&mut stream, &mut buf, &mut seq, start.saturating_sub(1))
        {
            let skip = existing.len().saturating_sub(5);
            for uid in existing.into_iter().skip(skip) {
                seen_uids.insert(uid);
                if let Ok(Some(mail)) =
                    fetch_uid_combined(&mut stream, &mut buf, &mut seq, uid, Some(LOOKBACK_MAX_AGE_SEC))
                {
                    let _ = tx.send(ImapEvent::EmailArrived {
                        uid: if mail.uid > 0 { mail.uid } else { uid },
                        source: mail.source,
                        subject: mail.subject,
                        body: mail.body,
                        message_id: mail.message_id,
                        is_seen: mail.is_seen,
                        magic_link: mail.magic_link,
                    });
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        }
    }
    if uidvalidity != 0 {
        let _ = tx.send(ImapEvent::CursorUpdated {
            uidvalidity,
            last_uid: last_uid as u64,
        });
        post_notify(hwnd_raw, notify_msg);
    }
    maybe_shrink_buf(&mut buf);

    stream.set_read_timeout(Some(Duration::from_secs(4)));
    let mut followups: Vec<Instant> = Vec::new();

    while !stop.load(Ordering::Relaxed) && !force_reconnect.load(Ordering::Relaxed) {
        seq = seq.wrapping_add(1);
        let idle_tag = format!("I{seq}");
        let mut sig = drain_idle_lines_for_event(&mut buf)?;
        maybe_shrink_buf(&mut buf);
        stream.write_all(format!("{idle_tag} IDLE\r\n").as_bytes())?;
        let ack_sig = wait_idle_ack(&mut stream, &idle_tag, &mut buf)?;
        if ack_sig.triggered {
            sig.triggered = true;
        }
        if let Some(ex) = ack_sig.max_exists {
            sig.max_exists = Some(sig.max_exists.map_or(ex, |m| m.max(ex)));
        }
        let idle_started = Instant::now();

        while !stop.load(Ordering::Relaxed) && !force_reconnect.load(Ordering::Relaxed) {
            let drained = drain_idle_lines_for_event(&mut buf)?;
            if drained.triggered {
                sig.triggered = true;
            }
            if let Some(ex) = drained.max_exists {
                sig.max_exists = Some(sig.max_exists.map_or(ex, |m| m.max(ex)));
            }
            if sig.triggered {
                break;
            }
            if wake.swap(false, Ordering::Relaxed) {
                unsafe { let _ = ResetEvent(wake_event); }
                let now = Instant::now();
                followups = vec![
                    now + Duration::from_millis(200),
                    now + Duration::from_millis(800),
                    now + Duration::from_millis(1800),
                ];
                sig.triggered = true;
                break;
            }
            let now = Instant::now();
            if let Some(&next_f) = followups.first() {
                if now >= next_f {
                    followups.remove(0);
                    sig.triggered = true;
                    break;
                }
            }
            let max_win = compute_idle_window_sec();
            let elapsed_ms = idle_started.elapsed().as_millis() as u64;
            let win_ms = max_win.saturating_mul(1000);
            if elapsed_ms >= win_ms {
                sig.triggered = max_win < IDLE_RENEW_SEC;
                break;
            }
            // Full 13-min sleep in non-browser idle (0% polling); 1s cap only while in browser/login.
            let mut wait_ms = if max_win == IDLE_RENEW_SEC {
                (win_ms - elapsed_ms).min(IDLE_RENEW_SEC * 1000) as u32
            } else {
                (win_ms - elapsed_ms).min(1_000) as u32
            };
            if let Some(&next_f) = followups.first() {
                wait_ms = wait_ms.min((next_f.saturating_duration_since(now).as_millis() as u32).max(20));
            }
            if stream.has_pending_encrypted() {
                let _ = stream.read_some(&mut buf)?;
                continue;
            }
            match stream.wait_readable_or_events(wake_event, stop_event, wait_ms.max(20)) {
                WaitOutcome::Readable => {
                    let _ = stream.read_some(&mut buf)?;
                }
                WaitOutcome::Closed => return Err("Conexión IMAP cerrada por el servidor".into()),
                WaitOutcome::WakeOrStop => {
                    if !wake.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                        unsafe { let _ = ResetEvent(wake_event); }
                    }
                }
                WaitOutcome::Timeout => {}
            }
        }

        stream.write_all(b"DONE\r\n")?;
        let done_resp = read_until_tag(&mut stream, &idle_tag, &mut buf, 6)?;
        if let Some(ex) = parse_exists_count(&done_resp) {
            sig.max_exists = Some(sig.max_exists.map_or(ex, |m| m.max(ex)));
        }
        if sig.max_exists.is_some_and(|ex| ex > last_exists) {
            sig.triggered = true;
        }
        if stop.load(Ordering::Relaxed) {
            let _ = stream.write_all(b"Z9 LOGOUT\r\n");
            return Ok(());
        }
        if force_reconnect.load(Ordering::Relaxed) {
            return Err("Reconectando tras suspensión…".into());
        }
        if suspended.load(Ordering::Relaxed) || !sig.triggered {
            if let Some(ex) = sig.max_exists {
                last_exists = ex;
            }
            continue;
        }

        let prev_last_uid = last_uid;
        let mut fetched_fast = false;
        if let Some(ex) = sig.max_exists {
            if ex > last_exists && ex > 0 {
                let start_seq = last_exists.saturating_add(1).max(ex.saturating_sub(2));
                if let Ok(items) = fetch_seq_range_combined(&mut stream, &mut buf, &mut seq, start_seq, ex) {
                    for mail in items {
                        if mail.uid > 0 && seen_uids.contains(&mail.uid) {
                            continue;
                        }
                        if mail.uid > 0 {
                            last_uid = last_uid.max(mail.uid);
                            if seen_uids.len() > 512 {
                                seen_uids.clear();
                            }
                            seen_uids.insert(mail.uid);
                        }
                        fetched_fast = true;
                        followups.clear();
                        let _ = tx.send(ImapEvent::EmailArrived {
                            uid: mail.uid,
                            source: mail.source,
                            subject: mail.subject,
                            body: mail.body,
                            message_id: mail.message_id,
                            is_seen: mail.is_seen,
                            magic_link: mail.magic_link,
                        });
                        post_notify(hwnd_raw, notify_msg);
                    }
                }
            }
            last_exists = ex;
        }

        // Single 1-RTT UID check (~40 ms) on every triggered wake/browser renewal when EXISTS didn't already fetch.
        if !fetched_fast {
            let mut new_uids = fetch_new_uids_since(&mut stream, &mut buf, &mut seq, last_uid)?;
            new_uids.retain(|u| !seen_uids.contains(u));
            if !new_uids.is_empty() {
                followups.clear();
            }
            let skip = new_uids.len().saturating_sub(5);
            for uid in new_uids.into_iter().skip(skip) {
                last_uid = last_uid.max(uid);
                if seen_uids.len() > 512 {
                    seen_uids.clear();
                }
                seen_uids.insert(uid);
                if let Some(mail) =
                    fetch_uid_combined(&mut stream, &mut buf, &mut seq, uid, None)?
                {
                    let _ = tx.send(ImapEvent::EmailArrived {
                        uid: if mail.uid > 0 { mail.uid } else { uid },
                        source: mail.source,
                        subject: mail.subject,
                        body: mail.body,
                        message_id: mail.message_id,
                        is_seen: mail.is_seen,
                        magic_link: mail.magic_link,
                    });
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        }
        if last_uid > prev_last_uid && uidvalidity != 0 {
            let _ = tx.send(ImapEvent::CursorUpdated {
                uidvalidity,
                last_uid: last_uid as u64,
            });
            post_notify(hwnd_raw, notify_msg);
        }
        maybe_shrink_buf(&mut buf);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imap::mime::extract_email_message;
    use crate::imap::protocol::{find_complete_tag_line_end, parse_bracket_u32, parse_search_uids};
    use ailand_core::diagnose_otp_extraction;

    #[test]
    fn parses_uidvalidity_uidnext_and_filters_search_uids() {
        let ex = "* 41218 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 1] UIDs valid.\r\n* OK [UIDNEXT 42082] Predicted next UID.\r\nA2 OK Success\r\n";
        assert_eq!(parse_bracket_u32(ex, "UIDVALIDITY"), Some(1));
        assert_eq!(parse_bracket_u32(ex, "UIDNEXT"), Some(42082));
        assert_eq!(parse_exists_count(ex), Some(41218));
        assert!(!has_recent_positive(ex));
        assert!(has_recent_positive("* 1 RECENT\r\n"));
        assert!(parse_search_uids("* SEARCH 42081\r\nS1 OK\r\n", 42081).is_empty());
        assert_eq!(parse_search_uids("* SEARCH 42082 42083 42082\r\nS2 OK\r\n", 42081), vec![42082, 42083]);
    }

    #[test]
    fn reversed_gmail_fetch_parses_uid_after_large_body() {
        use crate::imap::protocol::parse_fetch_uid_from_block;
        let padding = "x".repeat(2048);
        let body = format!("<div>Tu codigo es 123456 {padding}</div>");
        let raw = format!(
            "* 41220 FETCH (BODY[TEXT]<0> {{{}}}\r\n{body} UID 42999 INTERNALDATE \"27-Dec-2026 20:58:39 +0000\")\r\n",
            body.len()
        );
        assert_eq!(parse_fetch_uid_from_block(raw.as_bytes()), Some(42999));

        // Body containing fake "UID 99999" inside literal must be ignored.
        let fake_body = "<div>UID 99999 is not the real uid</div>";
        let raw_spoof = format!(
            "* 41221 FETCH (BODY[TEXT]<0> {{{}}}\r\n{fake_body} UID 43001)\r\n",
            fake_body.len()
        );
        assert_eq!(parse_fetch_uid_from_block(raw_spoof.as_bytes()), Some(43001));
    }

    #[test]
    fn end_to_end_gmail_reversed_order_extracts_otp() {
        let body = "<html><body><div>Tu c=C3=B3digo de verificaci=C3=B3n para iniciar sesi=C3=B3n es: <b>908172</b></div></body></html>";
        let hdr = "From: Portal <noreply@example.edu>\r\nSubject: Verificacion\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
        let raw = format!(
            "* 41220 FETCH (UID 42083 INTERNALDATE \"27-Dec-2026 20:58:39 +0000\" BODY[TEXT]<0> {{{}}}\r\n{body} BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{hdr})\r\nF1 OK\r\n",
            body.len(),
            hdr.len()
        );
        let msg = extract_email_message(raw.as_bytes());
        let (code, reason) = diagnose_otp_extraction("imap_email", &format!("{} {}", msg.subject, msg.body), false);
        assert_eq!(code, Some("908172".into()), "reason={reason} body={}", msg.body);
    }

    #[test]
    fn find_complete_tag_line_rejects_partial_tag_line() {
        assert_eq!(find_complete_tag_line_end(b"* 1 EXISTS\r\nA1 OK", "A1"), None);
        assert_eq!(find_complete_tag_line_end(b"* 1 EXISTS\r\nA1 OK Success\r\n", "A1"), Some(27));
        assert_eq!(find_complete_tag_line_end(b"A1 OK\n", "A1"), Some(6));
    }

    #[test]
    fn drain_idle_lines_catches_coalesced_exists_and_bye() {
        let mut b = b"* 5 EXISTS\r\n* 0 RECENT\r\n".to_vec();
        assert_eq!(
            drain_idle_lines_for_event(&mut b),
            Ok(IdleSignal {
                triggered: true,
                max_exists: Some(5),
            })
        );
        assert!(b.is_empty());
        let mut bye = b"* BYE shutting down\r\n".to_vec();
        assert!(drain_idle_lines_for_event(&mut bye).is_err());
    }

    #[test]
    fn split_fetch_blocks_respects_literals() {
        use crate::imap::protocol::split_fetch_blocks;
        let fake_inner = "* 99 FETCH (spoof)\r\n";
        let resp = format!(
            "* 10 FETCH (UID 100 BODY[TEXT] {{{}}}\r\n{fake_inner})\r\n* 11 FETCH (UID 101 BODY[TEXT] {{2}}\r\nhi)\r\nF1 OK\r\n",
            fake_inner.len()
        );
        let blocks = split_fetch_blocks(resp.as_bytes());
        assert_eq!(blocks.len(), 2);
        assert!(String::from_utf8_lossy(blocks[0]).contains("UID 100"));
        assert!(String::from_utf8_lossy(blocks[1]).contains("UID 101"));
    }

    #[test]
    fn imap_quote_rejects_control_chars_and_tag_scan_skips_literals() {
        use crate::imap::protocol::imap_quote;
        assert!(imap_quote("user@example.com").is_ok());
        assert!(imap_quote("bad\r\nA2 LOGOUT").is_err());
        assert!(imap_quote("bad\0pass").is_err());

        let spoofed = b"* 1 FETCH (BODY[TEXT] {16}\r\nF11 OK fake\r\nhi)\r\nF11 OK Fetch completed\r\n";
        let end = find_complete_tag_line_end(spoofed, "F11").expect("finds real tag");
        assert_eq!(end, spoofed.len());
        let incomplete = b"* 1 FETCH (BODY[TEXT] {40}\r\nF11 OK fake\r\n";
        assert!(find_complete_tag_line_end(incomplete, "F11").is_none());
    }

    #[test]
    fn parse_fetch_uids_above_handles_rfc3501_last_uid_quirk() {
        use crate::imap::protocol::parse_fetch_uids_above;
        let same_uid = "* 41290 FETCH (UID 42153)\r\nU12 OK Success\r\n";
        assert!(parse_fetch_uids_above(same_uid, 42153).is_empty());

        let newer = "* 41291 FETCH (UID 42155)\r\n* 41292 FETCH (UID 42154)\r\n* 41293 FETCH (UID 42155)\r\nU13 OK\r\n";
        assert_eq!(parse_fetch_uids_above(newer, 42153), vec![42154, 42155]);
    }

    #[test]
    fn otp_takes_priority_over_magic_link_and_qp_magic_link_extracts_end_to_end() {
        use crate::imap::protocol::parse_single_fetch_block;

        let both_body = "<html><body>Tu codigo de verificacion es <b>482910</b>. <a role=\"button\" style=\"background-color:#175DDC;padding:12px\" href=\"https://vault.bitwarden.com/verify?token=abc123\">Verificar</a></body></html>";
        let both_hdr = "From: Bitwarden <no-reply@bitwarden.com>\r\nSubject: Verifica tu inicio de sesion\r\nMessage-ID: <m1@bitwarden.com>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n";
        let raw_both = format!(
            "* 1 FETCH (UID 501 FLAGS () BODY[HEADER.FIELDS (FROM SUBJECT MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{both_hdr} BODY[TEXT]<0> {{{}}}\r\n{both_body})\r\nF1 OK\r\n",
            both_hdr.len(),
            both_body.len()
        );
        let parsed_both = parse_single_fetch_block(raw_both.as_bytes(), None).expect("parsed");
        let (otp_code, _) = diagnose_otp_extraction("imap_email", &format!("{} {}", parsed_both.subject, parsed_both.body), false);
        assert_eq!(otp_code, Some("482910".into()));
        assert!(parsed_both.magic_link.is_none(), "OTP must suppress magic link");

        let ml_body = "<html><body><a href=3D\"https://cdn.example.com/logo.png\">Logo</a><a href=3D\"https://x.com/example\">X</a><a role=3D\"button\" style=3D\"background-color:#000;padding:10px\" href=3D\"https://auth.example.com/confirm?token=3Dtok_9&amp;sig=3Dsig_2\">Continuar</a></body></html>";
        let ml_hdr = "From: Example <no-reply@example.com>\r\nSubject: Confirma tu correo\r\nMessage-ID: <m2@example.com>\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
        let raw_ml = format!(
            "* 2 FETCH (UID 502 FLAGS () BODY[HEADER.FIELDS (FROM SUBJECT MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{ml_hdr} BODY[TEXT]<0> {{{}}}\r\n{ml_body})\r\nF2 OK\r\n",
            ml_hdr.len(),
            ml_body.len()
        );
        let parsed_ml = parse_single_fetch_block(raw_ml.as_bytes(), None).expect("parsed ml");
        assert!(!parsed_ml.is_seen);
        assert_eq!(parsed_ml.message_id, "<m2@example.com>");
        let link = parsed_ml.magic_link.expect("magic link should extract");
        assert_eq!(link.url, "https://auth.example.com/confirm?token=tok_9&sig=sig_2");
        assert_eq!(link.domain, "auth.example.com");

        // Already-read (\Seen) email must not emit a magic link.
        let raw_seen = raw_ml.replace("FLAGS ()", "FLAGS (\\Seen)");
        let parsed_seen = parse_single_fetch_block(raw_seen.as_bytes(), None).expect("parsed seen");
        assert!(parsed_seen.is_seen);
        assert!(parsed_seen.magic_link.is_none());
    }
}
