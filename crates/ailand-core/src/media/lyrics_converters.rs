//! Converters from LyricsPlus/KPOE v2 JSON and Apple/Better Lyrics TTML into compact Enhanced LRC.

use std::fmt::Write;

use crate::json::parse_json;

fn push_elrc_ts(out: &mut String, open: char, close: char, ms: u64) {
    let mins = ms / 60_000;
    let secs = (ms / 1_000) % 60;
    let frac = ms % 1_000;
    let _ = write!(out, "{open}{mins:02}:{secs:02}.{frac:03}{close}");
}

fn push_line_breaks(out: &mut String, prev_end: Option<u64>, next_start: u64) {
    if let Some(pe) = prev_end {
        if next_start > pe.saturating_add(4_500) {
            push_elrc_ts(out, '[', ']', pe);
            out.push('\n');
        }
    }
}

/// Converts LyricsPlus/KPOE v2 word-synced JSON into compact Enhanced LRC.
pub fn parse_lyricsplus_to_elrc(json: &str) -> Option<String> {
    let root = parse_json(json)?;
    let type_ok = root
        .get("type")
        .and_then(|v| v.as_str())
        .is_some_and(|t| t.eq_ignore_ascii_case("word") || t.eq_ignore_ascii_case("syllable"));
    let lines = root.get("lyrics")?.as_array()?;
    let mut out = String::new();
    let mut prev_end: Option<u64> = None;
    let mut emitted = 0usize;

    for item in lines {
        let Some(syls) = item.get("syllabus").and_then(|v| v.as_array()) else { continue };
        if syls.is_empty() { continue; }
        let line_start = item
            .get("time").and_then(|v| v.as_f64()).filter(|n| *n >= 0.0).map(|n| n.round() as u64)
            .or_else(|| syls.first()?.get("time")?.as_f64().map(|n| n.max(0.0).round() as u64))?;
        let line_dur = item.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0).round() as u64;

        push_line_breaks(&mut out, prev_end, line_start);
        push_elrc_ts(&mut out, '[', ']', line_start);

        let mut last_end = line_start;
        let mut valid_syls = 0usize;
        for syl in syls {
            let Some(text) = syl.get("text").and_then(|v| v.as_str()) else { continue };
            let Some(t) = syl.get("time").and_then(|v| v.as_f64()) else { continue };
            let start = t.max(0.0).round() as u64;
            let dur = syl.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0).round() as u64;
            let end = start.saturating_add(dur);
            if valid_syls > 0 && start > last_end.saturating_add(40) {
                push_elrc_ts(&mut out, '<', '>', last_end);
            }
            push_elrc_ts(&mut out, '<', '>', start);
            for ch in text.chars() {
                if !matches!(ch, '\n' | '\r' | '<' | '>') {
                    out.push(ch);
                }
            }
            last_end = end.max(start);
            valid_syls += 1;
        }
        if valid_syls == 0 { continue; }
        let final_end = line_start.saturating_add(line_dur).max(last_end);
        push_elrc_ts(&mut out, '<', '>', final_end);
        out.push('\n');
        prev_end = Some(final_end);
        emitted += 1;
    }

    if emitted == 0 || (!type_ok && emitted == 0) { None } else { Some(out) }
}

fn parse_ttml_time(s: &str) -> Option<u64> {
    let trimmed = s.trim().trim_end_matches('s');
    let parts: Vec<&str> = trimmed.split(':').collect();
    let (h, m, sec_str) = match parts.as_slice() {
        [sec] => (0u64, 0u64, *sec),
        [min, sec] => (0u64, min.parse::<u64>().ok()?, *sec),
        [hr, min, sec] => (hr.parse::<u64>().ok()?, min.parse::<u64>().ok()?, *sec),
        _ => return None,
    };
    let (whole, frac) = match sec_str.split_once('.') {
        Some((w, f)) => (w.parse::<u64>().ok()?, f),
        None => (sec_str.parse::<u64>().ok()?, "0"),
    };
    let ms = match frac.len() {
        0 => 0,
        1 => frac.parse::<u64>().ok()? * 100,
        2 => frac.parse::<u64>().ok()? * 10,
        _ => frac.get(..3)?.parse::<u64>().ok()?,
    };
    Some(h * 3_600_000 + m * 60_000 + whole * 1_000 + ms)
}

fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while let Some(pos) = rest.find(name) {
        let prev_ok = pos == 0 || rest.as_bytes()[pos - 1].is_ascii_whitespace();
        let after = &rest[pos + name.len()..];
        if prev_ok {
            if let Some(val_start) = after.trim_start().strip_prefix('=') {
                let vs = val_start.trim_start();
                let quote = vs.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &vs[1..];
                    let end = inner.find(quote)?;
                    return Some(&inner[..end]);
                }
            }
        }
        rest = &rest[pos + name.len()..];
    }
    None
}

