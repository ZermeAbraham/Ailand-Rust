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
    Seek(u64),
    FocusApp,
}

/// Immutable media snapshot shared between `ailand-media`, `ailand-platform`, and `ailand-render`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaSnapshot {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub artwork: Option<MediaArtwork>,
    pub aura_color: Option<ColorRgba>,
    pub aura_palette: Option<[ColorRgba; 3]>,
    pub aura_wash: Option<MediaArtwork>,
    pub lyrics: Vec<LyricLine>,
    pub lyrics_track_key: String,
    pub audio_bars: [f32; 5],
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

/// Resolves the single-line Nusa-style compact pill label:
/// shows **ONLY** the active synced lyric verse while playing (no title duplication).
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
    let r = (sum_r / sum_w) as f32;
    let g = (sum_g / sum_w) as f32;
    let b = (sum_b / sum_w) as f32;

    Some(lift_vibrant(r, g, b))
}

fn lift_vibrant(mut r: f32, mut g: f32, mut b: f32) -> ColorRgba {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.50 && luma > 0.01 {
        let boost = (0.52 / luma).min(1.85);
        r = (r * boost).clamp(0.0, 1.0);
        g = (g * boost).clamp(0.0, 1.0);
        b = (b * boost).clamp(0.0, 1.0);
    }
    ColorRgba::new(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), 1.0)
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let d = max_c - min_c;
    let h = if d <= 1e-5 {
        0.0
    } else if (max_c - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max_c - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max_c <= 1e-5 { 0.0 } else { d / max_c };
    (h, s, max_c)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let hh = h.rem_euclid(1.0) * 6.0;
    let sector = hh.floor() as i32;
    let f = hh - sector as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match sector.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

fn hue_shift_rgb(c: ColorRgba, delta_turns: f32, sat_mul: f32, val_mul: f32) -> ColorRgba {
    let (h, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    let (r, g, b) = hsv_to_rgb(
        h + delta_turns,
        (s * sat_mul).clamp(0.0, 1.0),
        (v * val_mul).clamp(0.0, 1.0),
    );
    ColorRgba::new(r, g, b, 1.0)
}

fn circular_bin_dist(a: usize, b: usize, bins: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(bins - d)
}

/// Extracts 3 harmonic aura colors (primary, secondary, tertiary) from PBGRA artwork pixels.
pub fn extract_aura_palette(pbgra: &[u8]) -> Option<[ColorRgba; 3]> {
    const BINS: usize = 12;
    let mut sum_r = [0.0f64; BINS];
    let mut sum_g = [0.0f64; BINS];
    let mut sum_b = [0.0f64; BINS];
    let mut sum_w = [0.0f64; BINS];

    for px in pbgra.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        if a < 0.25 {
            continue;
        }
        let b = (px[0] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let r = (px[2] as f32 / 255.0 / a).clamp(0.0, 1.0);

        let (h, sat, max_c) = rgb_to_hsv(r, g, b);
        let min_c = r.min(g).min(b);
        if max_c < 0.16 || min_c > 0.90 || sat < 0.20 {
            continue;
        }
        let bin = ((h * BINS as f32) as usize).min(BINS - 1);
        let weight = (sat * sat * (0.4 + 0.6 * max_c)) as f64;
        sum_r[bin] += r as f64 * weight;
        sum_g[bin] += g as f64 * weight;
        sum_b[bin] += b as f64 * weight;
        sum_w[bin] += weight;
    }

    let mut primary_bin = 0usize;
    let mut primary_w = 0.0f64;
    for (i, &w) in sum_w.iter().enumerate() {
        if w > primary_w {
            primary_w = w;
            primary_bin = i;
        }
    }

    let bin_color = |i: usize| -> ColorRgba {
        let w = sum_w[i].max(1e-6);
        lift_vibrant(
            (sum_r[i] / w) as f32,
            (sum_g[i] / w) as f32,
            (sum_b[i] / w) as f32,
        )
    };

    let primary = if primary_w > 0.01 {
        bin_color(primary_bin)
    } else {
        extract_dominant_color(pbgra)?
    };

    let mut sec_bin: Option<usize> = None;
    let mut sec_w = 0.0f64;
    if primary_w > 0.01 {
        for (i, &w) in sum_w.iter().enumerate() {
            if circular_bin_dist(i, primary_bin, BINS) >= 2
                && w >= primary_w * 0.12
                && w > sec_w
            {
                sec_w = w;
                sec_bin = Some(i);
            }
        }
    }
    let secondary = sec_bin
        .map(bin_color)
        .unwrap_or_else(|| hue_shift_rgb(primary, 0.11, 0.92, 0.92));

    let mut ter_bin: Option<usize> = None;
    let mut ter_w = 0.0f64;
    if primary_w > 0.01 {
        for (i, &w) in sum_w.iter().enumerate() {
            let far_from_primary = circular_bin_dist(i, primary_bin, BINS) >= 2;
            let far_from_sec = sec_bin.is_none_or(|sb| circular_bin_dist(i, sb, BINS) >= 1);
            if far_from_primary && far_from_sec && w >= primary_w * 0.08 && w > ter_w {
                ter_w = w;
                ter_bin = Some(i);
            }
        }
    }
    let tertiary = ter_bin
        .map(bin_color)
        .unwrap_or_else(|| hue_shift_rgb(primary, -0.10, 0.88, 0.86));

    Some([primary, secondary, tertiary])
}

/// Builds a tiny 16x12 saturated, soft-blurred PBGRA wash texture (~768 bytes) for Album Aura.
pub fn build_aura_wash(pbgra: &[u8], src_w: u32, src_h: u32, id: u64) -> Option<MediaArtwork> {
    const WASH_W: usize = 16;
    const WASH_H: usize = 12;

    if src_w == 0 || src_h == 0 || pbgra.len() < (src_w as usize * src_h as usize * 4) {
        return None;
    }
    let sw = src_w as usize;
    let sh = src_h as usize;

    // Step A: box-downsample source into WASH_W x WASH_H float RGB grid.
    let mut buf = [[0.0f32; 3]; WASH_W * WASH_H];
    for wy in 0..WASH_H {
        let y0 = wy * sh / WASH_H;
        let y1 = ((wy + 1) * sh / WASH_H).max(y0 + 1).min(sh);
        for wx in 0..WASH_W {
            let x0 = wx * sw / WASH_W;
            let x1 = ((wx + 1) * sw / WASH_W).max(x0 + 1).min(sw);
            let mut sr = 0.0f32;
            let mut sg = 0.0f32;
            let mut sb = 0.0f32;
            let mut count = 0.0f32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let idx = (sy * sw + sx) * 4;
                    let a = pbgra[idx + 3] as f32 / 255.0;
                    if a < 0.01 {
                        continue;
                    }
                    let b = (pbgra[idx] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    let g = (pbgra[idx + 1] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    let r = (pbgra[idx + 2] as f32 / 255.0 / a).clamp(0.0, 1.0);
                    sr += r;
                    sg += g;
                    sb += b;
                    count += 1.0;
                }
            }
            let (mut r, mut g, mut b) = if count > 0.0 {
                (sr / count, sg / count, sb / count)
            } else {
                (0.06, 0.05, 0.08)
            };

            // Step B: saturate (1.38x) around luma and gently darken (0.72x).
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = ((luma + (r - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            g = ((luma + (g - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            b = ((luma + (b - luma) * 1.38) * 0.72).clamp(0.0, 1.0);
            buf[wy * WASH_W + wx] = [r, g, b];
        }
    }

    // Step C: 2 passes of edge-clamped 3x3 normalized box blur.
    let mut tmp = [[0.0f32; 3]; WASH_W * WASH_H];
    for _ in 0..2 {
        for y in 0..WASH_H {
            for x in 0..WASH_W {
                let mut ar = 0.0f32;
                let mut ag = 0.0f32;
                let mut ab = 0.0f32;
                for dy in -1i32..=1 {
                    let ny = (y as i32 + dy).clamp(0, WASH_H as i32 - 1) as usize;
                    for dx in -1i32..=1 {
                        let nx = (x as i32 + dx).clamp(0, WASH_W as i32 - 1) as usize;
                        let px = buf[ny * WASH_W + nx];
                        ar += px[0];
                        ag += px[1];
                        ab += px[2];
                    }
                }
                tmp[y * WASH_W + x] = [ar / 9.0, ag / 9.0, ab / 9.0];
            }
        }
        buf = tmp;
    }

    // Pack into premultiplied BGRA (a = 255).
    let mut out = Vec::with_capacity(WASH_W * WASH_H * 4);
    for px in buf {
        out.push((px[2].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push((px[1].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push((px[0].clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }

    Some(MediaArtwork {
        id,
        width: WASH_W as u32,
        height: WASH_H as u32,
        pbgra: out,
    })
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

    #[test]
    fn extracts_harmonic_aura_palette_and_builds_wash() {
        let dim = 16usize;
        let mut pbgra = vec![0u8; dim * dim * 4];
        for y in 0..dim {
            for x in 0..dim {
                let idx = (y * dim + x) * 4;
                if x < dim / 2 {
                    // Vibrant magenta-red
                    pbgra[idx] = 90;
                    pbgra[idx + 1] = 35;
                    pbgra[idx + 2] = 235;
                } else {
                    // Vibrant cyan-blue
                    pbgra[idx] = 240;
                    pbgra[idx + 1] = 175;
                    pbgra[idx + 2] = 30;
                }
                pbgra[idx + 3] = 255;
            }
        }
        let palette = extract_aura_palette(&pbgra).expect("should extract 3 colors");
        assert_eq!(palette.len(), 3);
        let wash = build_aura_wash(&pbgra, dim as u32, dim as u32, 42).expect("wash");
        assert_eq!(wash.width, 16);
        assert_eq!(wash.height, 12);
        assert_eq!(wash.id, 42);
        assert_eq!(wash.pbgra.len(), 16 * 12 * 4);
    }
}
