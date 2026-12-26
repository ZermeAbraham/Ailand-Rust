//! Pure Rust productivity domain models: SHA-256, Clipboard, Shelf, and Weather.

use crate::json::{json_escape, parse_json, JsonValue};

/// Visible rows rendered in the Clipboard hub tab.
pub const CLIPBOARD_VISIBLE_ROWS: usize = 3;
/// Visible tiles rendered in the Shelf hub tab (1 crisp horizontal row of 5 tiles).
pub const SHELF_VISIBLE_TILES: usize = 5;

/// FIPS 180-4 SHA-256 digest returned as lowercase hexadecimal string (64 chars).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.as_chunks::<64>().0 {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}

// ── Clipboard ───────────────────────────────────────────────────────────────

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
    /// Returns a compact single-line preview for list rendering.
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
        let mut out = String::with_capacity(self.content_text.len().min(140));
        let mut last_space = false;
        for ch in self.content_text.trim().chars() {
            if ch.is_whitespace() {
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            } else {
                out.push(ch);
                last_space = false;
            }
            if out.chars().count() >= 120 {
                break;
            }
        }
        out
    }
}

// ── Shelf ───────────────────────────────────────────────────────────────────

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

// ── Weather ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TempUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

impl TempUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            TempUnit::Celsius => "C",
            TempUnit::Fahrenheit => "F",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("F") {
            TempUnit::Fahrenheit
        } else {
            TempUnit::Celsius
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            TempUnit::Celsius => TempUnit::Fahrenheit,
            TempUnit::Fahrenheit => TempUnit::Celsius,
        }
    }

    pub fn convert(self, temp_c: i32) -> i32 {
        match self {
            TempUnit::Celsius => temp_c,
            TempUnit::Fahrenheit => (temp_c as f32 * 9.0 / 5.0 + 32.0).round() as i32,
        }
    }

    pub fn format(self, temp_c: i32) -> String {
        format!("{}°{}", self.convert(temp_c), self.as_str())
    }

    pub fn format_short(self, temp_c: i32) -> String {
        format!("{}°", self.convert(temp_c))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeatherIcon {
    Sun,
    Moon,
    Partly,
    Cloud,
    Rain,
    Storm,
}

pub const fn wmo_to_spanish(code: i32) -> &'static str {
    match code {
        0 => "Despejado",
        1 => "Mayormente despejado",
        2 => "Parcialmente nublado",
        3 => "Nublado",
        45 => "Niebla",
        48 => "Niebla densa",
        51 => "Llovizna ligera",
        53 => "Llovizna moderada",
        55 => "Llovizna intensa",
        61 => "Lluvia ligera",
        63 => "Lluvia moderada",
        65 => "Lluvia fuerte",
        71 => "Nieve ligera",
        73 => "Nieve moderada",
        75 => "Nieve fuerte",
        80 => "Chubascos ligeros",
        81 => "Chubascos",
        82 => "Chubascos intensos",
        95 => "Tormenta eléctrica",
        96 => "Tormenta con granizo",
        99 => "Tormenta fuerte",
        _ => "Variable",
    }
}

pub const fn wmo_to_icon(code: i32, is_day: bool) -> WeatherIcon {
    match code {
        0 | 1 => {
            if is_day {
                WeatherIcon::Sun
            } else {
                WeatherIcon::Moon
            }
        }
        2 => WeatherIcon::Partly,
        3 | 45 | 48 => WeatherIcon::Cloud,
        51 | 53 | 55 | 56 | 57 | 61 | 63 | 65 | 66 | 67 | 71 | 73 | 75 | 77 | 80 | 81 | 82 | 85
        | 86 => WeatherIcon::Rain,
        95 | 96 | 99 => WeatherIcon::Storm,
        _ => WeatherIcon::Cloud,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherCity {
    pub name: String,
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl WeatherCity {
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"name":"{}","region":"{}","latitude":{:.6},"longitude":{:.6}}}"#,
            json_escape(&self.name),
            json_escape(&self.region),
            self.latitude,
            self.longitude
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let val = parse_json(raw)?;
        let name = val.get("name")?.as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        let region = val
            .get("region")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let latitude = val.get("latitude")?.as_f64()?;
        let longitude = val.get("longitude")?.as_f64()?;
        Some(Self {
            name: name.to_string(),
            region,
            latitude,
            longitude,
        })
    }
}

