//! Pure Rust media models, LRC lyrics parser, dominant album-aura extractor, and JSON helper.

use crate::theme::ColorRgba;

/// Decoded premultiplied BGRA artwork ready for zero-copy Direct2D upload.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaArtwork {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub pbgra: Vec<u8>,
}

/// One timestamped lyric line from an `.lrc` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

/// Playback commands dispatched from UI to SMTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    TogglePlayPause,
    NextTrack,
    PrevTrack,
}

/// Immutable media snapshot shared between `ailand-media`, `ailand-platform`, and `ailand-render`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaSnapshot {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub artwork: Option<MediaArtwork>,
    pub aura_color: Option<ColorRgba>,
    pub lyrics: Vec<LyricLine>,
    pub lyrics_track_key: String,
    pub audio_bars: [f32; 5],
}

impl MediaSnapshot {
    /// Normalized cache/comparison key `"artist|title"`.
    pub fn track_key(&self) -> String {
        if !self.has_media || self.title.trim().is_empty() {
            return String::new();
        }
        format!(
            "{}|{}",
            self.artist.trim().to_ascii_lowercase(),
            self.title.trim().to_ascii_lowercase()
        )
    }

    pub fn active_lyric(&self, pos_ms: u64) -> Option<&str> {
        if self.lyrics.is_empty() {
            return None;
        }
        active_lyric_at(&self.lyrics, pos_ms)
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
        1 => frac_digits.parse::<u64>().ok()? * 100,
        2 => frac_digits.parse::<u64>().ok()? * 10,
        _ => frac_digits[..3].parse::<u64>().ok()?,
    };
    Some(mins * 60_000 + secs * 1_000 + ms)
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

/// Extracts a vibrant dominant accent color from premultiplied BGRA pixels.
/// Drops near-black, near-white, and desaturated grey pixels, weighting by saturation squared.
pub fn extract_dominant_color(pbgra: &[u8]) -> Option<ColorRgba> {
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_w = 0.0f64;

    for px in pbgra.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        if a < 0.25 {
            continue;
        }
        // Unpremultiply safely.
        let b = (px[0] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let r = (px[2] as f32 / 255.0 / a).clamp(0.0, 1.0);

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if max_c < 0.16 || min_c > 0.90 {
            continue;
        }
        let sat = if max_c > 0.001 { chroma / max_c } else { 0.0 };
        if sat < 0.20 {
            continue;
        }
        let weight = (sat * sat * (0.4 + 0.6 * max_c)) as f64;
        sum_r += r as f64 * weight;
        sum_g += g as f64 * weight;
        sum_b += b as f64 * weight;
        sum_w += weight;
    }

    if sum_w <= 0.01 {
        return None;
    }
    let mut r = (sum_r / sum_w) as f32;
    let mut g = (sum_g / sum_w) as f32;
    let mut b = (sum_b / sum_w) as f32;

    // Ensure readable vibrancy on dark smoked glass (min perceived luma ~0.50).
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.50 && luma > 0.01 {
        let boost = (0.52 / luma).min(1.85);
        r = (r * boost).clamp(0.0, 1.0);
        g = (g * boost).clamp(0.0, 1.0);
        b = (b * boost).clamp(0.0, 1.0);
    }
    Some(ColorRgba::new(r, g, b, 1.0))
}

/// Minimal RFC-8259 string field extractor (handles escapes without pulling in `serde_json`).
pub fn extract_json_string_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0;
    while let Some(pos) = json[search_from..].find(&needle) {
        let after_key = search_from + pos + needle.len();
        let rest = json[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val = after_colon.trim_start();
            if val.starts_with("null") {
                return None;
            }
            if let Some(after_quote) = val.strip_prefix('"') {
                return parse_json_string_literal(after_quote);
            }
        }
        search_from = after_key;
    }
    None
}

fn parse_json_string_literal(src: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = src.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

/// Formats milliseconds as `m:ss`.
pub fn format_duration_ms(ms: u64) -> String {
    let total_sec = ms / 1000;
    let mins = total_sec / 60;
    let secs = total_sec % 60;
    format!("{mins}:{secs:02}")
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
        assert_eq!(lines[1].time_ms, 12_500);
        assert_eq!(lines[2].time_ms, 20_000);
        assert_eq!(active_lyric_at(&lines, 4_000), None);
        assert_eq!(active_lyric_at(&lines, 6_000), Some("Repeated"));
        assert_eq!(active_lyric_at(&lines, 15_000), Some("Second line"));
    }

    #[test]
    fn extracts_dominant_vibrant_color_ignoring_grey() {
        // 2 grey pixels + 2 bright coral-pink pixels (BGRA).
        let pbgra = [
            128, 128, 128, 255, // grey
            20, 20, 20, 255, // near black
            140, 80, 240, 255, // vibrant pink-red
            140, 80, 240, 255,
        ];
        let col = extract_dominant_color(&pbgra).expect("should find vibrant color");
        assert!(col.r > col.g && col.r > col.b, "unexpected color: {col:?}");
    }

    #[test]
    fn extracts_json_string_with_escapes() {
        let json = r#"{"id":1,"syncedLyrics":"[00:01.00] Hola \"mundo\"\n[00:03.00] Caf\u00e9","plainLyrics":null}"#;
        let synced = extract_json_string_field(json, "syncedLyrics").unwrap();
        assert_eq!(synced, "[00:01.00] Hola \"mundo\"\n[00:03.00] Café");
        assert_eq!(extract_json_string_field(json, "plainLyrics"), None);
    }
}
