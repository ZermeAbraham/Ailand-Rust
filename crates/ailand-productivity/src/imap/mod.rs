//! Native IMAP IDLE (RFC 2177) watcher using strict UID tracking (`UIDVALIDITY` + `UIDNEXT` +
//! `UID SEARCH UID <last_uid+1>:*`). Read-only (`EXAMINE INBOX` + `BODY.PEEK`), never marks
//! messages as read, never logs passwords or OTP codes. Zero threads/RAM when disabled.

mod mime;
mod tls;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ailand_core::is_imap_provider_available;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use self::mime::extract_email_message;
use self::tls::SchannelStream;

const IDLE_RENEW_SEC: u64 = 780; // 13 min RFC 2177 renewal
const LOOKBACK_MAX_AGE_SEC: i64 = 180;
const FETCH_BODY_LIMIT_BYTES: usize = 32_768;

#[derive(Debug, Clone)]
pub struct ImapConfig {
    pub provider: String,
    pub host: String,
    pub port: u16,
    pub email: String,
    pub password: String,
}

#[derive(Debug, Clone)]
pub enum ImapEvent {
    Status { text: String, connected: bool },
    EmailArrived { source: String, subject: String, body: String },
}

#[derive(Debug, Clone, Copy)]
struct MailboxState {
    exists: u32,
    uidvalidity: u32,
    uidnext: u32,
}

pub struct ImapOtpWatcher {
    rx: Receiver<ImapEvent>,
    stop: Arc<AtomicBool>,
    wake: Arc<AtomicBool>,
    suspended: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ImapOtpWatcher {
    pub fn start(cfg: ImapConfig, hwnd_raw: isize, notify_msg: u32) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(AtomicBool::new(false));
        let suspended = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(false));

        let s2 = Arc::clone(&stop);
        let w2 = Arc::clone(&wake);
        let su2 = Arc::clone(&suspended);
        let c2 = Arc::clone(&connected);

        let worker = thread::Builder::new()
            .name("ailand-imap".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_watcher_loop(cfg, hwnd_raw, notify_msg, tx, s2, w2, su2, c2);
            })
            .ok();

        Self {
            rx,
            stop,
            wake,
            suspended,
            connected,
            worker,
        }
    }

    pub fn drain(&self) -> Vec<ImapEvent> {
        self.rx.try_iter().collect()
    }

    pub fn trigger_instant_check(&self) {
        self.wake.store(true, Ordering::Relaxed);
    }

    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::Relaxed);
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

impl Drop for ImapOtpWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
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

fn unix_now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn imap_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn sanitize_err(err: &str, password: &str) -> String {
    if !password.is_empty() && err.contains(password) {
        err.replace(password, "***")
    } else {
        err.to_string()
    }
}

fn read_until_tag(
    stream: &mut SchannelStream,
    tag: &str,
    buf: &mut Vec<u8>,
    max_wait_s: u64,
) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(max_wait_s);
    let prefix = format!("\n{tag} ");
    let start_prefix = format!("{tag} ");
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(buf);
        if let Some(pos) = text
            .find(&prefix)
            .or_else(|| text.starts_with(&start_prefix).then_some(0))
        {
            if text[pos..].contains('\n') {
                let out = text.into_owned();
                buf.clear();
                return Ok(out);
            }
        }
        if stream.read_some(buf)? == 0 {
            continue;
        }
        if buf.len() > 256 * 1024 {
            let out = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return Ok(out);
        }
    }
    Err("Tiempo de espera agotado del servidor IMAP".into())
}

fn parse_exists_count(resp: &str) -> Option<u32> {
    let mut latest = None;
    for line in resp.lines() {
        if let Some(rest) = line.trim().strip_prefix("* ") {
            let mut parts = rest.split_whitespace();
            if let (Some(num_s), Some(kw)) = (parts.next(), parts.next()) {
                if kw.eq_ignore_ascii_case("EXISTS") {
                    if let Ok(n) = num_s.parse::<u32>() {
                        latest = Some(n);
                    }
                }
            }
        }
    }
    latest
}

fn has_recent_positive(resp: &str) -> bool {
    resp.lines().any(|line| {
        if let Some(rest) = line.trim().strip_prefix("* ") {
            let mut parts = rest.split_whitespace();
            if let (Some(num_s), Some(kw)) = (parts.next(), parts.next()) {
                if kw.eq_ignore_ascii_case("RECENT") {
                    return num_s.parse::<u32>().is_ok_and(|n| n > 0);
                }
            }
        }
        false
    })
}

