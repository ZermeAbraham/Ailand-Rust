//! On-demand synced lyrics via `winhttp.dll` (LRCLIB) + shared `ailand-storage` cache.
//! Includes title noise stripping, `/api/search` fallback, RAII handles, and 10-min miss TTL.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use ailand_core::{extract_json_string_field, parse_json};
use ailand_storage::Storage;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MISS_TTL: Duration = Duration::from_secs(600);

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

fn miss_cache() -> &'static Mutex<HashMap<String, Instant>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Strips noisy suffixes common on YouTube/streaming tracks so LRCLIB matches reliably.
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
        "official video",
        "official audio",
        "official music video",
        "official lyric",
        "lyric video",
        "lyrics",
        "video oficial",
        "audio oficial",
        "remastered",
        "remaster",
        "hd",
        "4k",
        "feat.",
        "ft.",
        "visualizer",
        "mv",
        "en vivo",
        "live",
    ];

    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut out = String::with_capacity(clean_title.len());
        let mut rest = clean_title.as_str();
        while let Some(s) = rest.find(open) {
            out.push_str(&rest[..s]);
            let after = &rest[s + open.len_utf8()..];
            if let Some(e) = after.find(close) {
                let inner = after[..e].to_ascii_lowercase();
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
    (
        if final_title.is_empty() {
            title.trim().to_string()
        } else {
            final_title
        },
        clean_artist,
    )
}

fn winhttp_get_lrclib(path: &str) -> Option<String> {
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let host = HSTRING::from("lrclib.net");
    let verb = HSTRING::from("GET");
    let path_w = HSTRING::from(path);

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000);

        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return None;
        }

        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return None;
        }

        let ok = WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request.0, ptr::null_mut()).is_ok();
        if !ok {
            return None;
        }

        let mut status_code = 0u32;
        let mut status_sz = 4u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_sz,
            ptr::null_mut(),
        );
        if !(200..300).contains(&status_code) {
            return None;
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            if body.len() >= MAX_RESPONSE_BYTES {
                break;
            }
            let mut read = 0u32;
            let res = WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            );
            if res.is_err() || read == 0 {
                break;
            }
            let remaining = MAX_RESPONSE_BYTES - body.len();
            let take = (read as usize).min(remaining);
            body.extend_from_slice(&buf[..take]);
        }
        if body.is_empty() {
            return None;
        }
        String::from_utf8(body).ok()
    }
}

fn score_lrclib_candidate(
    item: &ailand_core::JsonValue,
    target_title: &str,
    target_artist: &str,
    duration_sec: u64,
) -> i32 {
    let t_want = target_title.trim().to_ascii_lowercase();
    let a_want = target_artist.trim().to_ascii_lowercase();
    let t_got = item
        .get("trackName")
        .or_else(|| item.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let a_got = item
        .get("artistName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut score = 0i32;
    if !t_want.is_empty() && !t_got.is_empty() {
        if t_got == t_want {
            score += 60;
        } else if t_got.contains(&t_want) || t_want.contains(&t_got) {
            score += 35;
        }
    }
    if !a_want.is_empty() && !a_got.is_empty() {
        if a_got == a_want {
            score += 45;
        } else if a_got.contains(&a_want) || a_want.contains(&a_got) {
            score += 25;
        }
    }
    if duration_sec > 0 {
        if let Some(d_got) = item.get("duration").and_then(|v| v.as_f64()) {
            let diff = (d_got - duration_sec as f64).abs();
            if diff <= 3.0 {
                score += 40;
            } else if diff <= 8.0 {
                score += 25;
            } else if diff <= 15.0 {
                score += 10;
            } else if diff > 20.0 {
                score -= 30;
            }
        }
    }
    score
}

fn fetch_lrclib_synced(title: &str, artist: &str, duration_sec: u64) -> Option<String> {
    let (clean_t, clean_a) = clean_track_metadata(title, artist);
    if clean_t.is_empty() {
        return None;
    }

    // 1. Duration-aware exact lookup via `/api/get`.
    let mut get_path = format!(
        "/api/get?track_name={}&artist_name={}",
        url_encode(&clean_t),
        url_encode(&clean_a)
    );
    if duration_sec > 0 {
        get_path.push_str(&format!("&duration={duration_sec}"));
    }
    if let Some(json) = winhttp_get_lrclib(&get_path) {
        if let Some(lrc) = extract_json_string_field(&json, "syncedLyrics") {
            if !lrc.trim().is_empty() {
                return Some(lrc);
            }
        }
    }

    // 2. Duration-scored search fallback via `/api/search`.
    let search_path = if !clean_a.is_empty() {
        format!(
            "/api/search?track_name={}&artist_name={}",
            url_encode(&clean_t),
            url_encode(&clean_a)
        )
    } else {
        format!("/api/search?q={}", url_encode(&clean_t))
    };
    let json = winhttp_get_lrclib(&search_path)?;
    let root = parse_json(&json)?;
    let mut best: Option<(i32, String)> = None;
    for item in root.as_array()? {
        let Some(lrc) = item.get("syncedLyrics").and_then(|v| v.as_str()) else {
            continue;
        };
        if lrc.trim().is_empty() {
            continue;
        }
        let s = score_lrclib_candidate(item, &clean_t, &clean_a, duration_sec);
        if best.as_ref().is_none_or(|(bs, _)| s > *bs) {
            best = Some((s, lrc.to_string()));
        }
    }
    best.map(|(_, lrc)| lrc)
}

/// Fetches synced `.lrc` lyrics in a short-lived background thread (cache first, then LRCLIB).
/// Never poisons SQLite with empty strings on offline/timeout/404 misses (uses 10-min RAM TTL).
pub fn spawn_lyrics_lookup(
    track_key: String,
    title: String,
    artist: String,
    duration_sec: u64,
    on_ready: impl FnOnce(String, String) + Send + 'static,
) {
    let _ = thread::Builder::new()
        .name("ailand-lyrics".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let cache = Storage::open_default();
            if let Some(ref db) = cache {
                if let Some(hit) = db.get_lyrics(&track_key) {
                    if !hit.trim().is_empty() {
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
            match fetch_lrclib_synced(&title, &artist, duration_sec) {
                Some(fetched) if !fetched.trim().is_empty() => {
                    if let Some(ref db) = cache {
                        db.put_lyrics(&track_key, &fetched);
                    }
                    on_ready(track_key, fetched);
                }
                _ => {
                    if let Ok(mut misses) = miss_cache().lock() {
                        if misses.len() > 256 {
                            misses.clear();
                        }
                        misses.insert(track_key.clone(), Instant::now());
                    }
                    on_ready(track_key, String::new());
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_video_noise_from_track_metadata() {
        let (t, a) = clean_track_metadata(
            "Bohemian Rhapsody (Official Video) [Remastered 2011]",
            "Queen - Topic",
        );
        assert_eq!(t, "Bohemian Rhapsody");
        assert_eq!(a, "Queen");
    }

    #[test]
    fn duration_scoring_prefers_studio_over_live_version() {
        let live = parse_json(
            r#"{"trackName":"Nutshell","artistName":"Alice in Chains","duration":285.0}"#,
        )
        .unwrap();
        let studio = parse_json(
            r#"{"trackName":"Nutshell","artistName":"Alice in Chains","duration":259.0}"#,
        )
        .unwrap();
        assert!(
            score_lrclib_candidate(&studio, "Nutshell", "Alice in Chains", 260)
                > score_lrclib_candidate(&live, "Nutshell", "Alice in Chains", 260)
        );
    }
}
