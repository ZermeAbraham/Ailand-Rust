//! Shelf item model and formatting helpers.

/// Visible tiles rendered in the Shelf hub tab (1 crisp horizontal row of 5 tiles).
pub const SHELF_VISIBLE_TILES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShelfKind {
    File,
    Folder,
    Image,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfItem {
    pub id: String,
    pub kind: ShelfKind,
    pub name: String,
    pub path: String,
    pub preview_text: String,
    pub size_bytes: u64,
    pub temporary: bool,
}

pub fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn shelf_badge_label(item: &ShelfItem) -> String {
    match item.kind {
        ShelfKind::Folder => String::from("DIR"),
        ShelfKind::Image => String::from("IMG"),
        ShelfKind::Text => String::from("TXT"),
        ShelfKind::File => {
            if let Some((_, ext)) = item.name.rsplit_once('.') {
                let clean: String = ext
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(4)
                    .map(|c| c.to_ascii_uppercase())
                    .collect();
                if !clean.is_empty() {
                    return clean;
                }
            }
            String::from("FILE")
        }
    }
}
