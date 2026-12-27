//! Lightweight zero-dependency MIME header (RFC 2047), base64, quoted-printable,
//! and HTML stripping helpers for IMAP OTP email bodies.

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

/// Decodes RFC 2047 encoded words (`=?utf-8?B?...?=` / `=?utf-8?Q?...?=`).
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
        out.push_str(&String::from_utf8_lossy(&bytes));
        rest = &payload_start[end + 2..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Strips HTML `<head>`, `<style>`, `<script>`, tags, and common entities into plain text.
pub fn strip_html_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut skip_ranges: Vec<(usize, usize)> = Vec::new();
    for tag in ["head", "style", "script"] {
        let open_pat = format!("<{tag}");
        let close_pat = format!("</{tag}>");
        let mut cursor = 0;
        while let Some(s) = lower[cursor..].find(&open_pat) {
            let abs_s = cursor + s;
            if let Some(e) = lower[abs_s..].find(&close_pat) {
                let abs_e = abs_s + e + close_pat.len();
                skip_ranges.push((abs_s, abs_e));
                cursor = abs_e;
            } else {
                break;
            }
        }
    }

    let mut clean = String::with_capacity(raw.len().min(16_000));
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
        if clean.len() >= 16_000 {
            break;
        }
    }
    clean
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Extracts `Subject`, `From`, and readable body text (max 16 KB) from a raw IMAP FETCH reply.
pub fn extract_email_fields(raw_fetch: &str) -> (String, String, String) {
    let mut subject = String::new();
    let mut from = String::new();
    for line in raw_fetch.lines() {
        let low = line.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("subject:") {
            let off = line.len() - rest.len();
            subject = decode_mime_header(&line[off..]);
        } else if let Some(rest) = low.strip_prefix("from:") {
            let off = line.len() - rest.len();
            from = decode_mime_header(&line[off..]);
        }
    }
    let body_raw = if let Some(idx) = raw_fetch.find("\r\n\r\n") {
        &raw_fetch[idx + 4..]
    } else if let Some(idx) = raw_fetch.find("\n\n") {
        &raw_fetch[idx + 2..]
    } else {
        raw_fetch
    };
    let body_trimmed = if body_raw.len() > 16_000 {
        &body_raw[..16_000]
    } else {
        body_raw
    };
    let body = if body_trimmed.to_ascii_lowercase().contains("<html")
        || body_trimmed.contains("<div")
        || body_trimmed.contains("<td")
    {
        strip_html_text(body_trimmed)
    } else {
        String::from_utf8_lossy(&decode_quoted_printable(body_trimmed, false)).into_owned()
    };
    (from, subject, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_rfc2047_base64_and_qp() {
        assert_eq!(
            decode_mime_header("=?UTF-8?B?Q8OzZGlnbyA0ODI5MTA=?="),
            "Código 482910"
        );
        assert_eq!(
            decode_mime_header("=?UTF-8?Q?Tu_clave_de_acceso?="),
            "Tu clave de acceso"
        );
    }

    #[test]
    fn strips_html_noise_and_keeps_otp_text() {
        let html = "<html><head><style>body{color:red}</style></head><body><div>Tu código es <b>482910</b>&nbsp;ahora.</div><script>var x=1;</script></body></html>";
        let plain = strip_html_text(html);
        assert!(plain.contains("482910"));
        assert!(!plain.contains("color:red"));
        assert!(!plain.contains("var x=1"));
    }
}
