//! Thread-safe native SQLite storage crate backed by Windows `winsqlite3.dll`.

mod dpapi;
mod migrations;
mod sqlite;

use std::path::PathBuf;
use std::sync::Mutex;

use ailand_core::{ClipboardFilter, ClipboardItem, ClipboardItemKind};
pub use migrations::{unix_now_sec, CURRENT_SCHEMA_VERSION};
use sqlite::{WinSqlite, SQLITE_ROW};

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
        if let Some(stmt) = conn.prepare(
            "INSERT OR REPLACE INTO lyrics_cache (track_key, synced_lrc, updated_at) VALUES (?1, ?2, ?3);",
        ) {
            stmt.bind_text(1, key);
            stmt.bind_text(2, lrc);
            stmt.bind_int64(3, unix_now_sec());
            stmt.step();
        };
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
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        if let Some(stmt) = conn.prepare(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
        ) {
            stmt.bind_text(1, key);
            stmt.bind_text(2, value);
            stmt.step();
        };
    }

    // ── DPAPI-Encrypted Secrets ─────────────────────────────────────────────

    pub fn set_secret(&self, key: &str, plain: &str) -> bool {
        let Some(enc) = dpapi::dpapi_protect_base64(plain) else {
            return false;
        };
        let storage_key = format!("secret:{key}");
        self.set_setting(&storage_key, &format!("dpapi:{enc}"));
        true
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
            stmt.bind_text(1, &storage_key);
            stmt.step();
        };
    }

    // ── Clipboard Items ─────────────────────────────────────────────────────

    /// Refreshes timestamp if an identical `(item_type, content_hash)` already exists.
    /// For images, verifies the file still exists on disk.
    pub fn touch_clipboard_by_hash(
        &self,
        kind: ClipboardItemKind,
        content_hash: &str,
    ) -> Option<(i64, String)> {
        let conn = self.conn.lock().ok()?;
        let stmt = conn.prepare(
            "SELECT id, image_path FROM clipboard_items WHERE item_type = ?1 AND content_hash = ?2 LIMIT 1;",
        )?;
        stmt.bind_text(1, kind.as_str());
        stmt.bind_text(2, content_hash);
        if stmt.step() != SQLITE_ROW {
            return None;
        }
        let id = stmt.col_int64(0);
        let img_path = stmt.col_text(1);
        drop(stmt);
        if kind == ClipboardItemKind::Image && (img_path.is_empty() || !PathBuf::from(&img_path).exists()) {
            return None;
        }
        if let Some(upd) = conn.prepare("UPDATE clipboard_items SET created_at = ?1 WHERE id = ?2;") {
            upd.bind_int64(1, unix_now_sec());
            upd.bind_int64(2, id);
            upd.step();
        }
        Some((id, img_path))
    }

    /// Inserts or refreshes a clipboard item and returns `(id, pruned_image_paths)`.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_clipboard_item(
        &self,
        kind: ClipboardItemKind,
        content_hash: &str,
        content_text: &str,
        image_path: &str,
        width: u32,
        height: u32,
        max_items: usize,
    ) -> Option<(i64, Vec<String>)> {
        let conn = self.conn.lock().ok()?;
        let now = unix_now_sec();
        let mut pruned = Vec::new();

        let existing = conn
            .prepare(
                "SELECT id, image_path FROM clipboard_items WHERE item_type = ?1 AND content_hash = ?2 LIMIT 1;",
            )
            .and_then(|s| {
                s.bind_text(1, kind.as_str());
                s.bind_text(2, content_hash);
                if s.step() == SQLITE_ROW {
                    Some((s.col_int64(0), s.col_text(1)))
                } else {
                    None
                }
            });

        let id = if let Some((old_id, old_img)) = existing {
            if !image_path.is_empty() && !old_img.is_empty() && old_img != image_path {
                pruned.push(image_path.to_string());
            }
            if let Some(upd) =
                conn.prepare("UPDATE clipboard_items SET created_at = ?1, content_text = ?2 WHERE id = ?3;")
            {
                upd.bind_int64(1, now);
                upd.bind_text(2, content_text);
                upd.bind_int64(3, old_id);
                upd.step();
            }
            old_id
        } else {
            let ins = conn.prepare(
                "INSERT INTO clipboard_items (item_type, content_text, image_path, content_hash, width, height, pinned, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7);",
            )?;
            ins.bind_text(1, kind.as_str());
            ins.bind_text(2, content_text);
            ins.bind_text(3, image_path);
            ins.bind_text(4, content_hash);
            ins.bind_int64(5, width as i64);
            ins.bind_int64(6, height as i64);
            ins.bind_int64(7, now);
            ins.step();
            drop(ins);
            let new_id = conn.last_insert_rowid();

            // Prune unpinned overflow items beyond `max_items`.
            let limit = max_items.max(1) as i64;
            let mut to_del = Vec::new();
            if let Some(sel) = conn.prepare(
                "SELECT id, image_path FROM clipboard_items WHERE item_type = ?1 AND pinned = 0 ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?2;",
            ) {
                sel.bind_text(1, kind.as_str());
                sel.bind_int64(2, limit);
                while sel.step() == SQLITE_ROW {
                    to_del.push((sel.col_int64(0), sel.col_text(1)));
                }
            }
            for (del_id, del_img) in to_del {
                if !del_img.is_empty() {
                    pruned.push(del_img);
                }
                if let Some(del) = conn.prepare("DELETE FROM clipboard_items WHERE id = ?1;") {
                    del.bind_int64(1, del_id);
                    del.step();
                }
            }
            new_id
        };

        Some((id, pruned))
    }

    pub fn list_clipboard_items(&self, filter: ClipboardFilter) -> Vec<ClipboardItem> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let sql = match filter {
            ClipboardFilter::All => {
                "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;"
            }
            ClipboardFilter::Text => {
                "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE item_type = 'text' ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;"
            }
            ClipboardFilter::Image => {
                "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE item_type = 'image' ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;"
            }
            ClipboardFilter::Pinned => {
                "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE pinned = 1 ORDER BY created_at DESC, id DESC LIMIT 120;"
            }
        };
        let Some(stmt) = conn.prepare(sql) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while stmt.step() == SQLITE_ROW {
            out.push(ClipboardItem {
                id: stmt.col_int64(0),
                kind: ClipboardItemKind::parse(&stmt.col_text(1)),
                content_text: stmt.col_text(2),
                image_path: stmt.col_text(3),
                content_hash: stmt.col_text(4),
                width: stmt.col_int64(5).max(0) as u32,
                height: stmt.col_int64(6).max(0) as u32,
                pinned: stmt.col_int64(7) != 0,
                created_at: stmt.col_int64(8),
            });
        }
        out
    }

    pub fn toggle_clipboard_pin(&self, id: i64) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        if let Some(stmt) = conn.prepare(
            "UPDATE clipboard_items SET pinned = CASE WHEN pinned = 0 THEN 1 ELSE 0 END WHERE id = ?1;",
        ) {
            stmt.bind_int64(1, id);
            stmt.step();
            return conn.changes() > 0;
        }
        false
    }

    /// Deletes a clipboard item and returns its `image_path` (if any) for post-delete unlink.
    pub fn delete_clipboard_item(&self, id: i64) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        let img = conn
            .prepare("SELECT image_path FROM clipboard_items WHERE id = ?1;")
            .and_then(|s| {
                s.bind_int64(1, id);
                if s.step() == SQLITE_ROW {
                    let p = s.col_text(0);
                    (!p.is_empty()).then_some(p)
                } else {
                    None
                }
            });
        if let Some(del) = conn.prepare("DELETE FROM clipboard_items WHERE id = ?1;") {
            del.bind_int64(1, id);
            del.step();
        }
        img
    }

    /// Clears all unpinned clipboard items and returns image paths to unlink.
    pub fn clear_unpinned_clipboard(&self) -> Vec<String> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        if let Some(sel) = conn.prepare(
            "SELECT image_path FROM clipboard_items WHERE pinned = 0 AND image_path != '';",
        ) {
            while sel.step() == SQLITE_ROW {
                paths.push(sel.col_text(0));
            }
        }
        let _ = conn.exec_sql("DELETE FROM clipboard_items WHERE pinned = 0;");
        paths
    }

    pub fn list_clipboard_image_paths(&self) -> Vec<String> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        if let Some(sel) = conn.prepare(
            "SELECT image_path FROM clipboard_items WHERE item_type = 'image' AND image_path != '';",
        ) {
            while sel.step() == SQLITE_ROW {
                paths.push(sel.col_text(0));
            }
        }
        paths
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
            stmt.bind_text(1, key);
            stmt.bind_text(2, payload_json);
            stmt.bind_int64(3, updated_at);
            stmt.step();
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

        // Create legacy v0 schema with one lyric row.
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
        assert_eq!(
            storage.get_lyrics("radiohead|all i need").as_deref(),
            Some("[00:01.00]Hello")
        );
        assert!(dir.join("cache.db.bak.v0").exists(), "backup must be created");

        // Updating lyrics sets updated_at cleanly.
        storage.put_lyrics("test|song", "[00:05.00]Line");
        assert_eq!(storage.get_lyrics("test|song").as_deref(), Some("[00:05.00]Line"));

        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_dedup_pin_and_pruning() {
        let dir = temp_dir("clip");
        let db_path = dir.join("cache.db");
        let storage = Storage::open_path(db_path).expect("open");

        let (id1, _) = storage
            .upsert_clipboard_item(ClipboardItemKind::Text, "h1", "one", "", 0, 0, 3)
            .unwrap();
        assert!(storage.toggle_clipboard_pin(id1));

        for (h, t) in [("h2", "two"), ("h3", "three"), ("h4", "four"), ("h5", "five")] {
            storage
                .upsert_clipboard_item(ClipboardItemKind::Text, h, t, "", 0, 0, 3)
                .unwrap();
        }
        // 1 pinned + 3 newest unpinned = 4 total.
        let all = storage.list_clipboard_items(ClipboardFilter::All);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].content_text, "one");
        assert!(all[0].pinned);

        let pinned = storage.list_clipboard_items(ClipboardFilter::Pinned);
        assert_eq!(pinned.len(), 1);

        // Deduplicating existing hash updates timestamp without growing count.
        let (dup_id, _) = storage
            .upsert_clipboard_item(ClipboardItemKind::Text, "h3", "three", "", 0, 0, 3)
            .unwrap();
        assert_ne!(dup_id, id1);
        assert_eq!(storage.list_clipboard_items(ClipboardFilter::All).len(), 4);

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
        assert_eq!(
            storage.get_weather_cache("current"),
            Some((r#"{"city":"Madrid"}"#.to_string(), 12345))
        );
        drop(storage);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
