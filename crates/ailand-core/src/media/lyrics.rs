//! LRC lyrics parser, sanitization, and compact verse resolution.

use super::lyrics_word::{parse_enhanced_lrc_body, LyricWord};
use super::MediaSnapshot;

/// One timestamped lyric line from an `.lrc` or Enhanced LRC file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub end_ms: Option<u64>,
    pub text: String,
    pub words: Vec<LyricWord>,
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
    let title = media.title.trim();
    let artist = media.artist.trim();
    if show_lyrics && !artist.is_empty() && !title.is_empty() {
        format!("{title} — {artist}")
    } else if !title.is_empty() {
        title.to_string()
    } else if !artist.is_empty() {
        artist.to_string()
    } else {
        String::from("Reproduciendo")
    }
}

/// Parses `[mm:ss.xx]` / `[mm:ss.xxx]` timestamps (including multi-tag lines, empty instrumental
/// breaks, and `[offset:+/-ms]` metadata) sorted by adjusted time.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut offset_ms: i64 = 0;
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = after_open[..close_idx].trim();
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                rest = after_open[close_idx + 1..].trim_start();
            } else if let Some((k, v)) = tag.split_once(':') {
                if k.trim().eq_ignore_ascii_case("offset") {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        offset_ms = parsed.clamp(-60_000, 60_000);
                    }
                }
                break;
            } else {
                break;
            }
        }
        let raw_body = rest.trim();
        if timestamps.is_empty() {
            continue;
        }
        for time_ms in timestamps {
            let adj_start = (time_ms as i64 - offset_ms).max(0) as u64;
            let (text, words, end_ms) = parse_enhanced_lrc_body(raw_body, adj_start, offset_ms);
            out.push(LyricLine {
                time_ms: adj_start,
                end_ms,
                text,
                words,
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    for i in 0..out.len() {
        let next_start = out.get(i + 1).map(|l| l.time_ms);
        if let Some(last) = out[i].words.last_mut() {
            if last.end_ms <= last.start_ms {
                let fallback = last.start_ms.saturating_add(1_500);
                last.end_ms = next_start.map_or(fallback, |ns| ns.min(fallback).max(last.start_ms));
            }
        }
    }
    out
}

pub(super) fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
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

/// Binary-search lookup for the active lyric line at `pos_ms` (`None` on instrumental breaks).
pub fn active_lyric_line_at(lines: &[LyricLine], pos_ms: u64) -> Option<&LyricLine> {
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        None
    } else {
        let line = &lines[idx - 1];
        (!line.text.is_empty()).then_some(line)
    }
}

/// Binary-search lookup for the active lyric text at `pos_ms` (`None` on instrumental breaks).
pub fn active_lyric_at(lines: &[LyricLine], pos_ms: u64) -> Option<&str> {
    active_lyric_line_at(lines, pos_ms).map(|l| l.text.as_str())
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

    #[test]
    fn supports_lrc_offset_instrumental_breaks_and_artist_only_fallback() {
        let raw = "[offset:+500]\n[00:05.00]Start\n[00:10.00]\n[00:15.00]Back\n";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 4_500);
        assert_eq!(active_lyric_at(&lines, 5_000), Some("Start"));
        assert_eq!(active_lyric_at(&lines, 9_600), None);
        assert_eq!(active_lyric_at(&lines, 14_600), Some("Back"));

        let snap = MediaSnapshot {
            has_media: true,
            title: String::new(),
            artist: "Radiohead".into(),
            ..Default::default()
        };
        assert_eq!(resolve_compact_lyric_text(&snap, 0, true), "Radiohead");
    }
}
