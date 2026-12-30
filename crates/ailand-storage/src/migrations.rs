//! Versioned, non-destructive SQLite schema migrations with backup and corruption recovery.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::sqlite::{IntegrityCheck, WinSqlite, SQLITE_DONE, SQLITE_ROW};

pub const CURRENT_SCHEMA_VERSION: i64 = 2;
const MAX_BACKUPS: usize = 3;

pub fn unix_now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn backup_db_file(db_path: &Path, cur_ver: i64) {
    let Some(parent) = db_path.parent() else {
        return;
    };
    let Some(file_name) = db_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let dest = parent.join(format!("{file_name}.bak.v{cur_ver}"));
    let _ = std::fs::copy(db_path, &dest);

    // Rotate backups keeping at most MAX_BACKUPS newest files.
    let prefix = format!("{file_name}.bak.");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    let mut baks: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) {
                let mtime = e.metadata().ok()?.modified().ok()?;
                Some((mtime, e.path()))
            } else {
                None
            }
        })
        .collect();
    baks.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old) in baks.into_iter().skip(MAX_BACKUPS) {
        let _ = std::fs::remove_file(old);
    }
}

fn recover_corrupt_db(db_path: &Path) -> bool {
    let ts = unix_now_sec();
    let main_src = sidecar_path(db_path, "");
    if main_src.exists() {
        let main_dst = sidecar_path(db_path, &format!(".corrupt.{ts}"));
        if std::fs::rename(&main_src, &main_dst).is_err() {
            // Live file is locked/unmovable — abort so we never mix old WAL with a restored DB.
            return false;
        }
    }
    for suffix in ["-wal", "-shm"] {
        let src = sidecar_path(db_path, suffix);
        if src.exists() {
            let dst = sidecar_path(db_path, &format!(".corrupt.{ts}{suffix}"));
            let _ = std::fs::rename(&src, &dst);
        }
    }

    let (Some(parent), Some(file_name)) = (
        db_path.parent(),
        db_path.file_name().and_then(|n| n.to_str()),
    ) else {
        return false;
    };
    let prefix = format!("{file_name}.bak.");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return false;
    };
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) {
                let mtime = e.metadata().ok()?.modified().ok()?;
                Some((mtime, e.path()))
            } else {
                None
            }
        })
        .collect();
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    for (_, cand) in candidates {
        // Validate backups as immutable read-only so SQLite never mutates backups or creates WAL/SHM sidecars.
        if let Some(check) = WinSqlite::open_immutable_readonly(&cand) {
            let ok = check.quick_check_ok();
            drop(check);
            if ok && std::fs::copy(&cand, db_path).is_ok() {
                return true;
            }
        }
    }
    false
}

fn table_column_names(conn: &WinSqlite, table: &str) -> Vec<String> {
    let mut cols = Vec::new();
    let Some(stmt) = conn.prepare(&format!("PRAGMA table_info({table});")) else {
        return cols;
    };
    while stmt.step() == SQLITE_ROW {
        cols.push(stmt.col_text(1));
    }
    cols
}

fn run_migration_v1(conn: &WinSqlite) -> bool {
    if !conn.exec_sql("BEGIN IMMEDIATE;") {
        return false;
    }

    let ok = (|| -> bool {
        if !conn.exec_sql(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL,
                note TEXT NOT NULL DEFAULT ''
            );",
        ) {
            return false;
        }
        if !conn.exec_sql(
            "CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        ) {
            return false;
        }

        // Preserve any legacy `lyrics_cache(track_key, synced_lrc)` rows intact.
        let lyric_cols = table_column_names(conn, "lyrics_cache");
        if lyric_cols.is_empty() {
            if !conn.exec_sql(
                "CREATE TABLE lyrics_cache (
                    track_key TEXT PRIMARY KEY,
                    synced_lrc TEXT NOT NULL,
                    updated_at INTEGER NOT NULL DEFAULT 0
                );",
            ) {
                return false;
            }
        } else if !lyric_cols.iter().any(|c| c.eq_ignore_ascii_case("updated_at"))
            && !conn.exec_sql(
                "ALTER TABLE lyrics_cache ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;",
            )
        {
            return false;
        }
        if !conn.exec_sql(
            "CREATE INDEX IF NOT EXISTS idx_lyrics_updated ON lyrics_cache(updated_at);",
        ) {
            return false;
        }

        if !conn.exec_sql(
            "CREATE TABLE IF NOT EXISTS clipboard_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                item_type TEXT NOT NULL,
                content_text TEXT NOT NULL DEFAULT '',
                image_path TEXT NOT NULL DEFAULT '',
                content_hash TEXT NOT NULL,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );",
        ) {
            return false;
        }
        if !conn.exec_sql(
            "CREATE INDEX IF NOT EXISTS idx_clip_hash ON clipboard_items(item_type, content_hash);",
        ) {
            return false;
        }
        if !conn.exec_sql(
            "CREATE INDEX IF NOT EXISTS idx_clip_order ON clipboard_items(pinned DESC, created_at DESC, id DESC);",
        ) {
            return false;
        }

        if !conn.exec_sql(
            "CREATE TABLE IF NOT EXISTS weather_cache (
                cache_key TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        ) {
            return false;
        }

        let Some(stmt) = conn.prepare(
            "INSERT OR REPLACE INTO schema_migrations (version, applied_at, note) VALUES (?1, ?2, ?3);",
        ) else {
            return false;
        };
        if !stmt.bind_int64(1, 1)
            || !stmt.bind_int64(2, unix_now_sec())
            || !stmt.bind_text(3, "hito1c_productivity_core")
            || stmt.step() != SQLITE_DONE
        {
            return false;
        }
        drop(stmt);
        conn.exec_sql("PRAGMA user_version = 1;")
    })();

    if ok {
        conn.exec_sql("COMMIT;")
    } else {
        let _ = conn.exec_sql("ROLLBACK;");
        false
    }
}

