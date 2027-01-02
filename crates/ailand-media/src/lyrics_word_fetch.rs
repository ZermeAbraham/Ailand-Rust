//! Word/syllable-synced lyrics fetcher (LyricsPlus/KPOE v2 + Better Lyrics TTML fallback).
//! Converts hits into compact Enhanced LRC so existing SQLite `lyrics_cache` stores them directly.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use ailand_core::{extract_json_string_field, parse_lyricsplus_to_elrc, parse_ttml_to_elrc};

use crate::lyrics::{clean_track_metadata, primary_artist, validate_lrc_for_duration};
use crate::lyrics_http::{url_encode, winhttp_get_https, LrcHttpResult};

const WORD_TIMEOUT_MS: i32 = 3000;
const LYRICSPLUS_HOST: &str = "lyricsplus.binimum.org";
const BETTER_LYRICS_HOST: &str = "lyrics-api.boidu.dev";
const MAX_UPGRADE_ATTEMPTS: usize = 256;

fn word_upgrade_attempted() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Marks `track_key` as having attempted a one-time word-sync upgrade from cached plain LRC.
/// Returns `true` if this caller should perform the upgrade attempt.
pub(super) fn claim_word_upgrade_attempt(track_key: &str) -> bool {
    let Ok(mut set) = word_upgrade_attempted().lock() else {
        return false;
    };
    if set.contains(track_key) {
        return false;
    }
    if set.len() >= MAX_UPGRADE_ATTEMPTS {
        set.clear();
    }
    set.insert(track_key.to_string());
    true
}

fn build_lyricsplus_path(title: &str, artist: &str, album: &str, duration_sec: u64) -> String {
    let mut path = format!(
        "/v2/lyrics/get?title={}&artist={}",
        url_encode(title),
        url_encode(artist),
    );
    if !album.is_empty() {
        path.push_str("&album=");
        path.push_str(&url_encode(album));
    }
    if duration_sec > 0 {
        path.push_str(&format!("&duration={duration_sec}"));
    }
    path.push_str("&source=apple,lyricsplus,musixmatch-word");
    path
}

fn try_lyricsplus(title: &str, artist: &str, album: &str, duration_sec: u64) -> Option<String> {
    let path = build_lyricsplus_path(title, artist, album, duration_sec);
    let LrcHttpResult::Ok(json) = winhttp_get_https(LYRICSPLUS_HOST, &path, WORD_TIMEOUT_MS)
    else {
        return None;
    };
    let elrc = parse_lyricsplus_to_elrc(&json)?;
    validate_lrc_for_duration(&elrc, duration_sec).then_some(elrc)
}

fn try_better_lyrics(title: &str, artist: &str, duration_sec: u64) -> Option<String> {
    let mut path = format!(
        "/getLyrics?s={}&a={}",
        url_encode(title),
        url_encode(artist),
    );
    if duration_sec > 0 {
        path.push_str(&format!("&d={duration_sec}"));
    }
    let LrcHttpResult::Ok(json) = winhttp_get_https(BETTER_LYRICS_HOST, &path, WORD_TIMEOUT_MS)
    else {
        return None;
    };
    let ttml = extract_json_string_field(&json, "ttml")?;
    let elrc = parse_ttml_to_elrc(&ttml)?;
    validate_lrc_for_duration(&elrc, duration_sec).then_some(elrc)
}

/// Fetches word-synced lyrics from LyricsPlus then Better Lyrics, returning validated Enhanced LRC.
pub(super) fn fetch_word_synced_lyrics(
    title: &str,
    artist: &str,
    album: &str,
    duration_sec: u64,
) -> Option<String> {
    let (clean_t, clean_a) = clean_track_metadata(title, artist);
    if clean_t.is_empty() || clean_a.is_empty() {
        return None;
    }
    let clean_alb = album.trim();

    if let Some(elrc) = try_lyricsplus(&clean_t, &clean_a, clean_alb, duration_sec) {
        return Some(elrc);
    }

    let prim_a = primary_artist(&clean_a);
    let has_alt_artist = !prim_a.is_empty() && prim_a != clean_a;
    if has_alt_artist {
        if let Some(elrc) = try_lyricsplus(&clean_t, &prim_a, "", duration_sec) {
            return Some(elrc);
        }
    }

    if let Some(elrc) = try_better_lyrics(&clean_t, &clean_a, duration_sec) {
        return Some(elrc);
    }
    if has_alt_artist {
        if let Some(elrc) = try_better_lyrics(&clean_t, &prim_a, duration_sec) {
            return Some(elrc);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_lyricsplus_query_with_optional_album_and_duration() {
        let with_all = build_lyricsplus_path("Blinding Lights", "The Weeknd", "After Hours", 200);
        assert!(with_all.starts_with("/v2/lyrics/get?title=Blinding%20Lights&artist=The%20Weeknd"));
        assert!(with_all.contains("&album=After%20Hours"));
        assert!(with_all.contains("&duration=200"));
        assert!(with_all.ends_with("&source=apple,lyricsplus,musixmatch-word"));

        let minimal = build_lyricsplus_path("Track", "Artist", "", 0);
        assert!(!minimal.contains("&album="));
        assert!(!minimal.contains("&duration="));
    }

    #[test]
    fn upgrade_attempt_tracker_deduplicates_per_track() {
        let key = "test-artist|test-track-upgrade-dedup";
        assert!(claim_word_upgrade_attempt(key));
        assert!(!claim_word_upgrade_attempt(key));
    }
}