fn parse_bracket_u32(resp: &str, key: &str) -> Option<u32> {
    let pat = format!("[{} ", key.to_ascii_uppercase());
    let upper = resp.to_ascii_uppercase();
    let idx = upper.find(&pat)?;
    let rest = &upper[idx + pat.len()..];
    let end = rest.find(']')?;
    rest[..end].split_whitespace().next()?.parse().ok()
}

fn parse_search_uids(resp: &str, min_exclusive: u32) -> Vec<u32> {
    let mut uids = Vec::new();
    for line in resp.lines() {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix("* SEARCH") {
            for tok in rest.split_whitespace() {
                if let Ok(uid) = tok.parse::<u32>() {
                    if uid > min_exclusive {
                        uids.push(uid);
                    }
                }
            }
        }
    }
    uids.sort_unstable();
    uids.dedup();
    uids
}

fn send_login_and_examine(
    stream: &mut SchannelStream,
    cfg: &ImapConfig,
    buf: &mut Vec<u8>,
) -> Result<MailboxState, String> {
    let greet_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < greet_deadline {
        let _ = stream.read_some(buf)?;
        if buf.contains(&b'\n') {
            break;
        }
    }
    buf.clear();

    let login = format!(
        "A1 LOGIN {} {}\r\n",
        imap_quote(cfg.email.trim()),
        imap_quote(cfg.password.trim())
    );
    stream.write_all(login.as_bytes())?;
    let login_resp = read_until_tag(stream, "A1", buf, 12)?;
    if !login_resp.contains("A1 OK") {
        return Err("Login IMAP rechazado (verifica correo y contraseña de aplicación)".into());
    }

    stream.write_all(b"A2 EXAMINE INBOX\r\n")?;
    let ex_resp = read_until_tag(stream, "A2", buf, 10)?;
    if !ex_resp.contains("A2 OK") {
        return Err("No se pudo abrir INBOX en modo solo lectura".into());
    }
    let exists = parse_exists_count(&ex_resp).unwrap_or(0);
    let uidvalidity = parse_bracket_u32(&ex_resp, "UIDVALIDITY").unwrap_or(0);
    let mut uidnext = parse_bracket_u32(&ex_resp, "UIDNEXT").unwrap_or(0);
    if uidnext == 0 {
        stream.write_all(b"A3 UID SEARCH ALL\r\n")?;
        let sr = read_until_tag(stream, "A3", buf, 10)?;
        let all = parse_search_uids(&sr, 0);
        uidnext = all.last().copied().unwrap_or(0).saturating_add(1);
    }
    Ok(MailboxState {
        exists,
        uidvalidity,
        uidnext,
    })
}

/// Validates IMAP TLS credentials on demand without modifying or marking any email as read.
pub fn test_imap_connection(cfg: &ImapConfig) -> Result<String, String> {
    is_imap_provider_available(&cfg.provider, &cfg.host).map_err(str::to_string)?;
    if cfg.host.trim().is_empty() || cfg.email.trim().is_empty() || cfg.password.is_empty() {
        return Err("Completa servidor, correo y contraseña de aplicación.".into());
    }
    let mut stream = SchannelStream::connect(cfg.host.trim(), cfg.port, 10_000)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let mut buf = Vec::with_capacity(4096);
    let mb = send_login_and_examine(&mut stream, cfg, &mut buf)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let _ = stream.write_all(b"Z9 LOGOUT\r\n");
    Ok(format!(
        "TLS OK · INBOX solo lectura ({} correos · UIDNEXT {})",
        mb.exists, mb.uidnext
    ))
}

/// Safe read-only IMAP probe verifying TLS, EXAMINE, and UID SEARCH without leaking secrets.
pub fn probe_imap_diagnostics(cfg: &ImapConfig) -> Result<String, String> {
    is_imap_provider_available(&cfg.provider, &cfg.host).map_err(str::to_string)?;
    if cfg.host.trim().is_empty() || cfg.email.trim().is_empty() || cfg.password.is_empty() {
        return Err("Faltan datos IMAP".into());
    }
    let mut stream = SchannelStream::connect(cfg.host.trim(), cfg.port, 10_000)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let mut buf = Vec::with_capacity(4096);
    let mb = send_login_and_examine(&mut stream, cfg, &mut buf)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let cmd = format!("A4 UID SEARCH UID {}:*\r\n", mb.uidnext.max(1));
    stream.write_all(cmd.as_bytes())?;
    let sresp = read_until_tag(&mut stream, "A4", &mut buf, 8)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let search_ok = sresp.contains("A4 OK");
    let _ = stream.write_all(b"Z9 LOGOUT\r\n");
    Ok(format!(
        "TLS OK · EXISTS={} · UIDNEXT={} · UIDVALIDITY={} · UID_SEARCH={}",
        mb.exists, mb.uidnext, mb.uidvalidity, search_ok
    ))
}

