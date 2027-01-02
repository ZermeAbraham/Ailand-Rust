//! Minimal dynamic binding over Windows system `winsqlite3.dll` (zero bundled SQLite/rusqlite).
//! Caches DLL procs once per process via `OnceLock`, uses `extern "system"` ABI, prefers
//! `sqlite3_close_v2`, and supports strict transactions and integrity classification.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_BUSY: c_int = 5;
pub const SQLITE_LOCKED: c_int = 6;
pub const SQLITE_CORRUPT: c_int = 11;
pub const SQLITE_NOTADB: c_int = 26;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_OPEN_URI: c_int = 0x0000_0040;
const SQLITE_TRANSIENT: isize = -1;

type SqliteOpenFn = unsafe extern "system" fn(*const c_char, *mut *mut c_void) -> c_int;
type SqliteOpenV2Fn =
    unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type SqliteCloseFn = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteErrcodeFn = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteExecFn = unsafe extern "system" fn(
    *mut c_void,
    *const c_char,
    *const c_void,
    *mut c_void,
    *mut *mut c_char,
) -> c_int;
type SqlitePrepareV2Fn = unsafe extern "system" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type SqliteBindTextFn =
    unsafe extern "system" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type SqliteBindInt64Fn = unsafe extern "system" fn(*mut c_void, c_int, i64) -> c_int;
type SqliteStepFn = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteColumnTextFn = unsafe extern "system" fn(*mut c_void, c_int) -> *const u8;
type SqliteColumnBytesFn = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
type SqliteColumnInt64Fn = unsafe extern "system" fn(*mut c_void, c_int) -> i64;
type SqliteFinalizeFn = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteLastInsertRowIdFn = unsafe extern "system" fn(*mut c_void) -> i64;
type SqliteChangesFn = unsafe extern "system" fn(*mut c_void) -> c_int;

struct SqliteApi {
    open: SqliteOpenFn,
    open_v2: SqliteOpenV2Fn,
    close: SqliteCloseFn,
    errcode: SqliteErrcodeFn,
    exec: SqliteExecFn,
    prepare_v2: SqlitePrepareV2Fn,
    bind_text: SqliteBindTextFn,
    bind_int64: SqliteBindInt64Fn,
    step: SqliteStepFn,
    column_text: SqliteColumnTextFn,
    column_bytes: Option<SqliteColumnBytesFn>,
    column_int64: SqliteColumnInt64Fn,
    finalize: SqliteFinalizeFn,
    last_insert_rowid: SqliteLastInsertRowIdFn,
    changes: SqliteChangesFn,
}

unsafe impl Send for SqliteApi {}
unsafe impl Sync for SqliteApi {}

fn sqlite_api() -> Option<&'static SqliteApi> {
    static API: OnceLock<Option<SqliteApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(w!("winsqlite3.dll")).ok()?;
        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {{
                let p = GetProcAddress(lib, s!($name))?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
            }};
        }
        let close: SqliteCloseFn = match GetProcAddress(lib, s!("sqlite3_close_v2")) {
            Some(p) => std::mem::transmute::<unsafe extern "system" fn() -> isize, SqliteCloseFn>(p),
            None => load_sym!("sqlite3_close", SqliteCloseFn),
        };
        let column_bytes = GetProcAddress(lib, s!("sqlite3_column_bytes"))
            .map(|p| std::mem::transmute::<unsafe extern "system" fn() -> isize, SqliteColumnBytesFn>(p));
        Some(SqliteApi {
            open: load_sym!("sqlite3_open", SqliteOpenFn),
            open_v2: load_sym!("sqlite3_open_v2", SqliteOpenV2Fn),
            close,
            errcode: load_sym!("sqlite3_errcode", SqliteErrcodeFn),
            exec: load_sym!("sqlite3_exec", SqliteExecFn),
            prepare_v2: load_sym!("sqlite3_prepare_v2", SqlitePrepareV2Fn),
            bind_text: load_sym!("sqlite3_bind_text", SqliteBindTextFn),
            bind_int64: load_sym!("sqlite3_bind_int64", SqliteBindInt64Fn),
            step: load_sym!("sqlite3_step", SqliteStepFn),
            column_text: load_sym!("sqlite3_column_text", SqliteColumnTextFn),
            column_bytes,
            column_int64: load_sym!("sqlite3_column_int64", SqliteColumnInt64Fn),
            finalize: load_sym!("sqlite3_finalize", SqliteFinalizeFn),
            last_insert_rowid: load_sym!("sqlite3_last_insert_rowid", SqliteLastInsertRowIdFn),
            changes: load_sym!("sqlite3_changes", SqliteChangesFn),
        })
    })
    .as_ref()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityCheck {
    Ok,
    Busy,
    Corrupt,
}

pub struct WinSqlite {
    api: &'static SqliteApi,
    db: *mut c_void,
    read_only: bool,
}

unsafe impl Send for WinSqlite {}

pub struct Stmt<'a> {
    db: &'a WinSqlite,
    raw: *mut c_void,
}

