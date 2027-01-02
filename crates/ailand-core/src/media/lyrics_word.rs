//! Word/syllable-synced Enhanced LRC model, inline tag parser, and sweep progress timing.

use super::lyrics::{parse_lrc_timestamp, sanitize_lyric_for_display, LyricLine};

/// One word or syllable span mapped to exact UTF-16 offsets inside `LyricLine::text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub utf16_start: u32,
    pub utf16_len: u32,
}

/// Real-time sweep progress along a word-synced `LyricLine`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordSweepState {
    pub word_idx: usize,
    pub utf16_start: u32,
    pub utf16_len: u32,
    pub word_frac: f32,
    pub line_done: bool,
}

#[inline]
fn is_note_glyph(ch: char) -> bool {
    matches!(ch, '\u{2669}' | '\u{266a}' | '\u{266b}' | '\u{266c}')
}

#[inline]
fn apply_offset(ms: u64, offset_ms: i64) -> u64 {
    (ms as i64 - offset_ms).max(0) as u64
}

fn push_sanitized_segment(out: &mut String, raw: &str, utf16_cursor: &mut u32) -> (u32, u32) {
    let mut start = *utf16_cursor;
    let mut len = 0u32;
    let mut saw_non_space = false;
    let mut pending_space = false;
    let prev_ends_space = out.ends_with(' ');

    for ch in raw.chars() {
        if is_note_glyph(ch) || ch.is_control() {
            continue;
        }
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space {
            let need_sep = if saw_non_space {
                !out.ends_with(' ')
            } else {
                !out.is_empty() && !prev_ends_space
            };
            if need_sep {
                out.push(' ');
                *utf16_cursor += 1;
                if saw_non_space {
                    len += 1;
                } else {
                    start = *utf16_cursor;
                }
            }
            pending_space = false;
        }
        if !saw_non_space {
            start = *utf16_cursor;
            saw_non_space = true;
        }
        out.push(ch);
        let u16_w = ch.len_utf16() as u32;
        *utf16_cursor += u16_w;
        len += u16_w;
    }

    if pending_space && !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
        *utf16_cursor += 1;
    }
    (start, len)
}

/// Parses an Enhanced LRC body containing inline `<mm:ss.xx>` / `<mm:ss.xxx>` tags.
/// Returns `(sanitized_text, words, explicit_line_end_ms)`.
pub(super) fn parse_enhanced_lrc_body(
    raw_body: &str,
    line_start_ms: u64,
    offset_ms: i64,
) -> (String, Vec<LyricWord>, Option<u64>) {
    if !raw_body.contains('<') {
        return (sanitize_lyric_for_display(raw_body), Vec::new(), None);
    }

    let mut out = String::with_capacity(raw_body.len());
    let mut words: Vec<LyricWord> = Vec::new();
    let mut utf16_cursor = 0u32;
    let mut rest = raw_body;
    let mut cur_ts: Option<u64> = None;
    let mut explicit_end: Option<u64> = None;
    let mut saw_tag = false;

    while let Some(open_idx) = rest.find('<') {
        let before = &rest[..open_idx];
        let after_open = &rest[open_idx + 1..];
        let Some(close_idx) = after_open.find('>') else {
            break;
        };
        let tag = after_open[..close_idx].trim();
        let Some(raw_ms) = parse_lrc_timestamp(tag) else {
            let literal = &rest[..open_idx + 1 + close_idx + 1];
            let (s, l) = push_sanitized_segment(&mut out, literal, &mut utf16_cursor);
            if l > 0 {
                let start_ms = cur_ts.unwrap_or(line_start_ms);
                words.push(LyricWord { start_ms, end_ms: 0, utf16_start: s, utf16_len: l });
            }
            rest = &after_open[close_idx + 1..];
            continue;
        };
        saw_tag = true;
        let adj_ms = apply_offset(raw_ms, offset_ms);
        let (s, l) = push_sanitized_segment(&mut out, before, &mut utf16_cursor);
        if l > 0 {
            let start_ms = cur_ts.unwrap_or(line_start_ms);
            words.push(LyricWord { start_ms, end_ms: adj_ms, utf16_start: s, utf16_len: l });
        } else if let Some(prev) = words.last_mut() {
            if prev.end_ms == 0 {
                prev.end_ms = adj_ms.max(prev.start_ms);
            }
        }
        cur_ts = Some(adj_ms);
        explicit_end = Some(adj_ms);
        rest = &after_open[close_idx + 1..];
    }

    if !saw_tag {
        return (sanitize_lyric_for_display(raw_body), Vec::new(), None);
    }

    let (s, l) = push_sanitized_segment(&mut out, rest, &mut utf16_cursor);
    if l > 0 {
        let start_ms = cur_ts.unwrap_or(line_start_ms);
        words.push(LyricWord { start_ms, end_ms: 0, utf16_start: s, utf16_len: l });
        explicit_end = None;
    }

    if out.ends_with(' ') {
        out.pop();
    }
    if words.is_empty() {
        return (out, Vec::new(), explicit_end);
    }

    let len = words.len();
    for i in 0..len {
        let start = words[i].start_ms;
        if words[i].end_ms <= start {
            words[i].end_ms = if i + 1 < len {
                words[i + 1].start_ms.max(start)
            } else {
                explicit_end.filter(|&e| e > start).unwrap_or(start + 350)
            };
        }
    }
    let line_end = explicit_end.or_else(|| words.last().map(|w| w.end_ms));
    (out, words, line_end)
}

