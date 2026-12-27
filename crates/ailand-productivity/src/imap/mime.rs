//! Zero-dependency IMAP labeled literal, INTERNALDATE, MIME multipart, Base64/QP,
//! ISO-8859-1 fallback, and HTML entity decoding helpers for OTP email inspection.

const MAX_BODY_CHARS: usize = 24_000;

#[derive(Debug, Clone, Default)]
pub struct ParsedHeaders {
    pub from: String,
    pub subject: String,
    pub content_type: String,
    pub transfer_enc: String,
    pub internal_ts: Option<i64>,
}

#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct ParsedEmail {
    #[allow(dead_code)]
    pub from: String,
    pub subject: String,
    pub body: String,
    pub internal_ts: Option<i64>,
}

pub fn decode_base64(input: &str) -> Vec<u8> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    for &b in input.as_bytes() {
        if let Some(v) = val(b) {
            buf[n] = v;
            n += 1;
            if n == 4 {
                out.push((buf[0] << 2) | (buf[1] >> 4));
                out.push((buf[1] << 4) | (buf[2] >> 2));
                out.push((buf[2] << 6) | buf[3]);
                n = 0;
            }
        } else if b == b'=' {
            if n == 3 {
                out.push((buf[0] << 2) | (buf[1] >> 4));
                out.push((buf[1] << 4) | (buf[2] >> 2));
            } else if n == 2 {
                out.push((buf[0] << 2) | (buf[1] >> 4));
            }
            break;
        }
    }
    out
}

