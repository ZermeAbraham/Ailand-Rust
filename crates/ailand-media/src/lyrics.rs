//! On-demand synced lyrics via `winhttp.dll` (LRCLIB) + shared `ailand-storage` cache.
//! Zero OpenSSL, zero reqwest, zero rusqlite — loaded ONLY when a track changes.

use std::ptr;
use std::thread;

use ailand_core::extract_json_string_field;
use ailand_storage::Storage;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
};

const MAX_RESPONSE_BYTES: usize = 256 * 1024;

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

fn fetch_lrclib_synced(title: &str, artist: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let path = format!(
        "/api/get?track_name={}&artist_name={}",
        url_encode(title.trim()),
        url_encode(artist.trim())
    );
    let agent = HSTRING::from("AilandNative/0.1 (Windows)");
    let host = HSTRING::from("lrclib.net");
    let verb = HSTRING::from("GET");
    let path_w = HSTRING::from(path);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session, 4000, 4000, 4000, 4000);

        let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return None;
        }

        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return None;
        }

        let mut body = Vec::new();
        let ok = WinHttpSendRequest(request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request, ptr::null_mut()).is_ok();
        if ok {
            let mut buf = [0u8; 4096];
            loop {
                if body.len() >= MAX_RESPONSE_BYTES {
                    break;
                }
                let mut read = 0u32;
                let res = WinHttpReadData(
                    request,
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
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        if body.is_empty() {
            return None;
        }
        let json = std::str::from_utf8(&body).ok()?;
        extract_json_string_field(json, "syncedLyrics")
    }
}

/// Fetches synced `.lrc` lyrics in a short-lived background thread (cache first, then LRCLIB).
pub fn spawn_lyrics_lookup(
    track_key: String,
    title: String,
    artist: String,
    on_ready: impl FnOnce(String, String) + Send + 'static,
) {
    let _ = thread::Builder::new()
        .name("ailand-lyrics".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let cache = Storage::open_default();
            if let Some(ref db) = cache {
                if let Some(hit) = db.get_lyrics(&track_key) {
                    on_ready(track_key, hit);
                    return;
                }
            }
            let fetched = fetch_lrclib_synced(&title, &artist).unwrap_or_default();
            if let Some(ref db) = cache {
                db.put_lyrics(&track_key, &fetched);
            }
            on_ready(track_key, fetched);
        });
}
