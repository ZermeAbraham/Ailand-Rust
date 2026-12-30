//! Thread-safe native SQLite storage crate backed by Windows `winsqlite3.dll`.

mod clipboard_store;
mod dpapi;
mod migrations;
mod sqlite;

use std::path::PathBuf;
use std::sync::Mutex;

pub use migrations::{unix_now_sec, CURRENT_SCHEMA_VERSION};
pub use sqlite::{IntegrityCheck, WinSqlite, SQLITE_DONE, SQLITE_ROW};

const MAX_LYRICS_CACHE_ROWS: i64 = 200;

/// Default database path under `%LOCALAPPDATA%\AilandNative\cache.db`.
pub fn default_db_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("AilandNative").join("cache.db"))
}

/// Thread-safe handle to `cache.db`.
pub struct Storage {
    conn: Mutex<WinSqlite>,
}

impl Storage {
    pub fn open_default() -> Option<Self> {
        let path = default_db_path()?;
        Self::open_path(path)
    }

    pub fn open_path(path: PathBuf) -> Option<Self> {
        let conn = migrations::open_and_migrate(&path)?;
        Some(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn schema_version(&self) -> i64 {
        self.conn
            .lock()
            .ok()
            .and_then(|c| c.query_i64("PRAGMA user_version;"))
            .unwrap_or(0)
    }

    pub fn shrink_memory(&self) {
        if let Ok(c) = self.conn.lock() {
            c.shrink_memory();
        }
    }

    // ── Lyrics Cache ────────────────────────────────────────────────────────

    pub fn get_lyrics(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        let stmt = conn.prepare("SELECT synced_lrc FROM lyrics_cache WHERE track_key = ?1;")?;
        stmt.bind_text(1, key);
        if stmt.step() == SQLITE_ROW {
            Some(stmt.col_text(0))
        } else {
            None
        }
    }

    pub fn put_lyrics(&self, key: &str, lrc: &str) {
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        let _ = conn.with_transaction(|| {
            let stmt = conn.prepare(
                "INSERT OR REPLACE INTO lyrics_cache (track_key, synced_lrc, updated_at) VALUES (?1, ?2, ?3);",
            )?;
            if !stmt.bind_text(1, key)
                || !stmt.bind_text(2, lrc)
                || !stmt.bind_int64(3, unix_now_sec())
                || stmt.step() != SQLITE_DONE
            {
                return None;
            }
            drop(stmt);
            // Keep lyrics cache bounded to the 200 most recently updated songs.
            if let Some(prune) = conn.prepare(
                "DELETE FROM lyrics_cache WHERE track_key NOT IN (SELECT track_key FROM lyrics_cache ORDER BY updated_at DESC LIMIT ?1);",
            ) {
                if prune.bind_int64(1, MAX_LYRICS_CACHE_ROWS) {
                    let _ = prune.step();
                }
            }
            Some(())
        });
    }

    // ── Settings ────────────────────────────────────────────────────────────

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        let stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1;")?;
        stmt.bind_text(1, key);
        if stmt.step() == SQLITE_ROW {
            Some(stmt.col_text(0))
        } else {
            None
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.try_set_setting(key, value);
    }

    pub fn try_set_setting(&self, key: &str, value: &str) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        let Some(stmt) = conn.prepare(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
        ) else {
            return false;
        };
        stmt.bind_text(1, key) && stmt.bind_text(2, value) && stmt.step() == SQLITE_DONE
    }

    // ── DPAPI-Encrypted Secrets ─────────────────────────────────────────────

    pub fn set_secret(&self, key: &str, plain: &str) -> bool {
        let Some(enc) = dpapi::dpapi_protect_base64(plain) else {
            return false;
        };
        let storage_key = format!("secret:{key}");
        self.try_set_setting(&storage_key, &format!("dpapi:{enc}"))
    }

    pub fn get_secret(&self, key: &str) -> Option<String> {
        let storage_key = format!("secret:{key}");
        let raw = self.get_setting(&storage_key)?;
        let enc = raw.strip_prefix("dpapi:")?;
        dpapi::dpapi_unprotect_base64(enc)
    }

    pub fn has_secret(&self, key: &str) -> bool {
        let storage_key = format!("secret:{key}");
        self.get_setting(&storage_key)
            .is_some_and(|v| v.starts_with("dpapi:") && v.len() > 6)
    }

    pub fn delete_secret(&self, key: &str) {
        let storage_key = format!("secret:{key}");
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        if let Some(stmt) = conn.prepare("DELETE FROM settings WHERE key = ?1;") {
            if stmt.bind_text(1, &storage_key) {
                let _ = stmt.step();
            }
        };
    }

    // ── Weather Cache ───────────────────────────────────────────────────────

    pub fn get_weather_cache(&self, key: &str) -> Option<(String, i64)> {
        let conn = self.conn.lock().ok()?;
        let stmt = conn.prepare(
            "SELECT payload_json, updated_at FROM weather_cache WHERE cache_key = ?1;",
        )?;
        stmt.bind_text(1, key);
        if stmt.step() == SQLITE_ROW {
            Some((stmt.col_text(0), stmt.col_int64(1)))
        } else {
            None
        }
    }

    pub fn put_weather_cache(&self, key: &str, payload_json: &str, updated_at: i64) {
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        if let Some(stmt) = conn.prepare(
            "INSERT OR REPLACE INTO weather_cache (cache_key, payload_json, updated_at) VALUES (?1, ?2, ?3);",
        ) {
            if stmt.bind_text(1, key) && stmt.bind_text(2, payload_json) && stmt.bind_int64(3, updated_at) {
                let _ = stmt.step();
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ailand_core::{ClipboardFilter, ClipboardItemKind};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ailand_storage_test_{tag}_{}_{}",
            std::process::id(),
            unix_now_sec()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn migrates_legacy_v0_lyrics_table_with_backup() {
        let dir = temp_dir("mig");
        let db_path = dir.join("cache.db");
        {
            let raw = WinSqlite::open(&db_path).expect("winsqlite3.dll available");
            assert!(raw.exec_sql(
                "CREATE TABLE lyrics_cache (track_key TEXT PRIMARY KEY, synced_lrc TEXT NOT NULL);"
            ));
            assert!(raw.exec_sql(
                "INSERT INTO lyrics_cache (track_key, synced_lrc) VALUES ('radiohead|all i need', '[00:01.00]Hello');"
            ));
        }
        let storage = Storage::open_path(db_path.clone()).expect("migration succeeds");
        assert_eq!(storage.schema_version(), CURRENT_SCHEMA_VERSION);
        assert_eq!(storage.get_lyrics("radiohead|all i need").as_deref(), Some("[00:01.00]Hello"));
        assert!(dir.join("cache.db.bak.v0").exists());
        storage.put_lyrics("test|song", "[00:05.00]Line");
        assert_eq!(storage.get_lyrics("test|song").as_deref(), Some("[00:05.00]Line"));
        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_dedup_pin_and_pruning() {
        let dir = temp_dir("clip");
        let storage = Storage::open_path(dir.join("cache.db")).expect("open");
        let (id1, _) = storage
            .upsert_clipboard_item(ClipboardItemKind::Text, "h1", "one", "", 0, 0, 3)
            .unwrap();
        assert!(storage.toggle_clipboard_pin(id1));
        for (h, t) in [("h2", "two"), ("h3", "three"), ("h4", "four"), ("h5", "five")] {
            storage.upsert_clipboard_item(ClipboardItemKind::Text, h, t, "", 0, 0, 3).unwrap();
        }
        let all = storage.list_clipboard_items(ClipboardFilter::All);
        assert_eq!(all.len(), 4);
        assert!(all[0].pinned);
        let _ = storage.clear_unpinned_clipboard();
        assert_eq!(storage.list_clipboard_items(ClipboardFilter::All).len(), 1);
        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_and_weather_cache_round_trip() {
        let dir = temp_dir("kv");
        let storage = Storage::open_path(dir.join("cache.db")).expect("open");
        storage.set_setting("weather_unit", "F");
        assert_eq!(storage.get_setting("weather_unit").as_deref(), Some("F"));
        storage.put_weather_cache("current", r#"{"city":"Madrid"}"#, 12345);
        assert_eq!(storage.get_weather_cache("current"), Some((r#"{"city":"Madrid"}"#.to_string(), 12345)));
        assert!(storage.try_set_setting("k_ok", "v1"));
        assert!(storage.set_secret("tok", "s3cr3t"));
        assert_eq!(storage.get_secret("tok").as_deref(), Some("s3cr3t"));
        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_clipboard_replaces_missing_image_without_pruning_new_file() {
        let dir = temp_dir("clip_missing");
        let storage = Storage::open_path(dir.join("cache.db")).expect("open");
        let old_missing = dir.join("old_missing.png");
        let new_file = dir.join("new_valid.png");
        std::fs::write(&new_file, b"png").unwrap();

        let (id1, pruned1) = storage
            .upsert_clipboard_item(
                ClipboardItemKind::Image,
                "samehash",
                "100x100",
                &old_missing.to_string_lossy(),
                100,
                100,
                10,
            )
            .unwrap();
        assert!(pruned1.is_empty());

        let (id2, pruned2) = storage
            .upsert_clipboard_item(
                ClipboardItemKind::Image,
                "samehash",
                "200x200",
                &new_file.to_string_lossy(),
                200,
                200,
                10,
            )
            .unwrap();
        assert_eq!(id1, id2);
        // The newly saved file MUST NOT be pruned when the old file was missing!
        assert!(pruned2.is_empty());
        let rows = storage.list_clipboard_items(ClipboardFilter::Image);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].image_path, new_file.to_string_lossy());
        assert_eq!(rows[0].width, 200);
        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn with_transaction_rolls_back_on_none() {
        let dir = temp_dir("tx_rb");
        let conn = WinSqlite::open(&dir.join("cache.db")).unwrap();
        assert!(conn.exec_sql("CREATE TABLE t (k TEXT PRIMARY KEY);"));
        let res: Option<()> = conn.with_transaction(|| {
            assert!(conn.exec_sql("INSERT INTO t (k) VALUES ('a');"));
            None
        });
        assert!(res.is_none());
        assert_eq!(conn.query_i64("SELECT COUNT(*) FROM t;"), Some(0));
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_db_recovers_from_readonly_validated_backup() {
        let dir = temp_dir("corrupt_rec");
        let db_path = dir.join("cache.db");
        {
            let storage = Storage::open_path(db_path.clone()).expect("init");
            storage.set_setting("hello", "world");
        }
        std::fs::copy(&db_path, dir.join("cache.db.bak.v1")).unwrap();
        std::fs::write(&db_path, b"not a sqlite database at all!").unwrap();

        let recovered = Storage::open_path(db_path.clone()).expect("recover");
        assert_eq!(recovered.get_setting("hello").as_deref(), Some("world"));
        assert!(!dir.join("cache.db.bak.v1-wal").exists());
        drop(recovered);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
