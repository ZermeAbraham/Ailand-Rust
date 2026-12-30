//! Clipboard history item model with O(N) preview truncation.

/// Visible rows rendered in the Clipboard hub tab.
pub const CLIPBOARD_VISIBLE_ROWS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipboardItemKind {
    Text,
    Image,
}

impl ClipboardItemKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            ClipboardItemKind::Text => "text",
            ClipboardItemKind::Image => "image",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s.eq_ignore_ascii_case("image") {
            ClipboardItemKind::Image
        } else {
            ClipboardItemKind::Text
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ClipboardFilter {
    #[default]
    All,
    Text,
    Image,
    Pinned,
}

impl ClipboardFilter {
    pub const ALL: [ClipboardFilter; 4] = [
        ClipboardFilter::All,
        ClipboardFilter::Text,
        ClipboardFilter::Image,
        ClipboardFilter::Pinned,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            ClipboardFilter::All => "Todo",
            ClipboardFilter::Text => "Texto",
            ClipboardFilter::Image => "Imagen",
            ClipboardFilter::Pinned => "Fijados",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardItem {
    pub id: i64,
    pub kind: ClipboardItemKind,
    pub content_text: String,
    pub image_path: String,
    pub content_hash: String,
    pub width: u32,
    pub height: u32,
    pub pinned: bool,
    pub created_at: i64,
}

impl ClipboardItem {
    /// Returns a compact single-line preview for list rendering in strict O(N) time.
    pub fn preview_line(&self) -> String {
        if self.kind == ClipboardItemKind::Image {
            if self.width > 0 && self.height > 0 {
                return format!("Imagen {}×{} px", self.width, self.height);
            }
            if !self.content_text.is_empty() {
                return self.content_text.clone();
            }
            return String::from("Imagen capturada");
        }
        let mut out = String::with_capacity(self.content_text.len().min(128));
        let mut last_space = false;
        let mut count = 0usize;
        for ch in self.content_text.trim().chars() {
            if ch.is_whitespace() {
                if !last_space {
                    out.push(' ');
                    last_space = true;
                    count += 1;
                }
            } else {
                out.push(ch);
                last_space = false;
                count += 1;
            }
            if count >= 120 {
                break;
            }
        }
        out
    }
}
