//! Native IMAP IDLE (RFC 2177) watcher for near-instant OTP email detection (< 2 s latency).
//! Read-only (`EXAMINE INBOX` + `BODY.PEEK`), never marks messages as read, never logs passwords.
//! Zero threads, zero sockets, and 0 MB RAM when disabled.

mod mime;
mod tls;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ailand_core::is_imap_provider_available;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use self::mime::extract_email_fields;
use self::tls::SchannelStream;

const IDLE_RENEW_SEC: u64 = 780; // 13 min RFC 2177 renewal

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

fn read_until_tag(stream: &mut SchannelStream, tag: &str, buf: &mut Vec<u8>, max_wait_s: u64) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(max_wait_s);
    let prefix = format!("\n{tag} ");
    let start_prefix = format!("{tag} ");
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(buf);
        if text.starts_with(&start_prefix) || text.contains(&prefix) {
            if let Some(pos) = text.find(&prefix).or_else(|| text.starts_with(&start_prefix).then_some(0)) {
                let tail = &text[pos..];
                if tail.contains('\n') {
                    let out = text.into_owned();
                    buf.clear();
                    return Ok(out);
                }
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
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("* ") {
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

fn send_login_and_examine(stream: &mut SchannelStream, cfg: &ImapConfig, buf: &mut Vec<u8>) -> Result<u32, String> {
    let mut greet_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < greet_deadline {
        let _ = stream.read_some(buf)?;
        if buf.contains(&b'\n') {
            break;
        }
        greet_deadline -= Duration::from_millis(1);
    }
    buf.clear();

    let login = format!("A1 LOGIN {} {}\r\n", imap_quote(&cfg.email), imap_quote(&cfg.password));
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
    Ok(parse_exists_count(&ex_resp).unwrap_or(0))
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
    let count = send_login_and_examine(&mut stream, cfg, &mut buf)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let _ = stream.write_all(b"A3 LOGOUT\r\n");
    Ok(format!("Conexión TLS OK · INBOX solo lectura ({count} correos)"))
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
        let _ = tx.send(ImapEvent::Status {
            text: reason.into(),
            connected: false,
        });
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
                let clean = sanitize_err(&err, &cfg.password);
                let _ = tx.send(ImapEvent::Status {
                    text: clean,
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
    let mut last_exists = send_login_and_examine(&mut stream, cfg, &mut buf)?;
    connected.store(true, Ordering::Relaxed);

    let _ = tx.send(ImapEvent::Status {
        text: format!("IMAP IDLE activo ({})", cfg.host),
        connected: true,
    });
    post_notify(hwnd_raw, notify_msg);

    stream.set_read_timeout(Some(Duration::from_secs(1)));
    let mut seq = 10u32;

    while !stop.load(Ordering::Relaxed) {
        seq = seq.wrapping_add(1);
        let idle_tag = format!("I{seq}");
        stream.write_all(format!("{idle_tag} IDLE\r\n").as_bytes())?;
        let idle_started = Instant::now();
        let mut need_check = false;

        while !stop.load(Ordering::Relaxed) {
            if wake.swap(false, Ordering::Relaxed) {
                need_check = true;
                break;
            }
            if idle_started.elapsed().as_secs() >= IDLE_RENEW_SEC {
                break;
            }
            let n = stream.read_some(&mut buf)?;
            if n > 0 {
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some(cnt) = parse_exists_count(&text) {
                    if cnt > last_exists {
                        need_check = true;
                        break;
                    }
                }
            }
        }

        // Exit IDLE cleanly
        stream.write_all(b"DONE\r\n")?;
        let _ = read_until_tag(&mut stream, &idle_tag, &mut buf, 6);

        if stop.load(Ordering::Relaxed) {
            let _ = stream.write_all(b"Z9 LOGOUT\r\n");
            return Ok(());
        }
        if suspended.load(Ordering::Relaxed) || !need_check {
            continue;
        }

        seq = seq.wrapping_add(1);
        let ex_tag = format!("E{seq}");
        stream.write_all(format!("{ex_tag} NOOP\r\n").as_bytes())?;
        let noop_resp = read_until_tag(&mut stream, &ex_tag, &mut buf, 8)?;
        let cur_exists = parse_exists_count(&noop_resp).unwrap_or(last_exists);
        if cur_exists > last_exists {
            let start = (last_exists + 1).max(cur_exists.saturating_sub(2));
            for msg_num in start..=cur_exists {
                seq = seq.wrapping_add(1);
                let ft = format!("F{seq}");
                let cmd = format!(
                    "{ft} FETCH {msg_num} (BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE)] BODY.PEEK[TEXT]<0.16000>)\r\n"
                );
                stream.write_all(cmd.as_bytes())?;
                let resp = read_until_tag(&mut stream, &ft, &mut buf, 10)?;
                let (from, subject, body) = extract_email_fields(&resp);
                let source = if from.is_empty() { "imap_email".into() } else { format!("imap_email:{from}") };
                let _ = tx.send(ImapEvent::EmailArrived {
                    source,
                    subject,
                    body,
                });
                post_notify(hwnd_raw, notify_msg);
            }
            last_exists = cur_exists;
        }
    }
    Ok(())
}
