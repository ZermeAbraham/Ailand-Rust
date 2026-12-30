//! LRC lyrics parser, sanitization, and compact verse resolution.

use super::MediaSnapshot;

/// One timestamped lyric line from an `.lrc` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

/// Strips musical note glyphs (`♩♪♫♬`) that trigger DirectWrite font fallback spikes.
pub fn sanitize_lyric_for_display(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for ch in text.chars() {
        if matches!(ch, '\u{2669}' | '\u{266a}' | '\u{266b}' | '\u{266c}') {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Resolves the single-line Nusa-style compact pill label.
pub fn resolve_compact_lyric_text(media: &MediaSnapshot, pos_ms: u64, show_lyrics: bool) -> String {
    if !media.has_media {
        return String::new();
    }
    if show_lyrics && media.is_playing {
        if let Some(lyric) = media.active_lyric(pos_ms) {
            let clean = sanitize_lyric_for_display(lyric);
            if !clean.is_empty() {
                return clean;
            }
        }
    }
    if show_lyrics && !media.artist.trim().is_empty() {
        format!("{} — {}", media.title.trim(), media.artist.trim())
    } else if !media.title.trim().is_empty() {
        media.title.trim().to_string()
    } else {
        String::from("Reproduciendo")
    }
}

/// Parses `[mm:ss.xx]` and `[mm:ss.xxx]` timestamps (including multi-tag lines) sorted by time.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_idx];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                rest = after_open[close_idx + 1..].trim_start();
            } else {
                break;
            }
        }
        let text = rest.trim();
        if timestamps.is_empty() || text.is_empty() {
            continue;
        }
        for time_ms in timestamps {
            out.push(LyricLine {
                time_ms,
                text: text.to_string(),
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (sec_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, f),
        None => (sec_part, "0"),
    };
    let secs: u64 = sec_str.trim().parse().ok()?;
    let frac_digits = frac_str.trim();
    let ms: u64 = match frac_digits.len() {
        0 => 0,
        1 => frac_digits.parse::<u64>().ok()?.saturating_mul(100),
        2 => frac_digits.parse::<u64>().ok()?.saturating_mul(10),
        _ => frac_digits.get(..3)?.parse::<u64>().ok()?,
    };
    Some(
        mins.saturating_mul(60_000)
            .saturating_add(secs.saturating_mul(1_000))
            .saturating_add(ms),
    )
}

/// Binary-search lookup for the active lyric line at `pos_ms`.
pub fn active_lyric_at(lines: &[LyricLine], pos_ms: u64) -> Option<&str> {
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        None
    } else {
        Some(lines[idx - 1].text.as_str())
    }
}

/// Formats milliseconds as `m:ss`.
pub fn format_duration_ms(ms: u64) -> String {
    let total_sec = ms / 1000;
    format!("{}:{:02}", total_sec / 60, total_sec % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_multi_tags_and_sorts() {
        let raw = "[00:12.50]Second line\n[00:05.100][00:20.00]Repeated\n[ar:Artist]\n";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 5_100);
        assert_eq!(lines[0].text, "Repeated");
        assert_eq!(active_lyric_at(&lines, 4_000), None);
        assert_eq!(active_lyric_at(&lines, 6_000), Some("Repeated"));
        assert_eq!(active_lyric_at(&lines, 15_000), Some("Second line"));
    }
}
