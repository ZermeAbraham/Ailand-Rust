//! Native productivity services crate (Clipboard, Floating Shelf, Lazy Weather).

pub mod clipboard;
pub mod http;
pub mod shelf;
pub mod weather;

pub use clipboard::{
    decode_dib_to_bgra, dib_to_png_bytes, encode_bgra_to_png, is_clipboard_excluded_from_monitor,
    ClipboardService, ShelfPasteData,
};
pub use shelf::ShelfService;
pub use weather::WeatherService;