/// Computes the active word and fractional sweep `[0.0..=1.0]` at `pos_ms`.
pub fn word_progress_at(line: &LyricLine, pos_ms: u64) -> Option<WordSweepState> {
    let words = &line.words;
    let first = words.first()?;
    let last = words.last()?;
    if pos_ms < first.start_ms {
        return Some(WordSweepState {
            word_idx: 0,
            utf16_start: first.utf16_start,
            utf16_len: first.utf16_len,
            word_frac: 0.0,
            line_done: false,
        });
    }
    if pos_ms >= last.end_ms {
        return Some(WordSweepState {
            word_idx: words.len() - 1,
            utf16_start: last.utf16_start,
            utf16_len: last.utf16_len,
            word_frac: 1.0,
            line_done: true,
        });
    }
    let idx = words.partition_point(|w| w.start_ms <= pos_ms).saturating_sub(1);
    let w = words[idx];
    let frac = if pos_ms >= w.end_ms {
        1.0
    } else {
        let span = w.end_ms.saturating_sub(w.start_ms).max(1) as f32;
        ((pos_ms.saturating_sub(w.start_ms)) as f32 / span).clamp(0.0, 1.0)
    };
    Some(WordSweepState {
        word_idx: idx,
        utf16_start: w.utf16_start,
        utf16_len: w.utf16_len,
        word_frac: frac,
        line_done: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::parse_lrc;

    #[test]
    fn parses_enhanced_lrc_syllables_pauses_and_offsets() {
        let raw = "[offset:+500]\n[00:10.000]<00:10.000>I <00:10.200>e<00:10.400>nough<00:11.000>\n";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "I enough");
        assert_eq!(lines[0].words.len(), 3);
        assert_eq!(lines[0].words[0].start_ms, 9_500);
        assert_eq!(lines[0].words[0].end_ms, 9_700);
        assert_eq!(lines[0].words[2].end_ms, 10_500);
        assert_eq!(word_progress_at(&lines[0], 9_400).unwrap().word_frac, 0.0);
        assert!((word_progress_at(&lines[0], 9_600).unwrap().word_frac - 0.5).abs() < 0.01);
        assert!(word_progress_at(&lines[0], 10_600).unwrap().line_done);
        let plain = parse_lrc("[00:05.00]Plain line");
        assert!(plain[0].words.is_empty());
        assert!(word_progress_at(&plain[0], 5_500).is_none());
    }
}
