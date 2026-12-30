//! Pure Rust productivity domain models: SHA-256, Clipboard, Shelf, and Weather.

mod clipboard;
mod crypto;
mod shelf;
mod weather;
mod weather_parse;

pub use clipboard::{
    ClipboardFilter, ClipboardItem, ClipboardItemKind, CLIPBOARD_VISIBLE_ROWS,
};
pub use crypto::sha256_hex;
pub use shelf::{format_file_size, shelf_badge_label, ShelfItem, ShelfKind, SHELF_VISIBLE_TILES};
pub use weather::{
    default_city_for_country, wmo_to_icon, wmo_to_spanish, TempUnit, WeatherCity, WeatherDay,
    WeatherHour, WeatherIcon, WeatherSnapshot,
};
pub use weather_parse::{parse_open_meteo_response, weekday_from_ymd};