pub fn decode_quoted_printable(input: &str, underscore_is_space: bool) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'_' && underscore_is_space {
            out.push(b' ');
            i += 1;
            continue;
        }
        if b == b'=' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if bytes[i + 1] == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 2 < bytes.len() {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Converts UTF-8 bytes losslessly, falling back to ISO-8859-1 byte mapping for Latin accents.
pub fn bytes_to_text_utf8_or_latin1(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Decodes RFC 2047 encoded words (`=?utf-8?B?...?=` / `=?iso-8859-1?Q?...?=`).
pub fn decode_mime_header(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(q1) = after.find('?') else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let after_cs = &after[q1 + 1..];
        let Some(q2) = after_cs.find('?') else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let enc = &after_cs[..q2];
        let payload_start = &after_cs[q2 + 1..];
        let Some(end) = payload_start.find("?=") else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let payload = &payload_start[..end];
        let bytes = if enc.eq_ignore_ascii_case("B") {
            decode_base64(payload)
        } else if enc.eq_ignore_ascii_case("Q") {
            decode_quoted_printable(payload, true)
        } else {
            payload.as_bytes().to_vec()
        };
        out.push_str(&bytes_to_text_utf8_or_latin1(&bytes));
        rest = &payload_start[end + 2..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&p| p <= 10) {
            let ent = &after[..semi];
            let repl: Option<char> = match ent {
                "nbsp" => Some(' '),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "aacute" => Some('á'),
                "eacute" => Some('é'),
                "iacute" => Some('í'),
                "oacute" => Some('ó'),
                "uacute" => Some('ú'),
                "ntilde" => Some('ñ'),
                "Aacute" => Some('Á'),
                "Eacute" => Some('É'),
                "Iacute" => Some('Í'),
                "Oacute" => Some('Ó'),
                "Uacute" => Some('Ú'),
                "Ntilde" => Some('Ñ'),
                s if s.starts_with("#x") || s.starts_with("#X") => {
                    u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32)
                }
                s if s.starts_with('#') => s[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = repl {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Strips HTML comments, `<head>`, `<style>`, `<script>`, tags, and Spanish/numeric entities.
pub fn strip_html_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut skip_ranges: Vec<(usize, usize)> = Vec::new();
    for (open_pat, close_pat) in [
        ("<!--", "-->"),
        ("<head", "</head>"),
        ("<style", "</style>"),
        ("<script", "</script>"),
    ] {
        let mut cursor = 0;
        while let Some(s) = lower[cursor..].find(open_pat) {
            let abs_s = cursor + s;
            if let Some(e) = lower[abs_s..].find(close_pat) {
                let abs_e = abs_s + e + close_pat.len();
                skip_ranges.push((abs_s, abs_e));
                cursor = abs_e;
            } else {
                break;
            }
        }
    }

    let mut clean = String::with_capacity(raw.len().min(MAX_BODY_CHARS));
    let mut in_tag = false;
    let mut last_space = true;
    for (idx, ch) in raw.char_indices() {
        if skip_ranges.iter().any(|&(s, e)| idx >= s && idx < e) {
            continue;
        }
        if ch == '<' {
            in_tag = true;
            if !last_space {
                clean.push(' ');
                last_space = true;
            }
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if in_tag {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space {
                clean.push(' ');
                last_space = true;
            }
        } else {
            clean.push(ch);
            last_space = false;
        }
        if clean.len() >= MAX_BODY_CHARS {
            break;
        }
    }
    decode_html_entities(&clean).trim().to_string()
}

/// Extracts IMAP literals `{N}\r\n<N bytes>` paired with the preceding label chunk so
/// `BODY[HEADER.FIELDS ...]` and `BODY[TEXT]` are identified regardless of server ordering.
pub fn parse_imap_labeled_literals(raw: &str) -> Vec<(String, String)> {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut label_start = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'}') {
                let len_s = std::str::from_utf8(&bytes[i + 1..i + 1 + close_rel]).ok();
                let after = i + 1 + close_rel + 1;
                let nl_len = if bytes.get(after..after + 2) == Some(b"\r\n") {
                    2
                } else if bytes.get(after) == Some(&b'\n') {
                    1
                } else {
                    0
                };
                if nl_len > 0 {
                    if let Some(len) = len_s.and_then(|s| s.parse::<usize>().ok()) {
                        let start = after + nl_len;
                        let end = start.saturating_add(len).min(bytes.len());
                        let label_slice = &bytes[label_start..i];
                        let tail_from = label_slice.len().saturating_sub(140);
                        let label = bytes_to_text_utf8_or_latin1(&label_slice[tail_from..])
                            .to_ascii_uppercase();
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
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses `INTERNALDATE "27-Dec-2026 14:35:10 -0600"` into Unix UTC seconds.
pub fn parse_internaldate_unix(raw: &str) -> Option<i64> {
    let upper = raw.to_ascii_uppercase();
    let idx = upper.find("INTERNALDATE \"")?;
    let rest = &raw[idx + 14..];
    let end = rest.find('"')?;
    let mut sp = rest[..end].split_whitespace();
    let mut dp = sp.next()?.split('-');
    let day: u32 = dp.next()?.parse().ok()?;
    let mon = month_num(dp.next()?)?;
    let year: i64 = dp.next()?.parse().ok()?;
    let mut tp = sp.next()?.split(':');
    let hour: i64 = tp.next()?.parse().ok()?;
    let min: i64 = tp.next()?.parse().ok()?;
    let sec: i64 = tp.next()?.parse().ok()?;
    let tz_part = sp.next().unwrap_or("+0000");
    let tz_offset_sec = if tz_part.len() >= 5 {
        let sign = if tz_part.starts_with('-') { -1i64 } else { 1i64 };
        sign * (tz_part[1..3].parse::<i64>().ok()? * 3600 + tz_part[3..5].parse::<i64>().ok()? * 60)
    } else {
        0
    };
    Some(days_from_civil(year, mon, day) * 86_400 + hour * 3_600 + min * 60 + sec - tz_offset_sec)
}

fn unfold_headers(raw_hdr: &str) -> Vec<(String, String)> {
    let mut lines: Vec<String> = Vec::new();
    for line in raw_hdr.lines() {
        let clean = line.trim_end_matches('\r');
        if clean.is_empty() {
            break;
        }
        if (clean.starts_with(' ') || clean.starts_with('\t')) && !lines.is_empty() {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(clean.trim());
            }
        } else {
            lines.push(clean.to_string());
        }
    }
    lines
        .into_iter()
        .filter_map(|line| {
            let pos = line.find(':')?;
            Some((line[..pos].trim().to_ascii_lowercase(), line[pos + 1..].trim().to_string()))
        })
        .collect()
}

fn extract_boundary(content_type: &str) -> Option<String> {
    let low = content_type.to_ascii_lowercase();
    let idx = low.find("boundary=")?;
    let rest = content_type[idx + 9..].trim_start();
    if let Some(q) = rest.strip_prefix('"') {
        return Some(q[..q.find('"')?].to_string());
    }
    let end = rest.find(';').unwrap_or(rest.len());
    let b = rest[..end].trim();
    (!b.is_empty()).then(|| b.to_string())
}

fn split_part_headers_body(part: &str) -> (&str, &str) {
    if let Some(p) = part.find("\r\n\r\n") {
        (&part[..p], &part[p + 4..])
    } else if let Some(p) = part.find("\n\n") {
        (&part[..p], &part[p + 2..])
    } else {
        ("", part)
    }
}

fn push_bounded(dst: &mut String, piece: &str) {
    let t = piece.trim();
    if t.is_empty() || dst.len() >= MAX_BODY_CHARS {
        return;
    }
    if !dst.is_empty() {
        dst.push(' ');
    }
    let remain = MAX_BODY_CHARS - dst.len();
    if t.len() <= remain {
        dst.push_str(t);
    } else {
        dst.push_str(&t[..t.floor_char_boundary(remain)]);
    }
}

fn decode_mime_body(content_type: &str, transfer_enc: &str, raw_body: &str, depth: u8) -> String {
    if depth > 3 {
        return String::new();
    }
    let ct_low = content_type.to_ascii_lowercase();
    let enc_low = transfer_enc.trim().to_ascii_lowercase();

    if ct_low.contains("multipart/") || raw_body.contains("\r\n--") {
        if let Some(boundary) = extract_boundary(content_type) {
            let marker = format!("--{boundary}");
            let mut combined = String::new();
            for chunk in raw_body.split(&marker).skip(1) {
                let c = chunk.trim_start_matches(['\r', '\n']);
                if c.is_empty() || c.starts_with("--") {
                    continue;
                }
                let (ph_raw, pb_raw) = split_part_headers_body(c);
                let ph = unfold_headers(ph_raw);
                let sub_ct = ph.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str()).unwrap_or("text/plain");
                let sub_te = ph.iter().find(|(k, _)| k == "content-transfer-encoding").map(|(_, v)| v.as_str()).unwrap_or("7bit");
                let decoded = decode_mime_body(sub_ct, sub_te, pb_raw, depth + 1);
                push_bounded(&mut combined, &decoded);
            }
            if !combined.is_empty() {
                return combined;
            }
        }
    }

    if ct_low.starts_with("image/") || ct_low.starts_with("audio/") || ct_low.starts_with("video/")
        || ct_low.starts_with("application/pdf") || ct_low.starts_with("application/octet-stream")
    {
        return String::new();
    }

    let decoded_bytes = if enc_low.contains("base64") {
        decode_base64(raw_body)
    } else if enc_low.contains("quoted-printable") {
        decode_quoted_printable(raw_body, false)
    } else {
        raw_body.as_bytes().to_vec()
    };
    let text = bytes_to_text_utf8_or_latin1(&decoded_bytes);
    let looks_html = ct_low.contains("text/html") || {
        let low = text.to_ascii_lowercase();
        low.contains("<html") || low.contains("<div") || low.contains("<td") || low.contains("<p")
    };
    if looks_html { strip_html_text(&text) } else { text }
}

fn headers_from_raw_block(hdr_raw: &str, internal_ts: Option<i64>) -> ParsedHeaders {
    let h = unfold_headers(hdr_raw);
    let get = |key: &str| h.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("");
    ParsedHeaders {
        from: decode_mime_header(get("from")),
        subject: decode_mime_header(get("subject")),
        content_type: {
            let ct = get("content-type");
            if ct.is_empty() { "text/plain".into() } else { ct.to_string() }
        },
        transfer_enc: {
            let te = get("content-transfer-encoding");
            if te.is_empty() { "7bit".into() } else { te.to_string() }
        },
        internal_ts,
    }
}

fn find_header_and_body(labeled: &[(String, String)]) -> (Option<&str>, Option<&str>) {
    let mut hdr = None;
    let mut body = None;
    for (label, content) in labeled {
        if label.contains("HEADER.FIELDS") || label.contains("BODY[HEADER") {
            hdr = Some(content.as_str());
        } else if label.contains("BODY[TEXT") {
            body = Some(content.as_str());
        }
    }
    (hdr, body)
}

/// Parses headers from a step-1 `UID FETCH (INTERNALDATE BODY.PEEK[HEADER.FIELDS (...)])` reply.
pub fn parse_fetch_headers(raw_fetch: &str) -> ParsedHeaders {
    let internal_ts = parse_internaldate_unix(raw_fetch);
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (hdr_opt, _) = find_header_and_body(&labeled);
    if let Some(h) = hdr_opt.or_else(|| labeled.first().map(|(_, c)| c.as_str())) {
        headers_from_raw_block(h, internal_ts)
    } else {
        headers_from_raw_block(split_part_headers_body(raw_fetch).0, internal_ts)
    }
}

/// Decodes body text from a step-2 `UID FETCH (BODY.PEEK[TEXT]<0.262144>)` reply using `hdrs`.
pub fn parse_fetch_body_with_headers(raw_fetch: &str, hdrs: &ParsedHeaders) -> String {
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (_, body_opt) = find_header_and_body(&labeled);
    let raw_body = body_opt
        .or_else(|| labeled.first().map(|(_, c)| c.as_str()))
        .unwrap_or_else(|| split_part_headers_body(raw_fetch).1);
    decode_mime_body(&hdrs.content_type, &hdrs.transfer_enc, raw_body, 0)
}

#[cfg(test)]
pub fn extract_email_message(raw_fetch: &str) -> ParsedEmail {
    let internal_ts = parse_internaldate_unix(raw_fetch);
    let labeled = parse_imap_labeled_literals(raw_fetch);
    let (hdr_opt, body_opt) = find_header_and_body(&labeled);
    let (hdr_raw, body_raw) = match (hdr_opt, body_opt) {
        (Some(h), Some(b)) => (h, b),
        (Some(h), None) => (h, ""),
        (None, Some(b)) => ("", b),
        (None, None) if labeled.len() == 1 => split_part_headers_body(&labeled[0].1),
        (None, None) => split_part_headers_body(raw_fetch),
    };
    let hdrs = headers_from_raw_block(hdr_raw, internal_ts);
    let body = decode_mime_body(&hdrs.content_type, &hdrs.transfer_enc, body_raw, 0);
    ParsedEmail {
        from: hdrs.from,
        subject: hdrs.subject,
        body,
        internal_ts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_rfc2047_base64_and_qp() {
        assert_eq!(decode_mime_header("=?UTF-8?B?Q8OzZGlnbyA0ODI5MTA=?="), "Código 482910");
        assert_eq!(decode_mime_header("=?UTF-8?Q?Tu_clave_de_acceso?="), "Tu clave de acceso");
    }

    #[test]
    fn handles_gmail_body_before_header_literal_order() {
        let html_body = "<html><body><p>Tu c=C3=B3digo de verificaci=C3=B3n es <b>654321</b></p></body></html>";
        let hdr = "From: Security <no-reply@example.com>\r\nSubject: =?UTF-8?B?Q8OzZGlnbyBkZSB2ZXJpZmljYWNpw7Nu?=\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
        let raw = format!(
            "* 41220 FETCH (UID 42083 INTERNALDATE \"27-Dec-2026 20:58:39 +0000\" BODY[TEXT]<0> {{{}}}\r\n{html_body} BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{hdr})\r\nF11 OK Success\r\n",
            html_body.len(),
            hdr.len()
        );
        let msg = extract_email_message(&raw);
        assert_eq!(msg.subject, "Código de verificación");
        assert!(msg.body.contains("654321"), "body was: {}", msg.body);
        assert!(msg.internal_ts.is_some());
    }

    #[test]
    fn parses_two_step_header_and_body_fetch() {
        let hdr_raw = "From: Portal <noreply@example.edu>\r\nSubject: Verificacion\r\nContent-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n";
        let step1 = format!(
            "* 1 FETCH (UID 42082 INTERNALDATE \"27-Dec-2026 20:57:44 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)] {{{}}}\r\n{hdr_raw})\r\nF1 OK\r\n",
            hdr_raw.len()
        );
        let hdrs = parse_fetch_headers(&step1);
        let b64 = "PGRpdj5UdSBjw7NkaWdvIGRlIGNvbmZpcm1hY2nDs24gZXMgPGI+NDgyOTEwPC9iPi48L2Rpdj4=";
        let body_part = format!("--b1\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{b64}\r\n--b1--\r\n");
        let step2 = format!("* 1 FETCH (UID 42082 BODY[TEXT]<0> {{{}}}\r\n{body_part})\r\nF2 OK\r\n", body_part.len());
        let body = parse_fetch_body_with_headers(&step2, &hdrs);
        assert!(body.contains("482910"));
    }

    #[test]
    fn parses_internaldate_and_latin1() {
        assert_eq!(parse_internaldate_unix("* 1 FETCH (INTERNALDATE \"01-Jan-1970 01:00:00 +0100\")"), Some(0));
        assert_eq!(bytes_to_text_utf8_or_latin1(&[b'c', 0xF3, b'd', b'i', b'g', b'o']), "código");
    }
}
