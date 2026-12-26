//! On-demand synced lyrics via `winhttp.dll` (LRCLIB) + dynamic `winsqlite3.dll` cache.
//! Zero OpenSSL, zero reqwest, zero rusqlite — loaded ONLY when a track changes.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::thread;

use ailand_core::extract_json_string_field;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;

type SqliteOpenFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int;
type SqliteCloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteExecFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void, *mut c_void, *mut *mut c_char) -> c_int;
type SqlitePrepareV2Fn =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type SqliteBindTextFn =
    unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type SqliteStepFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type SqliteFinalizeFn = unsafe extern "C" fn(*mut c_void) -> c_int;

struct WinSqlite {
    lib: HMODULE,
    db: *mut c_void,
    close: SqliteCloseFn,
    exec: SqliteExecFn,
    prepare_v2: SqlitePrepareV2Fn,
    bind_text: SqliteBindTextFn,
    step: SqliteStepFn,
    column_text: SqliteColumnTextFn,
    finalize: SqliteFinalizeFn,
}

impl WinSqlite {
    fn open_cache() -> Option<Self> {
        let path = cache_db_path()?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let path_c = CString::new(path.to_string_lossy().as_bytes()).ok()?;

        unsafe {
            let lib = LoadLibraryW(w!("winsqlite3.dll")).ok()?;
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(lib, windows::core::s!($name))?;
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
                }};
            }
            let open: SqliteOpenFn = (|| Some(load_sym!("sqlite3_open", SqliteOpenFn)))()?;
            let close: SqliteCloseFn = (|| Some(load_sym!("sqlite3_close", SqliteCloseFn)))()?;
            let exec: SqliteExecFn = (|| Some(load_sym!("sqlite3_exec", SqliteExecFn)))()?;
            let prepare_v2: SqlitePrepareV2Fn =
                (|| Some(load_sym!("sqlite3_prepare_v2", SqlitePrepareV2Fn)))()?;
            let bind_text: SqliteBindTextFn =
                (|| Some(load_sym!("sqlite3_bind_text", SqliteBindTextFn)))()?;
            let step: SqliteStepFn = (|| Some(load_sym!("sqlite3_step", SqliteStepFn)))()?;
            let column_text: SqliteColumnTextFn =
                (|| Some(load_sym!("sqlite3_column_text", SqliteColumnTextFn)))()?;
            let finalize: SqliteFinalizeFn =
                (|| Some(load_sym!("sqlite3_finalize", SqliteFinalizeFn)))()?;

            let mut db: *mut c_void = ptr::null_mut();
            if open(path_c.as_ptr(), &mut db) != SQLITE_OK || db.is_null() {
                if !db.is_null() {
                    let _ = close(db);
                }
                let _ = FreeLibrary(lib);
                return None;
            }
            let schema = CString::new(
                "CREATE TABLE IF NOT EXISTS lyrics_cache (track_key TEXT PRIMARY KEY, synced_lrc TEXT NOT NULL);",
            )
            .ok()?;
            let _ = exec(db, schema.as_ptr(), ptr::null(), ptr::null_mut(), ptr::null_mut());
            Some(Self {
                lib,
                db,
                close,
                exec,
                prepare_v2,
                bind_text,
                step,
                column_text,
                finalize,
            })
        }
    }

    fn get(&self, key: &str) -> Option<String> {
        let sql = CString::new("SELECT synced_lrc FROM lyrics_cache WHERE track_key = ?1;").ok()?;
        let key_c = CString::new(key).ok()?;
        let mut stmt: *mut c_void = ptr::null_mut();
        unsafe {
            if (self.prepare_v2)(self.db, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) != SQLITE_OK
                || stmt.is_null()
            {
                return None;
            }
            let _ = (self.bind_text)(stmt, 1, key_c.as_ptr(), -1, -1);
            let res = if (self.step)(stmt) == SQLITE_ROW {
                let txt = (self.column_text)(stmt, 0);
                if txt.is_null() {
                    None
                } else {
                    Some(
                        CStr::from_ptr(txt.cast::<c_char>())
                            .to_string_lossy()
                            .into_owned(),
                    )
                }
            } else {
                None
            };
            let _ = (self.finalize)(stmt);
            res
        }
    }

    fn put(&self, key: &str, lrc: &str) {
        let Ok(sql) = CString::new(
            "INSERT OR REPLACE INTO lyrics_cache (track_key, synced_lrc) VALUES (?1, ?2);",
        ) else {
            return;
        };
        let Ok(key_c) = CString::new(key) else {
            return;
        };
        let Ok(lrc_c) = CString::new(lrc) else {
            return;
        };
        let mut stmt: *mut c_void = ptr::null_mut();
        unsafe {
            let _ = &self.exec;
            if (self.prepare_v2)(self.db, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) != SQLITE_OK
                || stmt.is_null()
            {
                return;
            }
            let _ = (self.bind_text)(stmt, 1, key_c.as_ptr(), -1, -1);
            let _ = (self.bind_text)(stmt, 2, lrc_c.as_ptr(), -1, -1);
            let _ = (self.step)(stmt);
            let _ = (self.finalize)(stmt);
        }
    }
}

impl Drop for WinSqlite {
    fn drop(&mut self) {
        unsafe {
            if !self.db.is_null() {
                let _ = (self.close)(self.db);
                self.db = ptr::null_mut();
            }
            let _ = FreeLibrary(self.lib);
        }
    }
}

fn cache_db_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("AilandNative").join("cache.db"))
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
        .spawn(move || {
            let cache = WinSqlite::open_cache();
            if let Some(ref db) = cache {
                if let Some(hit) = db.get(&track_key) {
                    on_ready(track_key, hit);
                    return;
                }
            }
            let fetched = fetch_lrclib_synced(&title, &artist).unwrap_or_default();
            if let Some(ref db) = cache {
                db.put(&track_key, &fetched);
            }
            on_ready(track_key, fetched);
        });
}
