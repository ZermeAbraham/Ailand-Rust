//! On-demand synced lyrics via LRCLIB + shared `ailand-storage` cache.
//! Includes title noise stripping, minimum score gate, debounce, in-flight dedup,
//! and HTTP 404 vs transient error separation.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use ailand_core::{extract_json_string_field, parse_json, parse_lrc};
use ailand_storage::Storage;

use crate::lyrics_http::{url_encode, winhttp_get_lrclib, LrcHttpResult};
use crate::lyrics_word_fetch::{claim_word_upgrade_attempt, fetch_word_synced_lyrics};

const MISS_TTL: Duration = Duration::from_secs(600);
const DEBOUNCE_DELAY: Duration = Duration::from_millis(250);
const DURATION_WAIT_STEP: Duration = Duration::from_millis(50);
const DURATION_WAIT_MAX: Duration = Duration::from_millis(1500);
const MAX_DURATION_HARD_DIFF_SECS: f64 = 90.0;
const MAX_GET_DURATION_DIFF_SECS: f64 = 45.0;
const MIN_SEARCH_SCORE: i32 = 45;

fn miss_cache() -> &'static Mutex<HashMap<String, Instant>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn in_flight() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn latest_track_key() -> &'static Mutex<String> {
    static KEY: OnceLock<Mutex<String>> = OnceLock::new();
    KEY.get_or_init(|| Mutex::new(String::new()))
}

struct InFlightGuard(String);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = in_flight().lock() {
            set.remove(&self.0);
        }
    }
}

/// Strips noisy suffixes common on YouTube/streaming tracks while preserving `(Live)`/`(En Vivo)`.
pub fn clean_track_metadata(title: &str, artist: &str) -> (String, String) {
    let clean_artist = artist
        .trim()
        .strip_suffix("- Topic")
        .or_else(|| artist.trim().strip_suffix("– Topic"))
        .unwrap_or(artist.trim())
        .trim()
        .to_string();

    let mut clean_title = title.trim().to_string();
    const NOISE_KEYWORDS: &[&str] = &[
        "official video", "official audio", "official music video", "official lyric",
        "lyric video", "lyrics", "video oficial", "audio oficial", "remastered", "remaster",
        "hd", "4k", "feat.", "ft.", "visualizer", "mv",
    ];

    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut out = String::with_capacity(clean_title.len());
        let mut rest = clean_title.as_str();
        while let Some(s) = rest.find(open) {
            out.push_str(&rest[..s]);
            let after = &rest[s + open.len_utf8()..];
            if let Some(e) = after.find(close) {
                let inner = after[..e].to_lowercase();
                let is_noise = NOISE_KEYWORDS.iter().any(|kw| inner.contains(kw))
                    || (inner.len() == 4 && inner.chars().all(|c| c.is_ascii_digit()));
                if !is_noise {
                    out.push(open);
                    out.push_str(&after[..e]);
                    out.push(close);
                }
                rest = &after[e + close.len_utf8()..];
            } else {
                out.push(open);
                rest = after;
            }
        }
        out.push_str(rest);
        clean_title = out;
    }

    let final_title = clean_title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['-', '–', '|', ' '])
        .to_string();
    (if final_title.is_empty() { title.trim().to_string() } else { final_title }, clean_artist)
}

/// Removes any cached miss entry so a retry after `duration_ms > 0` arrives can re-query LRCLIB.
pub fn clear_miss_cache_entry(track_key: &str) {
    if let Ok(mut misses) = miss_cache().lock() {
        misses.remove(track_key);
    }
}

/// Extracts the primary artist name by splitting on common collaboration separators.
pub fn primary_artist(artist: &str) -> String {
    let trimmed = artist.trim();
    let lower = trimmed.to_lowercase();
    let mut cut = trimmed.len();
    for sep in [",", "&", ";", "·", " feat.", " feat ", " ft.", " ft ", " x "] {
        if let Some(pos) = lower.find(sep) {
            if pos > 0 && pos < cut {
                cut = pos;
            }
        }
    }
    trimmed[..cut].trim().to_string()
}