fn unescape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    if let Ok(code) = u32::from_str_radix(hex, 16) {
                        if let Some(c) = char::from_u32(code) { out.push(c); }
                    }
                } else if let Some(dec) = ent.strip_prefix('#') {
                    if let Ok(code) = dec.parse::<u32>() {
                        if let Some(c) = char::from_u32(code) { out.push(c); }
                    }
                } else {
                    out.push('&');
                    out.push_str(ent);
                    out.push(';');
                }
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Converts Apple Music / Better Lyrics word-timed TTML into compact Enhanced LRC.
pub fn parse_ttml_to_elrc(ttml: &str) -> Option<String> {
    let body_start = ttml.find("<body")?;
    let body = &ttml[body_start..];
    let body = &body[..body.find("</body>").unwrap_or(body.len())];
    let mut out = String::new();
    let mut prev_end: Option<u64> = None;
    let mut emitted = 0usize;
    let mut cursor = body;

    while let Some(p_idx) = cursor.find("<p ") {
        let p_open = &cursor[p_idx..];
        let Some(p_gt) = p_open.find('>') else { break };
        let p_attrs = &p_open[3..p_gt];
        let p_inner_all = &p_open[p_gt + 1..];
        let Some(p_close) = p_inner_all.find("</p>") else { break };
        let p_inner = &p_inner_all[..p_close];
        cursor = &p_inner_all[p_close + 4..];

        let line_start = xml_attr(p_attrs, "begin").and_then(parse_ttml_time);
        let line_end = xml_attr(p_attrs, "end").and_then(parse_ttml_time);
        let mut s_cur = p_inner;
        let mut spans: Vec<(u64, u64, String, bool)> = Vec::new();
        let mut bg_depth = 0usize;
        let mut pending_space = false;

        while let Some(lt) = s_cur.find('<') {
            if bg_depth == 0 && s_cur[..lt].chars().any(|c| c.is_whitespace()) {
                pending_space = true;
            }
            let tag_area = &s_cur[lt + 1..];
            let Some(gt) = tag_area.find('>') else { break };
            let tag = tag_area[..gt].trim();
            s_cur = &tag_area[gt + 1..];
            if tag.starts_with("/span") {
                bg_depth = bg_depth.saturating_sub(1);
                continue;
            }
            if !tag.starts_with("span") || tag.ends_with('/') { continue; }
            let attrs = tag.strip_prefix("span").unwrap_or("").trim();
            if bg_depth > 0 || attrs.contains("x-bg") {
                bg_depth += 1;
                continue;
            }
            let Some(end_span) = s_cur.find("</span>") else { break };
            let inner = unescape_xml(&s_cur[..end_span]);
            s_cur = &s_cur[end_span + 7..];
            if let (Some(sb), Some(se)) = (
                xml_attr(attrs, "begin").and_then(parse_ttml_time),
                xml_attr(attrs, "end").and_then(parse_ttml_time),
            ) {
                let add_space = pending_space && !spans.is_empty();
                spans.push((sb, se.max(sb), inner, add_space));
                pending_space = false;
            }
        }
        if spans.is_empty() { continue; }
        let start = line_start.unwrap_or(spans[0].0);
        push_line_breaks(&mut out, prev_end, start);
        push_elrc_ts(&mut out, '[', ']', start);
        let mut last_end = start;
        for (i, (sb, se, text, add_space)) in spans.iter().enumerate() {
            if *add_space { out.push(' '); }
            if i > 0 && *sb > last_end.saturating_add(40) {
                push_elrc_ts(&mut out, '<', '>', last_end);
            }
            push_elrc_ts(&mut out, '<', '>', *sb);
            for ch in text.chars() {
                if !matches!(ch, '\n' | '\r' | '<' | '>') {
                    out.push(ch);
                }
            }
            last_end = *se;
        }
        let end = line_end.unwrap_or(last_end).max(last_end);
        push_elrc_ts(&mut out, '<', '>', end);
        out.push('\n');
        prev_end = Some(end);
        emitted += 1;
    }

    (emitted > 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::parse_lrc;

    #[test]
    fn converts_lyricsplus_and_ttml_to_enhanced_lrc() {
        let json = r#"{"type":"Word","lyrics":[{"time":27395,"duration":1565,"text":"I call","syllabus":[{"time":27395,"duration":154,"text":"I "},{"time":27740,"duration":337,"text":"call"}]},{"time":35000,"duration":500,"text":"Back","syllabus":[{"time":35000,"duration":500,"text":"Back"}]}]}"#;
        let elrc = parse_lyricsplus_to_elrc(json).unwrap();
        let parsed = parse_lrc(&elrc);
        assert_eq!(parsed.len(), 3); // includes instrumental break at 28960
        assert_eq!(parsed[0].text, "I call");
        assert_eq!(parsed[0].words.len(), 2);
        assert_eq!(parsed[0].words[0].end_ms, 27_549);
        assert!(parsed[1].text.is_empty());
        assert_eq!(parsed[2].text, "Back");

        let ttml = r#"<tt><body><div begin="1.0"><p begin="27.395" end="28.960"><span begin="27.395" end="27.549">I</span> <span begin="27.549" end="27.900">try</span><span begin="27.900" end="28.500">na</span> <span begin="28.500" end="28.960">rock &amp; roll</span><span ttm:role="x-bg"><span begin="28.0" end="28.5">ooh</span></span></p></div></body></tt>"#;
        let ttml_elrc = parse_ttml_to_elrc(ttml).unwrap();
        let t_parsed = parse_lrc(&ttml_elrc);
        assert_eq!(t_parsed.len(), 1);
        assert_eq!(t_parsed[0].text, "I tryna rock & roll");
        assert_eq!(t_parsed[0].words.len(), 4);
        assert_eq!(t_parsed[0].words[0].utf16_start, 0);
        assert_eq!(t_parsed[0].words[0].utf16_len, 1);
        assert_eq!(t_parsed[0].words[1].utf16_start, 2);
        assert_eq!(t_parsed[0].words[2].utf16_start, 5);
    }
}
