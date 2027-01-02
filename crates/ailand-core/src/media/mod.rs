//! Pure Rust media models, LRC lyrics parser, and dominant album-aura extractor.

mod aura;
mod clock;
mod lyrics;
mod lyrics_converters;
mod lyrics_word;

pub use aura::{build_aura_wash, extract_aura_palette, extract_dominant_color};
pub use clock::PlaybackClock;
pub use lyrics::{
    active_lyric_at, active_lyric_line_at, format_duration_ms, parse_lrc,
    resolve_compact_lyric_text, sanitize_lyric_for_display, LyricLine,
};
pub use lyrics_converters::{parse_lyricsplus_to_elrc, parse_ttml_to_elrc};
pub use lyrics_word::{word_progress_at, LyricWord, WordSweepState};

use crate::theme::ColorRgba;

/// Decoded premultiplied BGRA artwork ready for zero-copy Direct2D upload.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaArtwork {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub pbgra: Vec<u8>,
}

/// Playback commands dispatched from UI to SMTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    Seek(u64),
    FocusApp,
    NextSession,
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
    pub session_count: usize,
    pub active_session_idx: usize,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub timeline_seq: u64,
    pub playback_rate: f64,
    pub artwork: Option<MediaArtwork>,
    pub aura_color: Option<ColorRgba>,
    pub aura_palette: Option<[ColorRgba; 3]>,
    pub aura_wash: Option<MediaArtwork>,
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
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase()
        )
    }

    pub fn active_lyric(&self, pos_ms: u64) -> Option<&str> {
        if self.lyrics.is_empty() {
            return None;
        }
        active_lyric_at(&self.lyrics, pos_ms)
    }

    pub fn active_lyric_line(&self, pos_ms: u64) -> Option<&LyricLine> {
        if self.lyrics.is_empty() {
            return None;
        }
        active_lyric_line_at(&self.lyrics, pos_ms)
    }

    pub fn has_word_synced_lyrics(&self) -> bool {
        self.lyrics.iter().any(|l| !l.words.is_empty())
    }
}

/// RFC-8259 string field extractor delegating to `ailand_core::json` (handles UTF-16 surrogates).
pub fn extract_json_string_field(json: &str, key: &str) -> Option<String> {
    crate::json::parse_json(json)?
        .get(key)?
        .as_str()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_string_with_escapes() {
        let json = r#"{"id":1,"syncedLyrics":"[00:01.00] Hola \"mundo\"\n[00:03.00] Caf\u00e9","plainLyrics":null}"#;
        let synced = extract_json_string_field(json, "syncedLyrics").unwrap();
        assert_eq!(synced, "[00:01.00] Hola \"mundo\"\n[00:03.00] Café");
        assert_eq!(extract_json_string_field(json, "plainLyrics"), None);
    }

    #[test]
    fn track_key_lowercases_unicode() {
        let s = MediaSnapshot {
            has_media: true,
            artist: "JOSÉ GONZÁLEZ".into(),
            title: "CORAZÓN".into(),
            ..Default::default()
        };
        assert_eq!(s.track_key(), "josé gonzález|corazón");
    }
}
