//! MIME transfer-encoding, RFC 2047 header, charset, and HTML stripping decoders.

pub(super) const MAX_BODY_CHARS: usize = 24_000;

pub fn decode_base64(input: &str) -> Vec<u8> {
    ailand_core::base64::decode_mime(input)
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
            if bytes[i + 1] == b'\n' { i += 2; continue; }
            if bytes[i + 1] == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' { i += 3; continue; }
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

pub fn bytes_to_text_utf8_or_latin1(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

pub fn decode_mime_header(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(q1) = after.find('?') else { out.push_str("=?"); rest = after; continue; };
        let after_cs = &after[q1 + 1..];
        let Some(q2) = after_cs.find('?') else { out.push_str("=?"); rest = after; continue; };
        let enc = &after_cs[..q2];
        let payload_start = &after_cs[q2 + 1..];
        let Some(end) = payload_start.find("?=") else { out.push_str("=?"); rest = after; continue; };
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
                "nbsp" => Some(' '), "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'),
                "quot" => Some('"'), "apos" => Some('\''), "aacute" => Some('á'), "eacute" => Some('é'),
                "iacute" => Some('í'), "oacute" => Some('ó'), "uacute" => Some('ú'), "ntilde" => Some('ñ'),
                "Aacute" => Some('Á'), "Eacute" => Some('É'), "Iacute" => Some('Í'), "Oacute" => Some('Ó'),
                "Uacute" => Some('Ú'), "Ntilde" => Some('Ñ'),
                s if s.starts_with("#x") || s.starts_with("#X") => u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32),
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

pub fn strip_html_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut skip_ranges: Vec<(usize, usize)> = Vec::new();
    for (open_pat, close_pat) in [("<!--", "-->"), ("<head", "</head>"), ("<style", "</style>"), ("<script", "</script>")] {
        let mut cursor = 0;
        while let Some(s) = lower[cursor..].find(open_pat) {
            let abs_s = cursor + s;
            if let Some(e) = lower[abs_s..].find(close_pat) {
                let abs_e = abs_s + e + close_pat.len();
                skip_ranges.push((abs_s, abs_e));
                cursor = abs_e;
            } else { break; }
        }
    }
    let mut clean = String::with_capacity(raw.len().min(MAX_BODY_CHARS));
    let mut in_tag = false;
    let mut last_space = true;
    for (idx, ch) in raw.char_indices() {
        if skip_ranges.iter().any(|&(s, e)| idx >= s && idx < e) { continue; }
        if ch == '<' {
            in_tag = true;
            if !last_space { clean.push(' '); last_space = true; }
            continue;
        }
        if ch == '>' { in_tag = false; continue; }
        if in_tag { continue; }
        if ch.is_whitespace() {
            if !last_space { clean.push(' '); last_space = true; }
        } else {
            clean.push(ch);
            last_space = false;
        }
        if clean.len() >= MAX_BODY_CHARS { break; }
    }
    decode_html_entities(&clean).trim().to_string()
}
