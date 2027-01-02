//! Low-level IMAP protocol helpers: quoting, tag matching, EXAMINE, UID SEARCH, and 1-RTT FETCH.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ailand_core::{diagnose_otp_extraction, extract_otp_code, is_imap_provider_available};

use super::magic_link::{extract_magic_link, MagicLinkCandidate};
use super::mime::{parse_fetch_headers, parse_fetch_parts_with_headers};
use super::tls::SchannelStream;
use super::ImapConfig;

pub(super) struct ParsedFetchEmail {
    pub uid: u32,
    pub source: String,
    pub subject: String,
    pub body: String,
    pub message_id: String,
    pub is_seen: bool,
    pub magic_link: Option<MagicLinkCandidate>,
}

pub(super) const FETCH_BODY_LIMIT_BYTES: usize = 131_072;
const READ_TAG_MAX_BYTES: usize = 384 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) struct MailboxState {
    pub exists: u32,
    pub uidvalidity: u32,
    pub uidnext: u32,
}

pub(super) fn unix_now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(super) fn imap_quote(s: &str) -> Result<String, String> {
    if s.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err("Credencial IMAP contiene caracteres de control inválidos".into());
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    Ok(out)
}

pub(super) fn sanitize_err(err: &str, password: &str) -> String {
    let mut out = err.to_string();
    if !password.is_empty() && out.contains(password) {
        out = out.replace(password, "***");
    }
    let trimmed = password.trim();
    if !trimmed.is_empty() && out.contains(trimmed) {
        out = out.replace(trimmed, "***");
    }
    out
}

fn parse_trailing_literal_len(line_no_eol: &[u8]) -> Option<usize> {
    if !line_no_eol.ends_with(b"}") {
        return None;
    }
    let inner = &line_no_eol[..line_no_eol.len() - 1];
    let open = inner.iter().rposition(|&b| b == b'{')?;
    let digits = &inner[open + 1..];
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse::<usize>().ok()
}

/// Finds the byte end (index right after `\n`) of a complete tagged response line in raw bytes.
/// Literal-aware: skips `{N}` IMAP literal payloads so body text containing `{tag} OK\r\n`
/// can never spoof a tagged completion or desynchronize the IMAP stream.
pub(super) fn find_complete_tag_line_end(buf: &[u8], tag: &str) -> Option<usize> {
    let start_pat = format!("{tag} ");
    let start_b = start_pat.as_bytes();
    let mut pos = 0usize;
    while pos < buf.len() {
        let rel_nl = buf[pos..].iter().position(|&b| b == b'\n')?;
        let line_end = pos + rel_nl + 1;
        let line_no_lf = &buf[pos..pos + rel_nl];
        let line_no_eol = line_no_lf.strip_suffix(b"\r").unwrap_or(line_no_lf);
        if line_no_eol.starts_with(start_b) {
            return Some(line_end);
        }
        if let Some(lit_len) = parse_trailing_literal_len(line_no_eol) {
            let next_pos = line_end.checked_add(lit_len)?;
            if next_pos > buf.len() {
                return None;
            }
            pos = next_pos;
        } else {
            pos = line_end;
        }
    }
    None
}

pub(super) fn read_until_tag_bytes(
    stream: &mut SchannelStream,
    tag: &str,
    buf: &mut Vec<u8>,
    max_wait_s: u64,
) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + Duration::from_secs(max_wait_s);
    loop {
        if let Some(end) = find_complete_tag_line_end(buf, tag) {
            if end == buf.len() {
                return Ok(std::mem::take(buf));
            }
            return Ok(buf.drain(..end).collect());
        }
        if Instant::now() >= deadline {
            return Err("Tiempo de espera agotado del servidor IMAP".into());
        }
        if buf.len() > READ_TAG_MAX_BYTES {
            return Err("Respuesta IMAP excedió el límite de buffer".into());
        }
        let _ = stream.read_some(buf)?;
    }
}

