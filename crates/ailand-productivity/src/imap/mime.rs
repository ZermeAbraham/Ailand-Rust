//! Zero-dependency IMAP labeled literal, INTERNALDATE, and MIME multipart parser.
//! Transfer-encoding and HTML decoding live in `mime_decode.rs`.

use super::mime_decode::{
    bytes_to_text_utf8_or_latin1, decode_base64, decode_charset_bytes, decode_mime_header,
    decode_quoted_printable, strip_html_text, MAX_BODY_CHARS,
};

const MAX_HTML_BYTES: usize = 131_072;

#[derive(Debug, Clone, Default)]
pub struct ParsedHeaders {
    pub from: String,
    pub subject: String,
    pub message_id: String,
    pub content_type: String,
    pub transfer_enc: String,
    pub internal_ts: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct DecodedEmailParts {
    pub plain_text: String,
    pub html_raw: Option<String>,
    pub plain_raw: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct ParsedEmail {
    #[allow(dead_code)]
    pub from: String,
    pub subject: String,
    pub body: String,
    #[allow(dead_code)]
    pub internal_ts: Option<i64>,
}

pub fn parse_imap_labeled_literals(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut i, mut label_start) = (0usize, 0usize);
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'}') {
                let len_s = std::str::from_utf8(&bytes[i + 1..i + 1 + close_rel]).ok();
                let after = i + 1 + close_rel + 1;
                let nl_len = if bytes.get(after..after + 2) == Some(b"\r\n") { 2 }
                    else if bytes.get(after) == Some(&b'\n') { 1 } else { 0 };
                if nl_len > 0 {
                    if let Some(len) = len_s.and_then(|s| s.parse::<usize>().ok()) {
                        let start = after + nl_len;
                        let end = start.saturating_add(len).min(bytes.len());
                        let label_slice = &bytes[label_start..i];
                        let tail_from = label_slice.len().saturating_sub(140);
                        let label = bytes_to_text_utf8_or_latin1(&label_slice[tail_from..]).to_ascii_uppercase();
                        out.push((label, bytes_to_text_utf8_or_latin1(&bytes[start..end])));
                        i = end;
                        label_start = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// Returns the raw envelope prefix strictly before the first `{N}\r\n` literal so body text
/// can never spoof `INTERNALDATE "..."`.
fn envelope_prefix_before_literal(bytes: &[u8]) -> &[u8] {
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'}') {
                let len_ok = std::str::from_utf8(&bytes[i + 1..i + 1 + close_rel])
                    .ok()
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
                let after = i + 1 + close_rel + 1;
                let is_eol = bytes.get(after..after + 2) == Some(b"\r\n")
                    || bytes.get(after) == Some(&b'\n');
                if len_ok && is_eol {
                    return &bytes[..i];
                }
            }
        }
        i += 1;
    }
    bytes
}

fn month_num(mon: &str) -> Option<u32> {
    match mon.to_ascii_lowercase().as_str() {
        "jan" => Some(1), "feb" => Some(2), "mar" => Some(3), "apr" => Some(4),
        "may" => Some(5), "jun" => Some(6), "jul" => Some(7), "aug" => Some(8),
        "sep" => Some(9), "oct" => Some(10), "nov" => Some(11), "dec" => Some(12),
        _ => None,
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = m as i64 + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146_097 + (yoe * 365 + yoe / 4 - yoe / 100 + doy) - 719_468
}

pub fn parse_internaldate_unix(raw: &str) -> Option<i64> {
    let idx = raw.to_ascii_uppercase().find("INTERNALDATE \"")?;
    let rest = &raw[idx + 14..];
    let mut sp = rest[..rest.find('"')?].split_whitespace();
    let mut dp = sp.next()?.split('-');
    let day: u32 = dp.next()?.parse().ok()?;
    let mon = month_num(dp.next()?)?;
    let year: i64 = dp.next()?.parse().ok()?;
    let mut tp = sp.next()?.split(':');
    let (h, m, s): (i64, i64, i64) = (tp.next()?.parse().ok()?, tp.next()?.parse().ok()?, tp.next()?.parse().ok()?);
    let tz = sp.next().unwrap_or("+0000");
    let tz_off = if tz.len() == 5 && tz.is_ascii() && matches!(tz.as_bytes()[0], b'+' | b'-') {
        let sign = if tz.starts_with('-') { -1i64 } else { 1i64 };
        sign * (tz[1..3].parse::<i64>().ok()? * 3600 + tz[3..5].parse::<i64>().ok()? * 60)
    } else {
        0
    };
    Some(days_from_civil(year, mon, day) * 86_400 + h * 3_600 + m * 60 + s - tz_off)
}

fn unfold_headers(raw_hdr: &str) -> Vec<(String, String)> {
    let mut lines: Vec<String> = Vec::new();
    for line in raw_hdr.lines() {
        let clean = line.trim_end_matches('\r');
        if clean.is_empty() { break; }
        if (clean.starts_with(' ') || clean.starts_with('\t')) && !lines.is_empty() {
            if let Some(last) = lines.last_mut() { last.push(' '); last.push_str(clean.trim()); }
        } else {
            lines.push(clean.to_string());
        }
    }
    lines.into_iter().filter_map(|line| {
        let pos = line.find(':')?;
        Some((line[..pos].trim().to_ascii_lowercase(), line[pos + 1..].trim().to_string()))
    }).collect()
}

fn extract_boundary(content_type: &str) -> Option<String> {
    let idx = content_type.to_ascii_lowercase().find("boundary=")?;
    let rest = content_type[idx + 9..].trim_start();
    if let Some(q) = rest.strip_prefix('"') {
        return Some(q[..q.find('"')?].to_string());
    }
    let b = rest[..rest.find(';').unwrap_or(rest.len())].trim();
    (!b.is_empty()).then(|| b.to_string())
}

fn split_part_headers_body(part: &str) -> (&str, &str) {
    if let Some(p) = part.find("\r\n\r\n") { (&part[..p], &part[p + 4..]) }
    else if let Some(p) = part.find("\n\n") { (&part[..p], &part[p + 2..]) }
    else { ("", part) }
}

fn push_bounded(dst: &mut String, piece: &str) {
    let t = piece.trim();
    if t.is_empty() || dst.len() >= MAX_BODY_CHARS { return; }
    if !dst.is_empty() { dst.push(' '); }
    let remain = MAX_BODY_CHARS - dst.len();
    dst.push_str(if t.len() <= remain { t } else { &t[..t.floor_char_boundary(remain)] });
}

fn extract_charset(content_type: &str) -> &str {
    let lower = content_type.to_ascii_lowercase();
    let Some(idx) = lower.find("charset=") else {
        return "";
    };
    let rest = content_type[idx + 8..].trim_start();
    if let Some(q) = rest.strip_prefix('"') {
        q.split('"').next().unwrap_or("")
    } else {
        rest.split([';', ' ', '\t', '\r', '\n']).next().unwrap_or("")
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        s.to_owned()
    } else {
        s[..s.floor_char_boundary(max_bytes)].to_owned()
    }
}

fn decode_mime_parts(
    content_type: &str,
    transfer_enc: &str,
    raw_body: &str,
    depth: u8,
    out: &mut DecodedEmailParts,
) {
    if depth > 3 {
        return;
    }
    let ct_low = content_type.to_ascii_lowercase();
    let enc_low = transfer_enc.trim().to_ascii_lowercase();
    if ct_low.contains("multipart/") || raw_body.contains("\r\n--") {
        if let Some(boundary) = extract_boundary(content_type) {
            let marker = format!("--{boundary}");
            let mut found_part = false;
            for chunk in raw_body.split(&marker).skip(1) {
                let c = chunk.trim_start_matches(['\r', '\n']);
                if c.is_empty() || c.starts_with("--") {
                    continue;
                }
                found_part = true;
                let (ph_raw, pb_raw) = split_part_headers_body(c);
                let ph = unfold_headers(ph_raw);
                let sub_ct = ph
                    .iter()
                    .find(|(k, _)| k == "content-type")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("text/plain");
                let sub_te = ph
                    .iter()
                    .find(|(k, _)| k == "content-transfer-encoding")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("7bit");
                decode_mime_parts(sub_ct, sub_te, pb_raw, depth + 1, out);
            }
            if found_part {
                return;
            }
        }
    }
    if ct_low.starts_with("image/")
        || ct_low.starts_with("audio/")
        || ct_low.starts_with("video/")
        || ct_low.starts_with("application/pdf")
        || ct_low.starts_with("application/octet-stream")
    {
        return;
    }
    let decoded_bytes = if enc_low.contains("base64") {
        decode_base64(raw_body)
    } else if enc_low.contains("quoted-printable") {
        decode_quoted_printable(raw_body, false)
    } else {
        raw_body.as_bytes().to_vec()
    };
    let charset = extract_charset(content_type);
    let text = if charset.is_empty() {
        bytes_to_text_utf8_or_latin1(&decoded_bytes)
    } else {
        decode_charset_bytes(charset, &decoded_bytes)
    };
    let looks_html = ct_low.contains("text/html") || {
        let low = text.to_ascii_lowercase();
        low.contains("<html") || low.contains("<div") || low.contains("<td") || low.contains("<p")
    };
    if looks_html {
        if out.html_raw.as_ref().is_none_or(|prev| text.len() > prev.len()) && !text.trim().is_empty() {
            out.html_raw = Some(truncate_utf8(&text, MAX_HTML_BYTES));
        }
        push_bounded(&mut out.plain_text, &strip_html_text(&text));
    } else {
        if out.plain_raw.is_none() && !text.trim().is_empty() {
            out.plain_raw = Some(truncate_utf8(&text, MAX_BODY_CHARS));
        }
        push_bounded(&mut out.plain_text, &text);
    }
}

#[cfg(test)]
fn decode_mime_body(content_type: &str, transfer_enc: &str, raw_body: &str, depth: u8) -> String {
    let mut parts = DecodedEmailParts::default();
    decode_mime_parts(content_type, transfer_enc, raw_body, depth, &mut parts);
    parts.plain_text
}

fn headers_from_raw_block(hdr_raw: &str, internal_ts: Option<i64>) -> ParsedHeaders {
    let h = unfold_headers(hdr_raw);
    let get = |key: &str| h.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("");
    ParsedHeaders {
        from: decode_mime_header(get("from")),
        subject: decode_mime_header(get("subject")),
        message_id: get("message-id").trim().to_string(),
        content_type: { let ct = get("content-type"); if ct.is_empty() { "text/plain".into() } else { ct.to_string() } },
        transfer_enc: { let te = get("content-transfer-encoding"); if te.is_empty() { "7bit".into() } else { te.to_string() } },
        internal_ts,
    }
}

fn find_header_and_body(labeled: &[(String, String)]) -> (Option<&str>, Option<&str>) {
    let (mut hdr, mut body) = (None, None);
    for (label, content) in labeled {
        if label.contains("HEADER.FIELDS") || label.contains("BODY[HEADER") { hdr = Some(content.as_str()); }
        else if label.contains("BODY[TEXT") { body = Some(content.as_str()); }
    }
    (hdr, body)
}

pub fn parse_fetch_headers(raw_fetch: &[u8]) -> ParsedHeaders {
    let env_prefix = bytes_to_text_utf8_or_latin1(envelope_prefix_before_literal(raw_fetch));
    let internal_ts = parse_internaldate_unix(&env_prefix);
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (hdr_opt, _) = find_header_and_body(&labeled);
    if let Some(h) = hdr_opt.or_else(|| labeled.first().map(|(_, c)| c.as_str())) {
        headers_from_raw_block(h, internal_ts)
    } else {
        let raw_text = bytes_to_text_utf8_or_latin1(raw_fetch);
        headers_from_raw_block(split_part_headers_body(&raw_text).0, internal_ts)
    }
}

pub(super) fn parse_fetch_parts_with_headers(raw_fetch: &[u8], hdrs: &ParsedHeaders) -> DecodedEmailParts {
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (_, body_opt) = find_header_and_body(&labeled);
    let owned_fallback;
    let raw_body = match body_opt.or_else(|| labeled.first().map(|(_, c)| c.as_str())) {
        Some(s) => s,
        None => {
            owned_fallback = bytes_to_text_utf8_or_latin1(raw_fetch);
            split_part_headers_body(&owned_fallback).1
        }
    };
    let mut parts = DecodedEmailParts::default();
    decode_mime_parts(&hdrs.content_type, &hdrs.transfer_enc, raw_body, 0, &mut parts);
    parts
}

#[allow(dead_code)]
pub fn parse_fetch_body_with_headers(raw_fetch: &[u8], hdrs: &ParsedHeaders) -> String {
    parse_fetch_parts_with_headers(raw_fetch, hdrs).plain_text
}

#[cfg(test)]
pub fn extract_email_message(raw_fetch: &[u8]) -> ParsedEmail {
    let env_prefix = bytes_to_text_utf8_or_latin1(envelope_prefix_before_literal(raw_fetch));
    let internal_ts = parse_internaldate_unix(&env_prefix);
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (hdr_opt, body_opt) = find_header_and_body(&labeled);
    let owned_fallback;
    let (hdr_raw, body_raw) = match (hdr_opt, body_opt) {
        (Some(h), Some(b)) => (h, b),
        (Some(h), None) => (h, ""),
        (None, Some(b)) => ("", b),
        (None, None) if labeled.len() == 1 => split_part_headers_body(&labeled[0].1),
        (None, None) => {
            owned_fallback = bytes_to_text_utf8_or_latin1(raw_fetch);
            split_part_headers_body(&owned_fallback)
        }
    };
    let hdrs = headers_from_raw_block(hdr_raw, internal_ts);
    let body = decode_mime_body(&hdrs.content_type, &hdrs.transfer_enc, body_raw, 0);
    ParsedEmail { from: hdrs.from, subject: hdrs.subject, body, internal_ts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_rfc2047_base64_and_qp() {
        assert_eq!(decode_mime_header("=?UTF-8?B?Q8OzZGlnbyA0ODI5MTA=?="), "Código 482910");
        assert_eq!(decode_mime_header("=?UTF-8?Q?Tu_clave_de_acceso?="), "Tu clave de acceso");
        // Adjacent encoded-words drop intervening linear whitespace (RFC 2047 §6.2)
        assert_eq!(
            decode_mime_header("=?ISO-8859-1?Q?C=F3d?= \t =?windows-1252?Q?igo_=80_123456?="),
            "Código € 123456"
        );
    }

    #[test]
    fn parses_two_step_header_and_body_fetch() {
        let hdr_raw = "From: Portal <noreply@example.edu>\r\nSubject: Verificacion\r\nContent-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n";
        let step1 = format!("* 1 FETCH (UID 42082 INTERNALDATE \"27-Dec-2026 20:57:44 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)] {{{}}}\r\n{hdr_raw})\r\nF1 OK\r\n", hdr_raw.len());
        let hdrs = parse_fetch_headers(step1.as_bytes());
        let b64 = "PGRpdj5UdSBjw7NkaWdvIGRlIGNvbmZpcm1hY2nDs24gZXMgPGI+NDgyOTEwPC9iPi48L2Rpdj4=";
        let body_part = format!("--b1\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{b64}\r\n--b1--\r\n");
        let step2 = format!("* 1 FETCH (UID 42082 BODY[TEXT]<0> {{{}}}\r\n{body_part})\r\nF2 OK\r\n", body_part.len());
        assert!(parse_fetch_body_with_headers(step2.as_bytes(), &hdrs).contains("482910"));
    }

    #[test]
    fn preserves_iso8859_literal_offsets_and_ignores_spoofed_internaldate() {
        let hdr = b"From: Bank <no@b.com>\r\nSubject: Caf\xe9\r\n\r\n";
        let body = b"INTERNALDATE \"01-Jan-2020 00:00:00 +0000\" code 123456";
        let mut raw = Vec::new();
        raw.extend_from_slice(format!("* 1 FETCH (UID 9 BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n", hdr.len()).as_bytes());
        raw.extend_from_slice(hdr);
        raw.extend_from_slice(format!(" BODY[TEXT]<0> {{{}}}\r\n", body.len()).as_bytes());
        raw.extend_from_slice(body);
        raw.extend_from_slice(b")\r\nF1 OK\r\n");
        let msg = extract_email_message(&raw);
        assert_eq!(msg.subject, "Café");
        assert!(msg.body.contains("123456"));
        assert_eq!(msg.internal_ts, None);
    }

    #[test]
    fn parses_internaldate_and_latin1() {
        assert_eq!(parse_internaldate_unix("* 1 FETCH (INTERNALDATE \"01-Jan-1970 01:00:00 +0100\")"), Some(0));
        // Must not panic on non-ASCII tz bytes
        assert_eq!(parse_internaldate_unix("* 1 FETCH (INTERNALDATE \"01-Jan-1970 01:00:00 +é00\")"), Some(3600));
        assert_eq!(bytes_to_text_utf8_or_latin1(&[b'c', 0xF3, b'd', b'i', b'g', b'o']), "código");
    }
}