/// Validates that synced LRC content has at least one lyric line and fits within `duration_sec + 45s`.
pub fn validate_lrc_for_duration(lrc: &str, duration_sec: u64) -> bool {
    let lines = parse_lrc(lrc);
    if !lines.iter().any(|l| !l.text.trim().is_empty()) {
        return false;
    }
    if duration_sec == 0 {
        return true;
    }
    let last_ms = lines.iter().map(|l| l.time_ms).max().unwrap_or(0);
    last_ms <= duration_sec.saturating_add(45).saturating_mul(1_000)
}

fn duration_within_tolerance(item: &ailand_core::JsonValue, duration_sec: u64, max_diff: f64) -> bool {
    if duration_sec == 0 {
        return true;
    }
    let Some(d_got) = item.get("duration").and_then(|v| v.as_f64()) else {
        return true;
    };
    (d_got - duration_sec as f64).abs() <= max_diff
}

fn score_lrclib_candidate(
    item: &ailand_core::JsonValue,
    target_title: &str,
    target_artist: &str,
    duration_sec: u64,
) -> i32 {
    let t_want = target_title.trim().to_lowercase();
    let a_want = target_artist.trim().to_lowercase();
    let t_got = item
        .get("trackName")
        .or_else(|| item.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let a_got = item
        .get("artistName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let mut score = 0i32;
    if !t_want.is_empty() && !t_got.is_empty() {
        if t_got == t_want { score += 60; } else if t_got.contains(&t_want) || t_want.contains(&t_got) { score += 35; }
    }
    if !a_want.is_empty() && !a_got.is_empty() {
        if a_got == a_want { score += 45; } else if a_got.contains(&a_want) || a_want.contains(&a_got) { score += 25; }
    }
    if duration_sec > 0 {
        if let Some(d_got) = item.get("duration").and_then(|v| v.as_f64()) {
            let diff = (d_got - duration_sec as f64).abs();
            if diff <= 3.0 {
                score += 45;
            } else if diff <= 8.0 {
                score += 30;
            } else if diff <= 15.0 {
                score += 18;
            } else if diff <= 45.0 {
                score -= 10;
            } else {
                score -= 40;
            }
        }
    }
    score
}

fn pick_best_search_lyric(json: &str, clean_t: &str, clean_a: &str, duration_sec: u64) -> Option<String> {
    let root = parse_json(json)?;
    let mut best: Option<(i32, String)> = None;
    for item in root.as_array()? {
        let Some(lrc) = item.get("syncedLyrics").and_then(|v| v.as_str()) else { continue };
        if lrc.trim().is_empty() || !duration_within_tolerance(item, duration_sec, MAX_DURATION_HARD_DIFF_SECS) {
            continue;
        }
        let s = score_lrclib_candidate(item, clean_t, clean_a, duration_sec);
        if s >= MIN_SEARCH_SCORE && best.as_ref().is_none_or(|(bs, _)| s > *bs) {
            best = Some((s, lrc.to_string()));
        }
    }
    best.map(|(_, lrc)| lrc)
}

enum FetchOutcome {
    Found(String),
    RealMiss,
    Transient,
}

fn try_search_path(path: &str, clean_t: &str, clean_a: &str, duration_sec: u64) -> FetchOutcome {
    match winhttp_get_lrclib(path) {
        LrcHttpResult::Ok(json) => match pick_best_search_lyric(&json, clean_t, clean_a, duration_sec) {
            Some(lrc) => FetchOutcome::Found(lrc),
            None => FetchOutcome::RealMiss,
        },
        LrcHttpResult::NotFound => FetchOutcome::RealMiss,
        LrcHttpResult::TransientError => FetchOutcome::Transient,
    }
}

fn fetch_lrclib_synced(title: &str, artist: &str, duration_sec: u64) -> FetchOutcome {
    let (clean_t, clean_a) = clean_track_metadata(title, artist);
    if clean_t.is_empty() {
        return FetchOutcome::RealMiss;
    }
    let mut get_path = format!("/api/get?track_name={}&artist_name={}", url_encode(&clean_t), url_encode(&clean_a));
    if duration_sec > 0 {
        get_path.push_str(&format!("&duration={duration_sec}"));
    }
    match winhttp_get_lrclib(&get_path) {
        LrcHttpResult::Ok(json) => {
            let dur_ok = parse_json(&json)
                .map(|v| duration_within_tolerance(&v, duration_sec, MAX_GET_DURATION_DIFF_SECS))
                .unwrap_or(true);
            if dur_ok {
                if let Some(lrc) = extract_json_string_field(&json, "syncedLyrics") {
                    if !lrc.trim().is_empty() && validate_lrc_for_duration(&lrc, duration_sec) {
                        return FetchOutcome::Found(lrc);
                    }
                }
            }
        }
        LrcHttpResult::NotFound => {}
        LrcHttpResult::TransientError => return FetchOutcome::Transient,
    }

    let search_path = if !clean_a.is_empty() {
        format!("/api/search?track_name={}&artist_name={}", url_encode(&clean_t), url_encode(&clean_a))
    } else {
        format!("/api/search?q={}", url_encode(&clean_t))
    };
    let mut last = try_search_path(&search_path, &clean_t, &clean_a, duration_sec);
    if matches!(last, FetchOutcome::Found(_)) {
        return last;
    }

    let prim_a = primary_artist(&clean_a);
    if !prim_a.is_empty() && prim_a != clean_a {
        let prim_path = format!(
            "/api/search?track_name={}&artist_name={}",
            url_encode(&clean_t),
            url_encode(&prim_a)
        );
        last = try_search_path(&prim_path, &clean_t, &prim_a, duration_sec);
        if matches!(last, FetchOutcome::Found(_)) {
            return last;
        }
    }

    if !prim_a.is_empty() {
        let q = format!("{clean_t} {prim_a}");
        let q_path = format!("/api/search?q={}", url_encode(&q));
        let q_res = try_search_path(&q_path, &clean_t, &prim_a, duration_sec);
        if matches!(q_res, FetchOutcome::Found(_)) {
            return q_res;
        }
        if matches!(last, FetchOutcome::RealMiss) {
            return q_res;
        }
    }
    last
}

fn wait_for_duration_sec(
    initial_sec: u64,
    latest_duration_ms: &AtomicU64,
    track_key: &str,
) -> Option<u64> {
    if initial_sec > 0 {
        return Some(initial_sec);
    }
    let started = Instant::now();
    loop {
        if latest_track_key().lock().is_ok_and(|k| *k != track_key) {
            return None;
        }
        let d_sec = latest_duration_ms.load(Ordering::Acquire) / 1000;
        if d_sec > 0 {
            return Some(d_sec);
        }
        if started.elapsed() >= DURATION_WAIT_MAX {
            return Some(0);
        }
        thread::sleep(DURATION_WAIT_STEP);
    }
}

/// Fetches word-synced Enhanced LRC (LyricsPlus / Better Lyrics) with LRCLIB line-sync fallback.
pub fn spawn_lyrics_lookup(
    track_key: String,
    title: String,
    artist: String,
    album: String,
    duration_sec: u64,
    latest_duration_ms: Arc<AtomicU64>,
    on_ready: impl FnOnce(String, String) + Send + 'static,
) {
    if let Ok(mut latest) = latest_track_key().lock() {
        *latest = track_key.clone();
    }
    if let Ok(mut set) = in_flight().lock() {
        if !set.insert(track_key.clone()) {
            return;
        }
    }
    let guard_key = track_key.clone();
    let _ = thread::Builder::new()
        .name("ailand-lyrics".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let _inflight = InFlightGuard(guard_key);
            thread::sleep(DEBOUNCE_DELAY);
            let Some(effective_dur_sec) =
                wait_for_duration_sec(duration_sec, &latest_duration_ms, &track_key)
            else {
                return;
            };
            let cache = Storage::open_default();
            if let Some(ref db) = cache {
                if let Some(hit) = db.get_lyrics(&track_key) {
                    if validate_lrc_for_duration(&hit, effective_dur_sec) {
                        if !hit.contains('<') && claim_word_upgrade_attempt(&track_key) {
                            if let Some(elrc) = fetch_word_synced_lyrics(&title, &artist, &album, effective_dur_sec) {
                                if effective_dur_sec > 0 {
                                    db.put_lyrics(&track_key, &elrc);
                                }
                                on_ready(track_key, elrc);
                                return;
                            }
                        }
                        on_ready(track_key, hit);
                        return;
                    }
                }
            }
            if let Ok(mut misses) = miss_cache().lock() {
                misses.retain(|_, t| t.elapsed() < MISS_TTL);
                if misses.contains_key(&track_key) {
                    on_ready(track_key, String::new());
                    return;
                }
            }
            if let Some(elrc) = fetch_word_synced_lyrics(&title, &artist, &album, effective_dur_sec) {
                if effective_dur_sec > 0 {
                    if let Some(ref db) = cache {
                        db.put_lyrics(&track_key, &elrc);
                    }
                }
                on_ready(track_key, elrc);
                return;
            }
            match fetch_lrclib_synced(&title, &artist, effective_dur_sec) {
                FetchOutcome::Found(fetched) => {
                    if effective_dur_sec > 0 && validate_lrc_for_duration(&fetched, effective_dur_sec) {
                        if let Some(ref db) = cache {
                            db.put_lyrics(&track_key, &fetched);
                        }
                    }
                    on_ready(track_key, fetched);
                }
                FetchOutcome::RealMiss => {
                    if let Ok(mut misses) = miss_cache().lock() {
                        if misses.len() > 256 { misses.clear(); }
                        misses.insert(track_key.clone(), Instant::now());
                    }
                    on_ready(track_key, String::new());
                }
                FetchOutcome::Transient => on_ready(track_key, String::new()),
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_video_noise_but_preserves_live_tags() {
        let (t, a) = clean_track_metadata("Bohemian Rhapsody (Official Video) [Remastered 2011]", "Queen - Topic");
        assert_eq!(t, "Bohemian Rhapsody");
        assert_eq!(a, "Queen");
        assert_eq!(clean_track_metadata("Creep (Live) [Official Audio]", "Radiohead").0, "Creep (Live)");
        assert_eq!(clean_track_metadata("De Música Ligera (En Vivo)", "Soda Stereo").0, "De Música Ligera (En Vivo)");
    }

    #[test]
    fn duration_scoring_unicode_and_minimum_score_gate() {
        let live = parse_json(r#"{"trackName":"Nutshell","artistName":"Alice in Chains","duration":285.0}"#).unwrap();
        let studio = parse_json(r#"{"trackName":"Nutshell","artistName":"Alice in Chains","duration":259.0}"#).unwrap();
        assert!(score_lrclib_candidate(&studio, "Nutshell", "Alice in Chains", 260) > score_lrclib_candidate(&live, "Nutshell", "Alice in Chains", 260));
        let low_json = r#"[{"trackName":"Unrelated","artistName":"Other","duration":400.0,"syncedLyrics":"[00:01.00] No"}]"#;
        assert!(pick_best_search_lyric(low_json, "Nutshell", "Alice in Chains", 260).is_none());
        let unicode_json = r#"[{"trackName":"Corazón","artistName":"José","duration":200.0,"syncedLyrics":"[00:01.00] Sí"}]"#;
        assert_eq!(pick_best_search_lyric(unicode_json, "CORAZÓN", "JOSÉ", 200).as_deref(), Some("[00:01.00] Sí"));
        // Accepts YouTube video version with ~25 s intro when no closer match exists.
        let yt_intro = r#"[{"trackName":"Nutshell","artistName":"Alice in Chains","duration":285.0,"syncedLyrics":"[00:01.00] Intro"}]"#;
        assert_eq!(pick_best_search_lyric(yt_intro, "Nutshell", "Alice in Chains", 260).as_deref(), Some("[00:01.00] Intro"));
        // Rejects extreme duration mismatch (> 90 s).
        let wrong_dur = r#"[{"trackName":"Nutshell","artistName":"Alice in Chains","duration":400.0,"syncedLyrics":"[00:01.00] Medley"}]"#;
        assert!(pick_best_search_lyric(wrong_dur, "Nutshell", "Alice in Chains", 260).is_none());
        assert_eq!(primary_artist("The Weeknd, Daft Punk"), "The Weeknd");
        assert_eq!(primary_artist("Queen & David Bowie"), "Queen");
        assert_eq!(primary_artist("Artist feat. Guest"), "Artist");
    }

    #[test]
    fn validates_lrc_timestamps_against_track_duration() {
        assert!(validate_lrc_for_duration("[00:10.00]Hi\n[03:20.00]Bye", 200));
        assert!(validate_lrc_for_duration("[00:10.00]Hi\n[04:00.00]Outro", 200));
        assert!(!validate_lrc_for_duration("[00:10.00]Hi\n[04:30.00]WayPast", 200));
        assert!(!validate_lrc_for_duration("[00:10.00]\n", 200));
        assert!(validate_lrc_for_duration("[00:10.00]UnknownLen", 0));
    }
}