pub(super) fn read_until_tag(
    stream: &mut SchannelStream,
    tag: &str,
    buf: &mut Vec<u8>,
    max_wait_s: u64,
) -> Result<String, String> {
    let raw = read_until_tag_bytes(stream, tag, buf, max_wait_s)?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

pub(super) fn line_has_fetch(line: &str) -> bool {
    if let Some(rest) = line.trim().strip_prefix("* ") {
        let mut parts = rest.split_whitespace();
        if let (Some(num_s), Some(kw)) = (parts.next(), parts.next()) {
            return num_s.parse::<u32>().is_ok() && kw.eq_ignore_ascii_case("FETCH");
        }
    }
    false
}

pub(super) fn line_is_bye(line: &str) -> bool {
    line.trim().to_ascii_uppercase().starts_with("* BYE")
}

pub(super) fn parse_exists_count(resp: &str) -> Option<u32> {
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

pub(super) fn has_recent_positive(resp: &str) -> bool {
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

pub(super) fn parse_bracket_u32(resp: &str, key: &str) -> Option<u32> {
    let pat = format!("[{} ", key.to_ascii_uppercase());
    let upper = resp.to_ascii_uppercase();
    let idx = upper.find(&pat)?;
    let rest = &upper[idx + pat.len()..];
    rest[..rest.find(']')?].split_whitespace().next()?.parse().ok()
}

pub(super) fn parse_search_uids(resp: &str, min_exclusive: u32) -> Vec<u32> {
    let mut uids = Vec::new();
    for line in resp.lines() {
        if let Some(rest) = line.trim().to_ascii_uppercase().strip_prefix("* SEARCH") {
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

pub(super) fn send_login_and_examine(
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
    let email_q = imap_quote(cfg.email.trim())?;
    let pass_q = imap_quote(cfg.password.trim())?;
    let login = format!("A1 LOGIN {email_q} {pass_q}\r\n");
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
        // Use UID FETCH * (UID) instead of UID SEARCH ALL to avoid >40k UIDs on large inboxes.
        stream.write_all(b"A3 UID FETCH * (UID)\r\n")?;
        let sr = read_until_tag(stream, "A3", buf, 10)?;
        uidnext = parse_fetch_highest_uid(&sr).unwrap_or(0).saturating_add(1);
    }
    // Use `UID FETCH * (UID)` only when UIDNEXT is missing.
    Ok(MailboxState { exists, uidvalidity, uidnext })
}

pub(super) fn parse_fetch_highest_uid(resp: &str) -> Option<u32> {
    let upper = resp.to_ascii_uppercase();
    let mut best: Option<u32> = None;
    let mut rest = upper.as_str();
    while let Some(pos) = rest.find("UID ") {
        let after = &rest[pos + 4..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(uid) = digits.parse::<u32>() {
            best = Some(best.map_or(uid, |b| b.max(uid)));
        }
        rest = after;
    }
    best
}

/// Parses all `UID <digits>` tokens from a `UID FETCH ... (UID)` response strictly above `min_exclusive`.
pub(super) fn parse_fetch_uids_above(resp: &str, min_exclusive: u32) -> Vec<u32> {
    let upper = resp.to_ascii_uppercase();
    let mut uids = Vec::new();
    let mut rest = upper.as_str();
    while let Some(pos) = rest.find("UID ") {
        let after = &rest[pos + 4..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(uid) = digits.parse::<u32>() {
            if uid > min_exclusive {
                uids.push(uid);
            }
        }
        rest = after;
    }
    uids.sort_unstable();
    uids.dedup();
    uids
}

/// 1-RTT UID check (~40 ms on Gmail, ~30 bytes) that avoids `NOOP` + `UID SEARCH` overhead
/// and detects delete+insert replacements even when `EXISTS` does not increase.
pub(super) fn fetch_new_uids_since(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    last_uid: u32,
) -> Result<Vec<u32>, String> {
    *seq = seq.wrapping_add(1);
    let ut = format!("U{seq}");
    stream.write_all(format!("{ut} UID FETCH {}:* (UID)\r\n", last_uid.saturating_add(1)).as_bytes())?;
    Ok(parse_fetch_uids_above(&read_until_tag(stream, &ut, buf, 8)?, last_uid))
}

pub(super) fn search_new_uids(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    last_uid: u32,
) -> Result<Vec<u32>, String> {
    *seq = seq.wrapping_add(1);
    let st = format!("S{seq}");
    stream.write_all(format!("{st} UID SEARCH UID {}:*\r\n", last_uid.saturating_add(1)).as_bytes())?;
    Ok(parse_search_uids(&read_until_tag(stream, &st, buf, 8)?, last_uid))
}

/// Splits a tagged IMAP FETCH response into individual top-level `* <n> FETCH (` records,
/// skipping `{N}` literal payloads so body text can never split a message block.
pub(super) fn split_fetch_blocks(resp: &[u8]) -> Vec<&[u8]> {
    let mut blocks = Vec::new();
    let mut pos = 0usize;
    let mut cur_start: Option<usize> = None;
    while pos < resp.len() {
        let Some(rel_nl) = resp[pos..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let line_end = pos + rel_nl + 1;
        let line_no_lf = &resp[pos..pos + rel_nl];
        let line_no_eol = line_no_lf.strip_suffix(b"\r").unwrap_or(line_no_lf);
        let is_fetch_hdr = std::str::from_utf8(line_no_eol).is_ok_and(line_has_fetch);
        if is_fetch_hdr {
            if let Some(st) = cur_start {
                blocks.push(&resp[st..pos]);
            }
            cur_start = Some(pos);
        }
        if let Some(lit_len) = parse_trailing_literal_len(line_no_eol) {
            let Some(next_pos) = line_end.checked_add(lit_len) else {
                break;
            };
            if next_pos > resp.len() {
                break;
            }
            pos = next_pos;
        } else {
            pos = line_end;
        }
    }
    if let Some(st) = cur_start {
        blocks.push(&resp[st..]);
    }
    blocks
}

/// Literal-aware scan for `UID <digits>` inside a single `* <n> FETCH (...)` record.
/// Skips `{N}` IMAP literal payloads so body text cannot spoof a UID and Gmail's
/// reversed ordering (`BODY[TEXT]` before `UID`) still parses cleanly.
pub(super) fn parse_fetch_uid_from_block(block: &[u8]) -> Option<u32> {
    let mut pos = 0usize;
    let mut found: Option<u32> = None;
    while pos < block.len() {
        let rel_nl = block[pos..].iter().position(|&b| b == b'\n');
        let line_end = rel_nl.map_or(block.len(), |r| pos + r + 1);
        let line_no_lf = match rel_nl {
            Some(r) => &block[pos..pos + r],
            None => &block[pos..],
        };
        let line_no_eol = line_no_lf.strip_suffix(b"\r").unwrap_or(line_no_lf);
        if let Some(u) = parse_fetch_highest_uid(&String::from_utf8_lossy(line_no_eol)) {
            found = Some(u);
        }
        if let Some(lit_len) = parse_trailing_literal_len(line_no_eol) {
            let next_pos = line_end.checked_add(lit_len)?;
            if next_pos > block.len() {
                break;
            }
            pos = next_pos;
        } else {
            pos = line_end;
        }
    }
    found
}

/// Literal-aware scan for `\Seen` inside `FLAGS (...)` in a single `* <n> FETCH (...)` record.
pub(super) fn parse_fetch_is_seen(block: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos < block.len() {
        let rel_nl = block[pos..].iter().position(|&b| b == b'\n');
        let line_end = rel_nl.map_or(block.len(), |r| pos + r + 1);
        let line_no_lf = match rel_nl {
            Some(r) => &block[pos..pos + r],
            None => &block[pos..],
        };
        let line_no_eol = line_no_lf.strip_suffix(b"\r").unwrap_or(line_no_lf);
        let line_s = String::from_utf8_lossy(line_no_eol).to_ascii_uppercase();
        if let Some(idx) = line_s.find("FLAGS (") {
            let rest = &line_s[idx + 7..];
            if let Some(end) = rest.find(')') {
                if rest[..end].split_whitespace().any(|f| f == "\\SEEN") {
                    return true;
                }
            }
        }
        if let Some(lit_len) = parse_trailing_literal_len(line_no_eol) {
            let Some(next_pos) = line_end.checked_add(lit_len) else {
                break;
            };
            if next_pos > block.len() {
                break;
            }
            pos = next_pos;
        } else {
            pos = line_end;
        }
    }
    false
}

pub(super) fn parse_single_fetch_block(
    block: &[u8],
    max_age_sec: Option<i64>,
) -> Option<ParsedFetchEmail> {
    let uid = parse_fetch_uid_from_block(block).unwrap_or(0);
    let is_seen = parse_fetch_is_seen(block);
    let hdrs = parse_fetch_headers(block);
    if let Some(max_age) = max_age_sec {
        match hdrs.internal_ts {
            Some(ts) if unix_now_sec().saturating_sub(ts) <= max_age => {}
            _ => return None,
        }
    }
    let (body, magic_link) = if extract_otp_code("imap_email", &hdrs.subject).is_some() {
        (String::new(), None)
    } else {
        let parts = parse_fetch_parts_with_headers(block, &hdrs);
        let has_otp = extract_otp_code("imap_email", &format!("{} {}", hdrs.subject, parts.plain_text)).is_some();
        let ml = if !has_otp && !is_seen {
            let fallback_plain = parts.plain_raw.as_deref().unwrap_or(&parts.plain_text);
            extract_magic_link(&hdrs.from, &hdrs.subject, parts.html_raw.as_deref(), fallback_plain)
        } else {
            None
        };
        (parts.plain_text, ml)
    };
    if hdrs.subject.is_empty() && body.is_empty() {
        return None;
    }
    let src = if hdrs.from.is_empty() {
        "imap_email".into()
    } else {
        format!("imap_email:{}", hdrs.from)
    };
    Some(ParsedFetchEmail {
        uid,
        source: src,
        subject: hdrs.subject,
        body,
        message_id: hdrs.message_id,
        is_seen,
        magic_link,
    })
}

/// Single-RTT combined FETCH by sequence number range (skips `UID SEARCH` entirely after `* N EXISTS`).
pub(super) fn fetch_seq_range_combined(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    start_seq: u32,
    end_seq: u32,
) -> Result<Vec<ParsedFetchEmail>, String> {
    if start_seq == 0 || end_seq < start_seq {
        return Ok(Vec::new());
    }
    *seq = seq.wrapping_add(1);
    let ft = format!("F{seq}");
    let range = if start_seq == end_seq {
        format!("{start_seq}")
    } else {
        format!("{start_seq}:{end_seq}")
    };
    let fcmd = format!(
        "{ft} FETCH {range} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)] BODY.PEEK[TEXT]<0.{FETCH_BODY_LIMIT_BYTES}>)\r\n"
    );
    stream.write_all(fcmd.as_bytes())?;
    let resp = read_until_tag_bytes(stream, &ft, buf, 10)?;
    let blocks = split_fetch_blocks(&resp);
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        if let Some(parsed) = parse_single_fetch_block(block, None) {
            out.push(parsed);
        }
    }
    Ok(out)
}

/// Single-RTT combined fetch (INTERNALDATE + selected headers + up to 128 KB body).
pub(super) fn fetch_uid_combined(
    stream: &mut SchannelStream,
    buf: &mut Vec<u8>,
    seq: &mut u32,
    uid: u32,
    max_age_sec: Option<i64>,
) -> Result<Option<ParsedFetchEmail>, String> {
    *seq = seq.wrapping_add(1);
    let ft = format!("F{seq}");
    let fcmd = format!(
        "{ft} UID FETCH {uid} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)] BODY.PEEK[TEXT]<0.{FETCH_BODY_LIMIT_BYTES}>)\r\n"
    );
    stream.write_all(fcmd.as_bytes())?;
    let resp = read_until_tag_bytes(stream, &ft, buf, 10)?;
    Ok(parse_single_fetch_block(&resp, max_age_sec))
}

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
    Ok(format!("TLS OK · INBOX solo lectura ({} correos · UIDNEXT {})", mb.exists, mb.uidnext))
}

pub fn probe_imap_diagnostics(cfg: &ImapConfig) -> Result<String, String> {
    is_imap_provider_available(&cfg.provider, &cfg.host).map_err(str::to_string)?;
    if cfg.host.trim().is_empty() || cfg.email.trim().is_empty() || cfg.password.is_empty() {
        return Err("Faltan datos IMAP".into());
    }
    let mut stream = SchannelStream::connect(cfg.host.trim(), cfg.port, 10_000)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let mut buf = Vec::with_capacity(8192);
    let mb = send_login_and_examine(&mut stream, cfg, &mut buf)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    stream.write_all(format!("A4 UID SEARCH UID {}:*\r\n", mb.uidnext.max(1)).as_bytes())?;
    let sresp = read_until_tag(&mut stream, "A4", &mut buf, 8)
        .map_err(|e| sanitize_err(&e, &cfg.password))?;
    let search_ok = sresp.contains("A4 OK");
    let mut last_diag = String::new();
    let last_uid = mb.uidnext.saturating_sub(1);
    if last_uid > 0 {
        let mut seq = 20u32;
        if let Ok(Some(mail)) = fetch_uid_combined(&mut stream, &mut buf, &mut seq, last_uid, None) {
            let (code, reason) = diagnose_otp_extraction("imap_email", &format!("{} {}", mail.subject, mail.body), false);
            last_diag = format!(" · LAST_UID_BODY_LEN={} · LAST_UID_OTP_FOUND={} · LAST_UID_REASON={reason}", mail.body.len(), code.is_some());
        } else {
            last_diag = " · LAST_UID_BODY_LEN=0 · LAST_UID_OTP_FOUND=false".into();
        }
    }
    let _ = stream.write_all(b"Z9 LOGOUT\r\n");
    Ok(format!("TLS OK · EXISTS={} · UIDNEXT={} · UIDVALIDITY={} · UID_SEARCH={search_ok}{last_diag}", mb.exists, mb.uidnext, mb.uidvalidity))
}