fn run_migration_v2(conn: &WinSqlite) -> bool {
    if !conn.exec_sql("BEGIN IMMEDIATE;") {
        return false;
    }
    let ok = (|| -> bool {
        if !conn.exec_sql(
            "CREATE INDEX IF NOT EXISTS idx_clip_type_order ON clipboard_items(item_type, pinned DESC, created_at DESC, id DESC);",
        ) {
            return false;
        }
        let Some(stmt) = conn.prepare(
            "INSERT OR REPLACE INTO schema_migrations (version, applied_at, note) VALUES (?1, ?2, ?3);",
        ) else {
            return false;
        };
        if !stmt.bind_int64(1, 2)
            || !stmt.bind_int64(2, unix_now_sec())
            || !stmt.bind_text(3, "bloque4_clip_type_order_idx")
            || stmt.step() != SQLITE_DONE
        {
            return false;
        }
        drop(stmt);
        conn.exec_sql("PRAGMA user_version = 2;")
    })();
    if ok {
        conn.exec_sql("COMMIT;")
    } else {
        let _ = conn.exec_sql("ROLLBACK;");
        false
    }
}

/// Opens `db_path`, validates integrity, backs up pre-migration databases, and upgrades to v2.
pub fn open_and_migrate(db_path: &Path) -> Option<WinSqlite> {
    open_and_migrate_inner(db_path, None)
}

#[cfg(test)]
pub(crate) fn open_and_migrate_with_timeout(db_path: &Path, busy_ms: u32) -> Option<WinSqlite> {
    open_and_migrate_inner(db_path, Some(busy_ms))
}

fn open_and_migrate_inner(db_path: &Path, busy_ms_override: Option<u32>) -> Option<WinSqlite> {
    let mut existed = db_path.exists()
        && db_path
            .metadata()
            .map(|m| m.len() > 0)
            .unwrap_or(false);

    let mut conn = match busy_ms_override {
        Some(ms) => WinSqlite::open_with_busy_timeout(db_path, ms)?,
        None => WinSqlite::open(db_path)?,
    };
    match conn.check_integrity() {
        IntegrityCheck::Ok => {}
        IntegrityCheck::Busy => {
            // Never treat transient lock contention as corruption!
            return None;
        }
        IntegrityCheck::Corrupt => {
            drop(conn);
            let restored = recover_corrupt_db(db_path);
            if !restored {
                existed = false;
            }
            conn = match busy_ms_override {
                Some(ms) => WinSqlite::open_with_busy_timeout(db_path, ms)?,
                None => WinSqlite::open(db_path)?,
            };
            if !matches!(conn.check_integrity(), IntegrityCheck::Ok) {
                return None;
            }
        }
    }

    let cur_ver = conn.query_i64("PRAGMA user_version;").unwrap_or(0);
    if cur_ver > CURRENT_SCHEMA_VERSION {
        // Newer schema than supported: refuse to overwrite user data.
        return None;
    }

    if cur_ver < CURRENT_SCHEMA_VERSION {
        if existed {
            // Checkpoint and close connection before copying for a consistent backup.
            let _ = conn.exec_sql("PRAGMA wal_checkpoint(TRUNCATE);");
            drop(conn);
            backup_db_file(db_path, cur_ver);
            conn = match busy_ms_override {
                Some(ms) => WinSqlite::open_with_busy_timeout(db_path, ms)?,
                None => WinSqlite::open(db_path)?,
            };
        }
        if cur_ver < 1 && !run_migration_v1(&conn) {
            return None;
        }
        if cur_ver < 2 && !run_migration_v2(&conn) {
            return None;
        }
    }
    Some(conn)
}
