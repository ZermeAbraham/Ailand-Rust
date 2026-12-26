//! Minimal dynamic binding over Windows system `winsqlite3.dll` (zero bundled SQLite/rusqlite).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;

use windows::core::w;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
const SQLITE_TRANSIENT: isize = -1;

type SqliteOpenFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int;
type SqliteCloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteExecFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_void,
    *mut c_void,
    *mut *mut c_char,
) -> c_int;
type SqlitePrepareV2Fn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type SqliteBindTextFn =
    unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type SqliteBindInt64Fn = unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int;
type SqliteStepFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type SqliteColumnInt64Fn = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type SqliteFinalizeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteLastInsertRowIdFn = unsafe extern "C" fn(*mut c_void) -> i64;
type SqliteChangesFn = unsafe extern "C" fn(*mut c_void) -> c_int;

pub struct WinSqlite {
    lib: HMODULE,
    db: *mut c_void,
    close: SqliteCloseFn,
    exec: SqliteExecFn,
    prepare_v2: SqlitePrepareV2Fn,
    bind_text: SqliteBindTextFn,
    bind_int64: SqliteBindInt64Fn,
    step: SqliteStepFn,
    column_text: SqliteColumnTextFn,
    column_int64: SqliteColumnInt64Fn,
    finalize: SqliteFinalizeFn,
    last_insert_rowid: SqliteLastInsertRowIdFn,
    changes: SqliteChangesFn,
}

// SQLite handle is always serialized through a `Mutex` inside `Storage`.
unsafe impl Send for WinSqlite {}

pub struct Stmt<'a> {
    db: &'a WinSqlite,
    raw: *mut c_void,
}

impl<'a> Stmt<'a> {
    pub fn bind_text(&self, idx: i32, val: &str) -> bool {
        let Ok(c) = CString::new(val) else {
            // Fall back to explicit byte length when string contains interior NULs.
            let clean = val.replace('\0', "");
            let Ok(c2) = CString::new(clean) else {
                return false;
            };
            return unsafe {
                (self.db.bind_text)(self.raw, idx, c2.as_ptr(), -1, SQLITE_TRANSIENT) == SQLITE_OK
            };
        };
        unsafe { (self.db.bind_text)(self.raw, idx, c.as_ptr(), -1, SQLITE_TRANSIENT) == SQLITE_OK }
    }

    pub fn bind_int64(&self, idx: i32, val: i64) -> bool {
        unsafe { (self.db.bind_int64)(self.raw, idx, val) == SQLITE_OK }
    }

    pub fn step(&self) -> c_int {
        unsafe { (self.db.step)(self.raw) }
    }

    pub fn col_text(&self, col: i32) -> String {
        unsafe {
            let p = (self.db.column_text)(self.raw, col);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p.cast::<c_char>())
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }

    pub fn col_int64(&self, col: i32) -> i64 {
        unsafe { (self.db.column_int64)(self.raw, col) }
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let _ = (self.db.finalize)(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

impl WinSqlite {
    pub fn open(path: &Path) -> Option<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let path_c = CString::new(path.to_string_lossy().as_bytes()).ok()?;

        unsafe {
            let lib = LoadLibraryW(w!("winsqlite3.dll")).ok()?;
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    let Some(p) = GetProcAddress(lib, windows::core::s!($name)) else {
                        let _ = FreeLibrary(lib);
                        return None;
                    };
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
                }};
            }

            let open: SqliteOpenFn = load_sym!("sqlite3_open", SqliteOpenFn);
            let close: SqliteCloseFn = load_sym!("sqlite3_close", SqliteCloseFn);
            let exec: SqliteExecFn = load_sym!("sqlite3_exec", SqliteExecFn);
            let prepare_v2: SqlitePrepareV2Fn = load_sym!("sqlite3_prepare_v2", SqlitePrepareV2Fn);
            let bind_text: SqliteBindTextFn = load_sym!("sqlite3_bind_text", SqliteBindTextFn);
            let bind_int64: SqliteBindInt64Fn = load_sym!("sqlite3_bind_int64", SqliteBindInt64Fn);
            let step: SqliteStepFn = load_sym!("sqlite3_step", SqliteStepFn);
            let column_text: SqliteColumnTextFn =
                load_sym!("sqlite3_column_text", SqliteColumnTextFn);
            let column_int64: SqliteColumnInt64Fn =
                load_sym!("sqlite3_column_int64", SqliteColumnInt64Fn);
            let finalize: SqliteFinalizeFn = load_sym!("sqlite3_finalize", SqliteFinalizeFn);
            let last_insert_rowid: SqliteLastInsertRowIdFn =
                load_sym!("sqlite3_last_insert_rowid", SqliteLastInsertRowIdFn);
            let changes: SqliteChangesFn = load_sym!("sqlite3_changes", SqliteChangesFn);

            let mut db: *mut c_void = ptr::null_mut();
            if open(path_c.as_ptr(), &mut db) != SQLITE_OK || db.is_null() {
                if !db.is_null() {
                    let _ = close(db);
                }
                let _ = FreeLibrary(lib);
                return None;
            }

            let conn = Self {
                lib,
                db,
                close,
                exec,
                prepare_v2,
                bind_text,
                bind_int64,
                step,
                column_text,
                column_int64,
                finalize,
                last_insert_rowid,
                changes,
            };
            // Ultra-low memory PRAGMAs (512 KB page cache cap).
            let _ = conn.exec_sql(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; PRAGMA cache_size=-512;",
            );
            Some(conn)
        }
    }

    pub fn exec_sql(&self, sql: &str) -> bool {
        let Ok(c) = CString::new(sql) else {
            return false;
        };
        unsafe { (self.exec)(self.db, c.as_ptr(), ptr::null(), ptr::null_mut(), ptr::null_mut()) == SQLITE_OK }
    }

    pub fn prepare(&self, sql: &str) -> Option<Stmt<'_>> {
        let c = CString::new(sql).ok()?;
        let mut raw: *mut c_void = ptr::null_mut();
        let rc = unsafe { (self.prepare_v2)(self.db, c.as_ptr(), -1, &mut raw, ptr::null_mut()) };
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

    pub fn quick_check_ok(&self) -> bool {
        let Some(stmt) = self.prepare("PRAGMA quick_check;") else {
            return false;
        };
        if stmt.step() != SQLITE_ROW {
            return false;
        }
        stmt.col_text(0).eq_ignore_ascii_case("ok")
    }

    pub fn last_insert_rowid(&self) -> i64 {
        unsafe { (self.last_insert_rowid)(self.db) }
    }

    pub fn changes(&self) -> i32 {
        unsafe { (self.changes)(self.db) }
    }

    pub fn shrink_memory(&self) {
        let _ = self.exec_sql("PRAGMA shrink_memory;");
    }
}

impl Drop for WinSqlite {
    fn drop(&mut self) {
        if !self.db.is_null() {
            let _ = self.exec_sql("PRAGMA wal_checkpoint(PASSIVE); PRAGMA optimize;");
            unsafe {
                let _ = (self.close)(self.db);
            }
            self.db = ptr::null_mut();
        }
        unsafe {
            let _ = FreeLibrary(self.lib);
        }
    }
}