impl<'a> Stmt<'a> {
    /// Zero-allocation, binary-safe UTF-8 text binding.
    pub fn bind_text(&self, idx: i32, val: &str) -> bool {
        let Ok(len) = i32::try_from(val.len()) else {
            return false;
        };
        unsafe {
            (self.db.api.bind_text)(self.raw, idx, val.as_ptr().cast(), len, SQLITE_TRANSIENT)
                == SQLITE_OK
        }
    }

    pub fn bind_int64(&self, idx: i32, val: i64) -> bool {
        unsafe { (self.db.api.bind_int64)(self.raw, idx, val) == SQLITE_OK }
    }

    pub fn step(&self) -> c_int {
        unsafe { (self.db.api.step)(self.raw) }
    }

    pub fn col_text(&self, col: i32) -> String {
        unsafe {
            let p = (self.db.api.column_text)(self.raw, col);
            if p.is_null() {
                return String::new();
            }
            if let Some(col_bytes) = self.db.api.column_bytes {
                let n = col_bytes(self.raw, col);
                if n <= 0 {
                    return String::new();
                }
                let slice = std::slice::from_raw_parts(p, n as usize);
                String::from_utf8_lossy(slice).into_owned()
            } else {
                CStr::from_ptr(p.cast::<c_char>())
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }

    pub fn col_int64(&self, col: i32) -> i64 {
        unsafe { (self.db.api.column_int64)(self.raw, col) }
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let _ = (self.db.api.finalize)(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

impl WinSqlite {
    pub fn open(path: &Path) -> Option<Self> {
        Self::open_with_busy_timeout(path, 5000)
    }

    pub(crate) fn open_with_busy_timeout(path: &Path, busy_ms: u32) -> Option<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let api = sqlite_api()?;
        let path_c = CString::new(path.to_string_lossy().as_bytes()).ok()?;
        let mut db: *mut c_void = ptr::null_mut();
        unsafe {
            if (api.open)(path_c.as_ptr(), &mut db) != SQLITE_OK || db.is_null() {
                if !db.is_null() {
                    let _ = (api.close)(db);
                }
                return None;
            }
        }
        let conn = Self {
            api,
            db,
            read_only: false,
        };
        let pragma = format!(
            "PRAGMA busy_timeout={busy_ms}; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; PRAGMA cache_size=-512;"
        );
        let _ = conn.exec_sql(&pragma);
        Some(conn)
    }

    /// Opens an existing SQLite database strictly read-only via `sqlite3_open_v2(SQLITE_OPEN_READONLY)`.
    /// Never modifies WAL mode, never checkpoints on drop (safe for system DBs and backup checks).
    pub fn open_readonly(path: &Path) -> Option<Self> {
        let api = sqlite_api()?;
        let path_c = CString::new(path.to_string_lossy().as_bytes()).ok()?;
        let mut db: *mut c_void = ptr::null_mut();
        unsafe {
            if (api.open_v2)(path_c.as_ptr(), &mut db, SQLITE_OPEN_READONLY, ptr::null())
                != SQLITE_OK
                || db.is_null()
            {
                if !db.is_null() {
                    let _ = (api.close)(db);
                }
                return None;
            }
        }
        let conn = Self {
            api,
            db,
            read_only: true,
        };
        let _ = conn.exec_sql("PRAGMA query_only=ON; PRAGMA busy_timeout=1000; PRAGMA cache_size=-128;");
        Some(conn)
    }

    /// Opens a backup/snapshot file strictly read-only & immutable (`?immutable=1`),
    /// guaranteeing SQLite never writes `-wal`/`-shm` sidecars next to the backup.
    pub fn open_immutable_readonly(path: &Path) -> Option<Self> {
        let api = sqlite_api()?;
        let normalized = path.to_string_lossy().replace('\\', "/");
        let uri = format!("file:///{}?immutable=1", normalized.trim_start_matches('/'));
        let uri_c = CString::new(uri).ok()?;
        let mut db: *mut c_void = ptr::null_mut();
        unsafe {
            if (api.open_v2)(
                uri_c.as_ptr(),
                &mut db,
                SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                ptr::null(),
            ) != SQLITE_OK
                || db.is_null()
            {
                if !db.is_null() {
                    let _ = (api.close)(db);
                }
                return None;
            }
        }
        let conn = Self {
            api,
            db,
            read_only: true,
        };
        let _ = conn.exec_sql("PRAGMA query_only=ON; PRAGMA busy_timeout=1000; PRAGMA cache_size=-128;");
        Some(conn)
    }

    /// Opens a live database (e.g. Chromium `History`) strictly read-only without file locks
    /// (`?mode=ro&nolock=1`). Escapes `%`, `#`, and `?` for safe SQLite URI paths.
    pub fn open_readonly_nolock(path: &Path) -> Option<Self> {
        let api = sqlite_api()?;
        let normalized = path
            .to_string_lossy()
            .replace('\\', "/")
            .replace('%', "%25")
            .replace('#', "%23")
            .replace('?', "%3F");
        let uri = format!(
            "file:///{}?mode=ro&nolock=1",
            normalized.trim_start_matches('/')
        );
        let uri_c = CString::new(uri).ok()?;
        let mut db: *mut c_void = ptr::null_mut();
        unsafe {
            if (api.open_v2)(
                uri_c.as_ptr(),
                &mut db,
                SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                ptr::null(),
            ) != SQLITE_OK
                || db.is_null()
            {
                if !db.is_null() {
                    let _ = (api.close)(db);
                }
                return None;
            }
        }
        let conn = Self {
            api,
            db,
            read_only: true,
        };
        let _ = conn.exec_sql("PRAGMA query_only=ON; PRAGMA busy_timeout=100; PRAGMA cache_size=-128;");
        Some(conn)
    }

    pub fn last_errcode(&self) -> c_int {
        unsafe { (self.api.errcode)(self.db) }
    }

    pub fn exec_sql(&self, sql: &str) -> bool {
        let Ok(c) = CString::new(sql) else {
            return false;
        };
        unsafe {
            (self.api.exec)(self.db, c.as_ptr(), ptr::null(), ptr::null_mut(), ptr::null_mut())
                == SQLITE_OK
        }
    }

    /// Executes `f` strictly inside `BEGIN IMMEDIATE` ... `COMMIT` (rolls back on `None` or commit failure).
    /// Returns `None` immediately if `BEGIN IMMEDIATE` fails (never executes `f` in autocommit mode).
    pub fn with_transaction<T>(&self, f: impl FnOnce() -> Option<T>) -> Option<T> {
        if !self.exec_sql("BEGIN IMMEDIATE;") {
            return None;
        }
        match f() {
            Some(val) if self.exec_sql("COMMIT;") => Some(val),
            _ => {
                let _ = self.exec_sql("ROLLBACK;");
                None
            }
        }
    }

    pub fn prepare(&self, sql: &str) -> Option<Stmt<'_>> {
        let c = CString::new(sql).ok()?;
        let mut raw: *mut c_void = ptr::null_mut();
        let rc = unsafe { (self.api.prepare_v2)(self.db, c.as_ptr(), -1, &mut raw, ptr::null_mut()) };
        if rc == SQLITE_OK && !raw.is_null() {
            Some(Stmt { db: self, raw })
        } else {
            None
        }
    }

    pub fn query_i64(&self, sql: &str) -> Option<i64> {
        let stmt = self.prepare(sql)?;
        if stmt.step() == SQLITE_ROW {
            Some(stmt.col_int64(0))
        } else {
            None
        }
    }

    /// Distinguishes transient lock contention (`SQLITE_BUSY`/`SQLITE_LOCKED`) from genuine corruption.
    pub fn check_integrity(&self) -> IntegrityCheck {
        let Some(stmt) = self.prepare("PRAGMA quick_check;") else {
            let code = self.last_errcode() & 0xFF;
            return if code == SQLITE_BUSY || code == SQLITE_LOCKED {
                IntegrityCheck::Busy
            } else {
                IntegrityCheck::Corrupt
            };
        };
        let rc = stmt.step();
        if rc == SQLITE_ROW {
            if stmt.col_text(0).eq_ignore_ascii_case("ok") {
                IntegrityCheck::Ok
            } else {
                IntegrityCheck::Corrupt
            }
        } else {
            let base = rc & 0xFF;
            if base == SQLITE_BUSY || base == SQLITE_LOCKED {
                IntegrityCheck::Busy
            } else if base == SQLITE_CORRUPT || base == SQLITE_NOTADB {
                IntegrityCheck::Corrupt
            } else {
                IntegrityCheck::Busy
            }
        }
    }

    pub fn quick_check_ok(&self) -> bool {
        matches!(self.check_integrity(), IntegrityCheck::Ok)
    }

    pub fn last_insert_rowid(&self) -> i64 {
        unsafe { (self.api.last_insert_rowid)(self.db) }
    }

    pub fn changes(&self) -> i32 {
        unsafe { (self.api.changes)(self.db) }
    }

    pub fn shrink_memory(&self) {
        let _ = self.exec_sql("PRAGMA shrink_memory;");
    }
}

impl Drop for WinSqlite {
    fn drop(&mut self) {
        if !self.db.is_null() {
            if !self.read_only {
                let _ = self.exec_sql("PRAGMA wal_checkpoint(PASSIVE); PRAGMA optimize;");
            }
            let _ = self.exec_sql("PRAGMA shrink_memory;");
            unsafe {
                let _ = (self.api.close)(self.db);
            }
            self.db = ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_readonly_nolock_reads_live_db_without_sidecars() {
        let dir = std::env::temp_dir().join(format!("ailand_nolock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("test%20#1.db");
        let rw = WinSqlite::open(&db_path).expect("create rw");
        // Chromium `History` uses rollback journal mode (DELETE), which supports `?mode=ro&nolock=1`.
        assert!(rw.exec_sql("PRAGMA journal_mode=DELETE; CREATE TABLE t (v INTEGER); INSERT INTO t VALUES (42);"));
        let ro = WinSqlite::open_readonly_nolock(&db_path).expect("open nolock");
        assert_eq!(ro.query_i64("SELECT v FROM t LIMIT 1;"), Some(42));
        drop(ro);
        drop(rw);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