pub fn default_city_for_country(cc: &str) -> WeatherCity {
    let (name, region, lat, lon) = match cc.trim().to_ascii_uppercase().as_str() {
        "GB" => ("London", "England, United Kingdom", 51.5074, -0.1278),
        "ES" => ("Madrid", "Madrid, España", 40.4168, -3.7038),
        "MX" => ("Ciudad de México", "CDMX, México", 19.4326, -99.1332),
        "AR" => ("Buenos Aires", "CABA, Argentina", -34.6037, -58.3816),
        "CO" => ("Bogotá", "Bogotá, Colombia", 4.7110, -74.0721),
        "CL" => ("Santiago", "RM, Chile", -33.4489, -70.6693),
        "PE" => ("Lima", "Lima, Perú", -12.0464, -77.0428),
        "BR" => ("São Paulo", "SP, Brasil", -23.5505, -46.6333),
        "CA" => ("Toronto", "ON, Canada", 43.6532, -79.3832),
        "FR" => ("Paris", "Île-de-France, France", 48.8566, 2.3522),
        "DE" => ("Berlin", "Berlin, Germany", 52.5200, 13.4050),
        "JP" => ("Tokyo", "Tokyo, Japan", 35.6762, 139.6503),
        _ => ("New York", "NY, United States", 40.7128, -74.0060),
    };
    WeatherCity {
        name: name.to_string(),
        region: region.to_string(),
        latitude: lat,
        longitude: lon,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherHour {
    pub hour: String,
    pub temp_c: i32,
    pub code: i32,
    pub is_day: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherDay {
    pub day: String,
    pub date: String,
    pub code: i32,
    pub max_c: i32,
    pub min_c: i32,
    pub rain_prob: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherSnapshot {
    pub city: String,
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
    pub temp_c: i32,
    pub feels_like_c: i32,
    pub humidity: u8,
    pub wind_kmh: u16,
    pub is_day: bool,
    pub code: i32,
    pub condition: String,
    pub hourly: Vec<WeatherHour>,
    pub daily: Vec<WeatherDay>,
    pub updated_at: i64,
    pub updated_str: String,
    pub offline: bool,
}

impl WeatherSnapshot {
    pub fn to_cache_json(&self) -> String {
        let mut hourly_json = String::from("[");
        for (i, h) in self.hourly.iter().enumerate() {
            if i > 0 {
                hourly_json.push(',');
            }
            hourly_json.push_str(&format!(
                r#"{{"hour":"{}","temp_c":{},"code":{},"is_day":{}}}"#,
                json_escape(&h.hour),
                h.temp_c,
                h.code,
                if h.is_day { "true" } else { "false" }
            ));
        }
        hourly_json.push(']');

        let mut daily_json = String::from("[");
        for (i, d) in self.daily.iter().enumerate() {
            if i > 0 {
                daily_json.push(',');
            }
            daily_json.push_str(&format!(
                r#"{{"day":"{}","date":"{}","code":{},"max_c":{},"min_c":{},"rain_prob":{}}}"#,
                json_escape(&d.day),
                json_escape(&d.date),
                d.code,
                d.max_c,
                d.min_c,
                d.rain_prob
            ));
        }
        daily_json.push(']');

        format!(
            r#"{{"city":"{}","region":"{}","latitude":{:.6},"longitude":{:.6},"temp_c":{},"feels_like_c":{},"humidity":{},"wind_kmh":{},"is_day":{},"code":{},"condition":"{}","hourly":{},"daily":{},"updated_at":{},"updated_str":"{}"}}"#,
            json_escape(&self.city),
            json_escape(&self.region),
            self.latitude,
            self.longitude,
            self.temp_c,
            self.feels_like_c,
            self.humidity,
            self.wind_kmh,
            if self.is_day { "true" } else { "false" },
            self.code,
            json_escape(&self.condition),
            hourly_json,
            daily_json,
            self.updated_at,
            json_escape(&self.updated_str),
        )
    }

    pub fn from_cache_json(raw: &str) -> Option<Self> {
        let v = parse_json(raw)?;
        let city = v.get("city")?.as_str()?.to_string();
        let region = v
            .get("region")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let latitude = v.get("latitude").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let longitude = v.get("longitude").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let temp_c = v.get("temp_c")?.as_i64()? as i32;
        let feels_like_c = v
            .get("feels_like_c")
            .and_then(|x| x.as_i64())
            .unwrap_or(temp_c as i64) as i32;
        let humidity = v
            .get("humidity")
            .and_then(|x| x.as_i64())
            .unwrap_or(0)
            .clamp(0, 100) as u8;
        let wind_kmh = v
            .get("wind_kmh")
            .and_then(|x| x.as_i64())
            .unwrap_or(0)
            .max(0) as u16;
        let is_day = v.get("is_day").and_then(|x| x.as_bool()).unwrap_or(true);
        let code = v.get("code").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let condition = v
            .get("condition")
            .and_then(|x| x.as_str())
            .unwrap_or_else(|| wmo_to_spanish(code))
            .to_string();

        let hourly = v
            .get("hourly")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        Some(WeatherHour {
                            hour: item.get("hour")?.as_str()?.to_string(),
                            temp_c: item.get("temp_c")?.as_i64()? as i32,
                            code: item.get("code").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                            is_day: item.get("is_day").and_then(|x| x.as_bool()).unwrap_or(true),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let daily = v
            .get("daily")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        Some(WeatherDay {
                            day: item.get("day")?.as_str()?.to_string(),
                            date: item
                                .get("date")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string(),
                            code: item.get("code").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                            max_c: item.get("max_c")?.as_i64()? as i32,
                            min_c: item.get("min_c")?.as_i64()? as i32,
                            rain_prob: item
                                .get("rain_prob")
                                .and_then(|x| x.as_i64())
                                .unwrap_or(0)
                                .clamp(0, 100) as u8,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let updated_at = v.get("updated_at").and_then(|x| x.as_i64()).unwrap_or(0);
        let updated_str = v
            .get("updated_str")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();

        Some(Self {
            city,
            region,
            latitude,
            longitude,
            temp_c,
            feels_like_c,
            humidity,
            wind_kmh,
            is_day,
            code,
            condition,
            hourly,
            daily,
            updated_at,
            updated_str,
            offline: false,
        })
    }
}

/// Sakamoto's algorithm: returns `0 = Sunday .. 6 = Saturday` for a Gregorian date.
pub fn weekday_from_ymd(year: i32, month: u32, day: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m = (month.clamp(1, 12) - 1) as usize;
    ((y + y / 4 - y / 100 + y / 400 + T[m] + day as i32).rem_euclid(7)) as usize
}

fn spanish_short_day(date_str: &str) -> &'static str {
    const NAMES: [&str; 7] = ["Dom", "Lun", "Mar", "Mié", "Jue", "Vie", "Sáb"];
    let mut parts = date_str.split('-');
    let (Some(y_s), Some(m_s), Some(d_s)) = (parts.next(), parts.next(), parts.next()) else {
        return "Día";
    };
    let (Ok(y), Ok(m), Ok(d)) = (y_s.parse::<i32>(), m_s.parse::<u32>(), d_s.parse::<u32>()) else {
        return "Día";
    };
    NAMES[weekday_from_ymd(y, m, d)]
}

fn json_is_day(v: &JsonValue) -> bool {
    v.as_bool()
        .or_else(|| v.as_i64().map(|n| n != 0))
        .unwrap_or(true)
}

/// Parses an Open-Meteo `/v1/forecast` JSON response into a `WeatherSnapshot`.
pub fn parse_open_meteo_response(
    raw_json: &str,
    city: &WeatherCity,
    updated_at: i64,
    updated_str: String,
) -> Option<WeatherSnapshot> {
    let root = parse_json(raw_json)?;
    let cur = root.get("current")?;
    let temp_c = cur.get("temperature_2m")?.as_i64()? as i32;
    let feels_like_c = cur
        .get("apparent_temperature")
        .and_then(|v| v.as_i64())
        .unwrap_or(temp_c as i64) as i32;
    let humidity = cur
        .get("relative_humidity_2m")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(0, 100) as u8;
    let wind_kmh = cur
        .get("wind_speed_10m")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0) as u16;
    let code = cur.get("weather_code").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let is_day = cur.get("is_day").map(json_is_day).unwrap_or(true);
    let cur_time = cur
        .get("time")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let now_hour_prefix = if cur_time.len() >= 13 && cur_time.contains('T') {
        &cur_time[..13]
    } else {
        ""
    };

    let mut hourly = Vec::new();
    if let Some(hr) = root.get("hourly") {
        let times = hr.get("time").and_then(|v| v.as_array()).unwrap_or(&[]);
        let temps = hr
            .get("temperature_2m")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        let codes = hr
            .get("weather_code")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        let days = hr.get("is_day").and_then(|v| v.as_array()).unwrap_or(&[]);

        let start_idx = if !now_hour_prefix.is_empty() {
            times
                .iter()
                .position(|t| {
                    t.as_str()
                        .map(|s| s.len() >= 13 && &s[..13] >= now_hour_prefix)
                        .unwrap_or(false)
                })
                .unwrap_or(0)
        } else {
            0
        };
        for (idx, time_val) in times
            .iter()
            .enumerate()
            .take(times.len().min(start_idx + 8))
            .skip(start_idx)
        {
            let Some(t_str) = time_val.as_str() else {
                continue;
            };
            let hour = if t_str.len() >= 16 {
                t_str[11..16].to_string()
            } else {
                t_str.to_string()
            };
            let t_c = temps.get(idx).and_then(|v| v.as_i64()).unwrap_or(temp_c as i64) as i32;
            let h_code = codes.get(idx).and_then(|v| v.as_i64()).unwrap_or(code as i64) as i32;
            let h_day = days.get(idx).map(json_is_day).unwrap_or(is_day);
            hourly.push(WeatherHour {
                hour,
                temp_c: t_c,
                code: h_code,
                is_day: h_day,
            });
        }
    }

    let mut daily = Vec::new();
    if let Some(dl) = root.get("daily") {
        let dates = dl.get("time").and_then(|v| v.as_array()).unwrap_or(&[]);
        let codes = dl
            .get("weather_code")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        let maxs = dl
            .get("temperature_2m_max")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        let mins = dl
            .get("temperature_2m_min")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        let probs = dl
            .get("precipitation_probability_max")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);

        for (i, date_val) in dates.iter().enumerate().take(dates.len().min(5)) {
            let Some(d_str) = date_val.as_str() else {
                continue;
            };
            let label = if i == 0 {
                "Hoy"
            } else {
                spanish_short_day(d_str)
            };
            daily.push(WeatherDay {
                day: label.to_string(),
                date: d_str.to_string(),
                code: codes.get(i).and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                max_c: maxs.get(i).and_then(|v| v.as_i64()).unwrap_or(temp_c as i64) as i32,
                min_c: mins.get(i).and_then(|v| v.as_i64()).unwrap_or(temp_c as i64) as i32,
                rain_prob: probs
                    .get(i)
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .clamp(0, 100) as u8,
            });
        }
    }

    Some(WeatherSnapshot {
        city: city.name.clone(),
        region: city.region.clone(),
        latitude: city.latitude,
        longitude: city.longitude,
        temp_c,
        feels_like_c,
        humidity,
        wind_kmh,
        is_day,
        code,
        condition: wmo_to_spanish(code).to_string(),
        hourly,
        daily,
        updated_at,
        updated_str,
        offline: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn json_parser_handles_nested_and_escapes() {
        let src = r#"{"a":[1,-2.5,true,null,{"msg":"Hola \"caf\u00e9\"\n"}]}"#;
        let v = parse_json(src).expect("valid json");
        let arr = v.get("a").and_then(|x| x.as_array()).unwrap();
        assert_eq!(arr[0].as_i64(), Some(1));
        assert_eq!(arr[1].as_f64(), Some(-2.5));
        assert_eq!(arr[2].as_bool(), Some(true));
        assert!(matches!(arr[3], JsonValue::Null));
        assert_eq!(arr[4].get("msg").and_then(|x| x.as_str()), Some("Hola \"café\"\n"));
    }

    #[test]
    fn open_meteo_parse_and_cache_round_trip() {
        let raw = r#"{
            "current":{"time":"2026-12-26T14:15","temperature_2m":22.4,"relative_humidity_2m":48,"apparent_temperature":21.8,"is_day":1,"weather_code":2,"wind_speed_10m":14.2},
            "hourly":{
                "time":["2026-12-26T13:00","2026-12-26T14:00","2026-12-26T15:00","2026-12-26T16:00"],
                "temperature_2m":[20.0,22.0,23.2,21.5],
                "weather_code":[1,2,2,3],
                "is_day":[1,1,1,0]
            },
            "daily":{
                "time":["2026-12-26","2026-12-27","2026-12-28"],
                "weather_code":[2,61,0],
                "temperature_2m_max":[24.1,19.8,21.2],
                "temperature_2m_min":[11.0,9.4,10.0],
                "precipitation_probability_max":[20,75,5]
            }
        }"#;
        let city = default_city_for_country("MX");
        let snap = parse_open_meteo_response(raw, &city, 1_700_000_000, "14:15".into())
            .expect("should parse open-meteo");
        assert_eq!(snap.temp_c, 22);
        assert_eq!(snap.condition, "Parcialmente nublado");
        assert_eq!(snap.hourly.len(), 3);
        assert_eq!(snap.hourly[0].hour, "14:00");
        assert_eq!(snap.daily.len(), 3);
        assert_eq!(snap.daily[0].day, "Hoy");
        assert_eq!(snap.daily[1].day, "Dom"); // 2026-12-27 is Sunday
        assert_eq!(snap.daily[1].rain_prob, 75);

        let serialized = snap.to_cache_json();
        let restored = WeatherSnapshot::from_cache_json(&serialized).expect("round-trip");
        assert_eq!(restored.city, snap.city);
        assert_eq!(restored.hourly, snap.hourly);
        assert_eq!(restored.daily, snap.daily);
    }

    #[test]
    fn temp_unit_and_weekday_helpers() {
        assert_eq!(TempUnit::Celsius.convert(20), 20);
        assert_eq!(TempUnit::Fahrenheit.convert(0), 32);
        assert_eq!(TempUnit::Fahrenheit.format(20), "68°F");
        assert_eq!(TempUnit::Celsius.toggle(), TempUnit::Fahrenheit);
        assert_eq!(weekday_from_ymd(2026, 12, 26), 6); // Saturday
    }
}