struct EmitCtx<'a> {
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &'a Sender<ImapEvent>,
}

fn fetch_and_emit_uid(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    uid: u32,
    max_age_sec: Option<i64>,
    emit: &EmitCtx<'_>,
) -> Result<(), String> {
    *seq = seq.wrapping_add(1);
    let ft = format!("F{seq}");
    let cmd = format!(
        "{ft} UID FETCH {uid} (INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] BODY.PEEK[TEXT]<0.{FETCH_BODY_LIMIT_BYTES}>)\r\n"
    );
    stream.write_all(cmd.as_bytes())?;
    let resp = read_until_tag(stream, &ft, buf, 12)?;
    let msg = extract_email_message(&resp);
    if msg.subject.is_empty() && msg.body.is_empty() {
        return Ok(());
    }
    if let Some(max_age) = max_age_sec {
        if let Some(ts) = msg.internal_ts {
            let age = unix_now_sec().saturating_sub(ts);
            if age > max_age {
                return Ok(());
            }
        } else {
            return Ok(());
        }
    }
    let source = if msg.from.is_empty() {
        "imap_email".into()
    } else {
        format!("imap_email:{}", msg.from)
    };
    let _ = emit.tx.send(ImapEvent::EmailArrived {
        source,
        subject: msg.subject,
        body: msg.body,
    });
    post_notify(emit.hwnd_raw, emit.notify_msg);
    Ok(())
}

fn search_new_uids(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    last_uid: u32,
) -> Result<Vec<u32>, String> {
    *seq = seq.wrapping_add(1);
    let st = format!("S{seq}");
    let cmd = format!("{st} UID SEARCH UID {}:*\r\n", last_uid.saturating_add(1));
    stream.write_all(cmd.as_bytes())?;
    let resp = read_until_tag(stream, &st, buf, 8)?;
    Ok(parse_search_uids(&resp, last_uid))
}

