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

fn cp1252_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}', 0x82 => '\u{201A}', 0x83 => '\u{0192}', 0x84 => '\u{201E}',
        0x85 => '\u{2026}', 0x86 => '\u{2020}', 0x87 => '\u{2021}', 0x88 => '\u{02C6}',
        0x89 => '\u{2030}', 0x8A => '\u{0160}', 0x8B => '\u{2039}', 0x8C => '\u{0152}',
        0x8E => '\u{017D}', 0x91 => '\u{2018}', 0x92 => '\u{2019}', 0x93 => '\u{201C}',
        0x94 => '\u{201D}', 0x95 => '\u{2022}', 0x96 => '\u{2013}', 0x97 => '\u{2014}',
        0x98 => '\u{02DC}', 0x99 => '\u{2122}', 0x9A => '\u{0161}', 0x9B => '\u{203A}',
        0x9C => '\u{0153}', 0x9E => '\u{017E}', 0x9F => '\u{0178}',
        other => char::from(other),
    }
}

pub(super) fn decode_charset_bytes(charset: &str, bytes: &[u8]) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    if cs == "iso-8859-1" || cs == "latin1" || cs == "latin-1" {
        return bytes.iter().map(|&b| char::from(b)).collect();
    }
    if cs == "windows-1252" || cs == "cp1252" {
        return bytes.iter().map(|&b| cp1252_char(b)).collect();
    }
    bytes_to_text_utf8_or_latin1(bytes)
}

pub fn decode_mime_header(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut prev_was_encoded = false;
    while let Some(start) = rest.find("=?") {
        let between = &rest[..start];
        // RFC 2047 §6.2: ignore linear whitespace separating two adjacent encoded-words.
        if !(prev_was_encoded && between.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))) {
            out.push_str(between);
        }
        let after = &rest[start + 2..];
        let Some(q1) = after.find('?') else { out.push_str("=?"); rest = after; prev_was_encoded = false; continue; };
        let charset = &after[..q1];
        let after_cs = &after[q1 + 1..];
        let Some(q2) = after_cs.find('?') else { out.push_str("=?"); rest = after; prev_was_encoded = false; continue; };
        let enc = &after_cs[..q2];
        let payload_start = &after_cs[q2 + 1..];
        let Some(end) = payload_start.find("?=") else { out.push_str("=?"); rest = after; prev_was_encoded = false; continue; };
        let payload = &payload_start[..end];
        let bytes = if enc.eq_ignore_ascii_case("B") {
            decode_base64(payload)
        } else if enc.eq_ignore_ascii_case("Q") {
            decode_quoted_printable(payload, true)
        } else {
            payload.as_bytes().to_vec()
        };
        out.push_str(&decode_charset_bytes(charset, &bytes));
        rest = &payload_start[end + 2..];
        prev_was_encoded = true;
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub(super) fn decode_html_entities(input: &str) -> String {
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
        while cursor < lower.len() {
            let Some(s) = lower[cursor..].find(open_pat) else { break };
            let abs_s = cursor + s;
            if let Some(e) = lower[abs_s..].find(close_pat) {
                let abs_e = abs_s + e + close_pat.len();
                skip_ranges.push((abs_s, abs_e));
                cursor = abs_e;
            } else {
                // Truncated/unclosed tag (e.g. `<script` or `<style` cut at 64 KB): skip to EOF.
                skip_ranges.push((abs_s, raw.len()));
                break;
            }
        }
    }
    skip_ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(skip_ranges.len());
    for (s, e) in skip_ranges {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }

    let mut clean = String::with_capacity(raw.len().min(MAX_BODY_CHARS));
    let mut in_tag = false;
    let mut last_space = true;
    let mut range_idx = 0usize;
    for (idx, ch) in raw.char_indices() {
        while range_idx < merged.len() && idx >= merged[range_idx].1 {
            range_idx += 1;
        }
        if range_idx < merged.len() && idx >= merged[range_idx].0 {
            continue;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_html_skips_unclosed_style_and_script_linearly() {
        let html = "<div>Tu codigo es <b>654321</b></div><style>.a{color:red";
        assert_eq!(strip_html_text(html), "Tu codigo es 654321");
        let html2 = "<p>OK</p><script>var secret = 999999;";
        assert_eq!(strip_html_text(html2), "OK");
    }
}
