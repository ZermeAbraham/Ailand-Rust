//! Transactional clipboard persistence operations on `Storage`.

use std::path::{Path, PathBuf};

use ailand_core::{ClipboardFilter, ClipboardItem, ClipboardItemKind};

use crate::migrations::unix_now_sec;
use crate::sqlite::{SQLITE_DONE, SQLITE_ROW};
use crate::Storage;

impl Storage {
    /// Refreshes timestamp if an identical `(item_type, content_hash)` already exists.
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
        if kind == ClipboardItemKind::Image
            && (img_path.is_empty() || !PathBuf::from(&img_path).exists())
        {
            return None;
        }
        let upd = conn.prepare("UPDATE clipboard_items SET created_at = ?1 WHERE id = ?2;")?;
        if !upd.bind_int64(1, unix_now_sec()) || !upd.bind_int64(2, id) || upd.step() != SQLITE_DONE
        {
            return None;
        }
        Some((id, img_path))
    }

    /// Inserts or refreshes a clipboard item atomically and returns `(id, pruned_image_paths)`.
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
        conn.with_transaction(|| {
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
                let old_exists = !old_img.is_empty() && Path::new(&old_img).is_file();
                if !image_path.is_empty() && old_exists && old_img != image_path {
                    pruned.push(image_path.to_string());
                    let upd = conn.prepare(
                        "UPDATE clipboard_items SET created_at = ?1, content_text = ?2 WHERE id = ?3;",
                    )?;
                    if !upd.bind_int64(1, now)
                        || !upd.bind_text(2, content_text)
                        || !upd.bind_int64(3, old_id)
                        || upd.step() != SQLITE_DONE
                    {
                        return None;
                    }
                } else if !image_path.is_empty() && !old_exists {
                    // Replace missing/empty image_path with the newly captured file (never prune it!).
                    let upd = conn.prepare(
                        "UPDATE clipboard_items SET created_at = ?1, content_text = ?2, image_path = ?3, width = ?4, height = ?5 WHERE id = ?6;",
                    )?;
                    if !upd.bind_int64(1, now)
                        || !upd.bind_text(2, content_text)
                        || !upd.bind_text(3, image_path)
                        || !upd.bind_int64(4, width as i64)
                        || !upd.bind_int64(5, height as i64)
                        || !upd.bind_int64(6, old_id)
                        || upd.step() != SQLITE_DONE
                    {
                        return None;
                    }
                } else {
                    let upd = conn.prepare(
                        "UPDATE clipboard_items SET created_at = ?1, content_text = ?2 WHERE id = ?3;",
                    )?;
                    if !upd.bind_int64(1, now)
                        || !upd.bind_text(2, content_text)
                        || !upd.bind_int64(3, old_id)
                        || upd.step() != SQLITE_DONE
                    {
                        return None;
                    }
                }
                old_id
            } else {
                let ins = conn.prepare(
                    "INSERT INTO clipboard_items (item_type, content_text, image_path, content_hash, width, height, pinned, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7);",
                )?;
                if !ins.bind_text(1, kind.as_str())
                    || !ins.bind_text(2, content_text)
                    || !ins.bind_text(3, image_path)
                    || !ins.bind_text(4, content_hash)
                    || !ins.bind_int64(5, width as i64)
                    || !ins.bind_int64(6, height as i64)
                    || !ins.bind_int64(7, now)
                    || ins.step() != SQLITE_DONE
                {
                    return None;
                }
                drop(ins);
                let new_id = conn.last_insert_rowid();

                let limit = max_items.max(1) as i64;
                if let Some(sel) = conn.prepare(
                    "SELECT image_path FROM clipboard_items WHERE item_type = ?1 AND pinned = 0 AND image_path != '' ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?2;",
                ) {
                    if sel.bind_text(1, kind.as_str()) && sel.bind_int64(2, limit) {
                        while sel.step() == SQLITE_ROW {
                            pruned.push(sel.col_text(0));
                        }
                    }
                }
                let del = conn.prepare(
                    "DELETE FROM clipboard_items WHERE id IN (SELECT id FROM clipboard_items WHERE item_type = ?1 AND pinned = 0 ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?2);",
                )?;
                if !del.bind_text(1, kind.as_str())
                    || !del.bind_int64(2, limit)
                    || del.step() != SQLITE_DONE
                {
                    return None;
                }
                new_id
            };
            Some((id, pruned))
        })
    }

    pub fn list_clipboard_items(&self, filter: ClipboardFilter) -> Vec<ClipboardItem> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let sql = match filter {
            ClipboardFilter::All => "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;",
            ClipboardFilter::Text => "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE item_type = 'text' ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;",
            ClipboardFilter::Image => "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE item_type = 'image' ORDER BY pinned DESC, created_at DESC, id DESC LIMIT 120;",
            ClipboardFilter::Pinned => "SELECT id, item_type, content_text, image_path, content_hash, width, height, pinned, created_at FROM clipboard_items WHERE pinned = 1 ORDER BY created_at DESC, id DESC LIMIT 120;",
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
            if stmt.bind_int64(1, id) && stmt.step() == SQLITE_DONE {
                return conn.changes() > 0;
            }
        }
        false
    }

    /// Deletes a clipboard item atomically and returns its `image_path` (if any).
    pub fn delete_clipboard_item(&self, id: i64) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        conn.with_transaction(|| {
            let img = conn
                .prepare("SELECT image_path FROM clipboard_items WHERE id = ?1;")
                .and_then(|s| {
                    if !s.bind_int64(1, id) {
                        return None;
                    }
                    if s.step() == SQLITE_ROW {
                        let p = s.col_text(0);
                        (!p.is_empty()).then_some(p)
                    } else {
                        None
                    }
                });
            let del = conn.prepare("DELETE FROM clipboard_items WHERE id = ?1;")?;
            if !del.bind_int64(1, id) || del.step() != SQLITE_DONE {
                return None;
            }
            Some(img)
        })?
    }

    /// Clears all unpinned clipboard items atomically and returns image paths to unlink.
    pub fn clear_unpinned_clipboard(&self) -> Vec<String> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        conn.with_transaction(|| {
            let mut paths = Vec::new();
            if let Some(sel) = conn.prepare(
                "SELECT image_path FROM clipboard_items WHERE pinned = 0 AND image_path != '';",
            ) {
                while sel.step() == SQLITE_ROW {
                    paths.push(sel.col_text(0));
                }
            }
            if !conn.exec_sql("DELETE FROM clipboard_items WHERE pinned = 0;") {
                return None;
            }
            Some(paths)
        })
        .unwrap_or_default()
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
}