#[allow(clippy::too_many_arguments)]
fn run_watcher_loop(
    cfg: ImapConfig,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: Sender<ImapEvent>,
    stop: Arc<AtomicBool>,
    wake: Arc<AtomicBool>,
    suspended: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
) {
    if let Err(reason) = is_imap_provider_available(&cfg.provider, &cfg.host) {
        let _ = tx.send(ImapEvent::Status { text: reason.into(), connected: false });
        post_notify(hwnd_raw, notify_msg);
        return;
    }

    let backoffs = [3u64, 8, 20];
    let mut attempt = 0usize;
    while !stop.load(Ordering::Relaxed) {
        let _ = tx.send(ImapEvent::Status {
            text: format!("Conectando IMAP ({})…", cfg.host),
            connected: false,
        });
        post_notify(hwnd_raw, notify_msg);
        match run_idle_session(&cfg, hwnd_raw, notify_msg, &tx, &stop, &wake, &suspended, &connected) {
            Ok(()) => break,
            Err(err) => {
                connected.store(false, Ordering::Relaxed);
                let _ = tx.send(ImapEvent::Status {
                    text: sanitize_err(&err, &cfg.password),
                    connected: false,
                });
                post_notify(hwnd_raw, notify_msg);
            }
        }
        let wait_s = backoffs[attempt.min(backoffs.len() - 1)];
        attempt += 1;
        for _ in 0..(wait_s * 5) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    connected.store(false, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn run_idle_session(
    cfg: &ImapConfig,
    hwnd_raw: isize,
    notify_msg: u32,
    tx: &Sender<ImapEvent>,
    stop: &Arc<AtomicBool>,
    wake: &Arc<AtomicBool>,
    suspended: &Arc<AtomicBool>,
    connected: &Arc<AtomicBool>,
) -> Result<(), String> {
    let mut stream = SchannelStream::connect(cfg.host.trim(), cfg.port, 10_000)?;
    let mut buf = Vec::with_capacity(8192);
    let mb = send_login_and_examine(&mut stream, cfg, &mut buf)?;
    connected.store(true, Ordering::Relaxed);
    let _ = tx.send(ImapEvent::Status {
        text: format!("IMAP IDLE activo ({})", cfg.host),
        connected: true,
    });
    post_notify(hwnd_raw, notify_msg);

    let mut last_uid = mb.uidnext.saturating_sub(1);
    let mut seen_uids: HashSet<u32> = HashSet::new();
    let mut seq = 10u32;
    let emit = EmitCtx { hwnd_raw, notify_msg, tx };

    // Initial safe lookback: catch an OTP arriving seconds before connect without spamming old mail.
    if last_uid > 0 && !suspended.load(Ordering::Relaxed) {
        let start = last_uid.saturating_sub(1).max(1);
        for uid in start..=last_uid {
            seen_uids.insert(uid);
            let _ = fetch_and_emit_uid(
                &mut stream, &mut buf, &mut seq, uid, Some(LOOKBACK_MAX_AGE_SEC), &emit,
            );
        }
    }

    stream.set_read_timeout(Some(Duration::from_secs(1)));

    while !stop.load(Ordering::Relaxed) {
        seq = seq.wrapping_add(1);
        let idle_tag = format!("I{seq}");
        buf.clear();
        stream.write_all(format!("{idle_tag} IDLE\r\n").as_bytes())?;
        let idle_started = Instant::now();
        let mut need_check = false;
        let mut from_wake = false;

        while !stop.load(Ordering::Relaxed) {
            if wake.swap(false, Ordering::Relaxed) {
                need_check = true;
                from_wake = true;
                break;
            }
            if idle_started.elapsed().as_secs() >= IDLE_RENEW_SEC {
                break;
            }
            if stream.read_some(&mut buf)? > 0 {
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some(pos) = text.rfind('\n') {
                    buf.drain(..=pos);
                } else {
                    continue;
                }
                if parse_exists_count(&text).is_some() || has_recent_positive(&text) {
                    need_check = true;
                    break;
                }
            }
        }

        stream.write_all(b"DONE\r\n")?;
        let _ = read_until_tag(&mut stream, &idle_tag, &mut buf, 6);

        if stop.load(Ordering::Relaxed) {
            let _ = stream.write_all(b"Z9 LOGOUT\r\n");
            return Ok(());
        }
        if suspended.load(Ordering::Relaxed) || !need_check {
            continue;
        }

        let mut new_uids = search_new_uids(&mut stream, &mut buf, &mut seq, last_uid)?;
        if new_uids.is_empty() && from_wake {
            seq = seq.wrapping_add(1);
            let nt = format!("N{seq}");
            stream.write_all(format!("{nt} NOOP\r\n").as_bytes())?;
            let _ = read_until_tag(&mut stream, &nt, &mut buf, 6);
            thread::sleep(Duration::from_millis(350));
            new_uids = search_new_uids(&mut stream, &mut buf, &mut seq, last_uid)?;
        }

        new_uids.retain(|u| !seen_uids.contains(u));
        let skip = new_uids.len().saturating_sub(5);
        for uid in new_uids.into_iter().skip(skip) {
            last_uid = last_uid.max(uid);
            if seen_uids.len() > 256 {
                seen_uids.clear();
            }
            seen_uids.insert(uid);
            fetch_and_emit_uid(&mut stream, &mut buf, &mut seq, uid, None, &emit)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uidvalidity_uidnext_and_filters_search_uids() {
        let ex = "* 41218 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 1] UIDs valid.\r\n* OK [UIDNEXT 42082] Predicted next UID.\r\nA2 OK Success\r\n";
        assert_eq!(parse_bracket_u32(ex, "UIDVALIDITY"), Some(1));
        assert_eq!(parse_bracket_u32(ex, "UIDNEXT"), Some(42082));
        assert_eq!(parse_exists_count(ex), Some(41218));
        assert!(!has_recent_positive(ex));
        assert!(has_recent_positive("* 1 RECENT\r\n"));

        // RFC 3501: UID SEARCH 42082:* returns 42081 when mailbox max is 42081 -> must filter out!
        let stale = "* SEARCH 42081\r\nS1 OK Success\r\n";
        assert!(parse_search_uids(stale, 42081).is_empty());

        let fresh = "* SEARCH 42082 42083 42082\r\nS2 OK Success\r\n";
        assert_eq!(parse_search_uids(fresh, 42081), vec![42082, 42083]);
    }

    #[test]
    fn end_to_end_multipart_base64_email_extracts_otp() {
        let html_b64 = "PGRpdj5UdSBjw7NkaWdvIGRlIGNvbmZpcm1hY2nDs24gZXMgPGI+NDgyOTEwPC9iPi48L2Rpdj4=";
        let hdr = "From: Portal <noreply@example.edu>\r\nSubject: Confirmacion\r\nContent-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n";
        let body = format!(
            "--b1\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{html_b64}\r\n--b1--\r\n"
        );
        let raw = format!(
            "* 1 FETCH (UID 100 INTERNALDATE \"27-Dec-2026 14:35:10 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{hdr} BODY[TEXT]<0> {{{}}}\r\n{body})\r\nF1 OK\r\n",
            hdr.len(),
            body.len()
        );
        let msg = extract_email_message(&raw);
        let combined = format!("{} {}", msg.subject, msg.body);
        let (code, reason) = ailand_core::diagnose_otp_extraction("imap_email", &combined, false);
        assert_eq!(code, Some("482910".into()), "reason={reason} combined={combined}");
    }
}
