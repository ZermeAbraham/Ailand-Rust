//! Native productivity services crate (Clipboard, Floating Shelf, Lazy Weather,
//! Streaming ZIP, Local Search, Gemini SSE, GitHub Auto-Updater).

pub mod clipboard;
pub mod gemini;
pub mod http;
pub mod imap;
pub mod local_search;
pub mod shelf;
pub mod updater;
mod updater_stage;
pub mod weather;
pub mod zip_extract;
mod zip_inspect;
pub mod zip_writer;

pub use clipboard::{
    decode_dib_to_bgra, dib_to_png_bytes, encode_bgra_to_png, is_clipboard_excluded_from_monitor,
    ClipboardService, RawClipboardCapture, ShelfPasteData,
};
pub use gemini::{
    probe_gemini_once, spawn_gemini_sse, spawn_gemini_sse_turns, GeminiCancel, GeminiStreamEvent,
};
pub use imap::{
    extract_magic_link, probe_imap_diagnostics, test_imap_connection, validate_https_magic_url,
    ImapConfig, ImapEvent, ImapOtpWatcher, MagicLinkCandidate,
};
pub use local_search::{search_local_shortcuts, spawn_prefetch_local_index, LocalSearchHit};
pub use shelf::ShelfService;
pub use updater::{
    check_github_release, download_and_verify_update, download_and_verify_update_with_pubkey,
    has_embedded_release_pubkey, is_allowed_update_url, is_newer_version,
    stage_self_replace_update, verify_release_signature, UpdateInfo, APP_VERSION,
};
pub use weather::{search_city_geocoding, WeatherService};
pub use zip_extract::{
    extract_zip_safely, extract_zip_safely_with_progress, is_safe_archive_entry,
    validate_zip_listing, MAX_UNZIP_ENTRIES,
};
pub use zip_writer::{
    compress_paths_to_zip, compress_paths_to_zip_with_progress, is_drive_root, MAX_ZIP_FILES,
    MAX_ZIP_TOTAL_BYTES,
};
