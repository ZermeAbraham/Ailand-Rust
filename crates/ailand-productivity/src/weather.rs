//! Lazy Open-Meteo weather client via `winhttp.dll` with SQLite cache and IP/locale city lookup.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use ailand_core::{
    default_city_for_country, parse_json, parse_open_meteo_response, TempUnit, WeatherCity,
    WeatherSnapshot,
};
use ailand_storage::{unix_now_sec, Storage};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::http::winhttp_get;

const CACHE_TTL_SEC: i64 = 1800; // 30 minutes
const MAX_WEATHER_BYTES: usize = 128 * 1024;

fn detect_system_country_code() -> String {
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len > 0 {
        let loc = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
        for part in loc.replace('_', "-").split('-').rev() {
            if part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()) {
                return part.to_ascii_uppercase();
            }
        }
    }
    String::new()
}

fn detect_city_by_ip() -> (WeatherCity, bool) {
    if let Some(body) = winhttp_get("ipwho.is", "/", 4500, 16 * 1024) {
        if let Some(v) = parse_json(&body) {
            let ok = v.get("success").and_then(|x| x.as_bool()).unwrap_or(false);
            if ok {
                if let (Some(lat), Some(lon)) = (
                    v.get("latitude").and_then(|x| x.as_f64()),
                    v.get("longitude").and_then(|x| x.as_f64()),
                ) {
                    let name = v.get("city").and_then(|x| x.as_str()).unwrap_or("Mi Ciudad").to_string();
                    let reg = v.get("region").and_then(|x| x.as_str()).unwrap_or("");
                    let country = v.get("country").and_then(|x| x.as_str()).unwrap_or("");
                    let region = format!("{reg}, {country}").trim_matches([',', ' ']).to_string();
                    return (WeatherCity { name, region, latitude: lat, longitude: lon }, true);
                }
            }
        }
    }
    if let Some(body) = winhttp_get("ipapi.co", "/json/", 4500, 16 * 1024) {
        if let Some(v) = parse_json(&body) {
            if let (Some(lat), Some(lon)) = (
                v.get("latitude").and_then(|x| x.as_f64()),
                v.get("longitude").and_then(|x| x.as_f64()),
            ) {
                let name = v.get("city").and_then(|x| x.as_str()).unwrap_or("Mi Ciudad").to_string();
                let reg = v.get("region").and_then(|x| x.as_str()).unwrap_or("");
                let country = v.get("country_name").and_then(|x| x.as_str()).unwrap_or("");
                let region = format!("{reg}, {country}").trim_matches([',', ' ']).to_string();
                return (WeatherCity { name, region, latitude: lat, longitude: lon }, true);
            }
        }
    }
    (default_city_for_country(&detect_system_country_code()), false)
}

fn url_encode_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Resolves a user-entered city query via Open-Meteo Geocoding API (zero API key required).
pub fn search_city_geocoding(query: &str) -> Option<WeatherCity> {
    let q = query.trim();
    if q.len() < 2 {
        return None;
    }
    let path = format!("/v1/search?name={}&count=1&language=es&format=json", url_encode_simple(q));
    let body = winhttp_get("geocoding-api.open-meteo.com", &path, 5000, 16 * 1024)?;
    let root = parse_json(&body)?;
    let first = root.get("results")?.as_array()?.first()?;
    let name = first.get("name")?.as_str()?.trim().to_string();
    let lat = first.get("latitude")?.as_f64()?;
    let lon = first.get("longitude")?.as_f64()?;
    let admin = first.get("admin1").and_then(|v| v.as_str()).unwrap_or("");
    let country = first.get("country").and_then(|v| v.as_str()).unwrap_or("");
    let region = format!("{admin}, {country}").trim_matches([',', ' ']).to_string();
    Some(WeatherCity { name, region, latitude: lat, longitude: lon })
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                msg,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// Completely lazy weather service: zero threads and zero HTTP traffic until the Weather tab opens.
pub struct WeatherService {
    snapshot: Arc<Mutex<Option<WeatherSnapshot>>>,
    error: Arc<Mutex<Option<String>>>,
    loading: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
}

impl Default for WeatherService {
    fn default() -> Self {
        Self::new()
    }
}

impl WeatherService {
    pub fn new() -> Self {
        Self {
            snapshot: Arc::new(Mutex::new(None)),
            error: Arc::new(Mutex::new(None)),
            loading: Arc::new(AtomicBool::new(false)),
            gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn load_from_storage(&self, storage: &Storage) -> (Option<WeatherSnapshot>, TempUnit) {
        let unit = storage
            .get_setting("weather_unit")
            .map(|s| TempUnit::parse(&s))
            .unwrap_or(TempUnit::Celsius);
        let cached = storage
            .get_weather_cache("current")
            .and_then(|(raw, _ts)| WeatherSnapshot::from_cache_json(&raw));
        if let Some(ref snap) = cached {
            if let Ok(mut g) = self.snapshot.lock() {
                *g = Some(snap.clone());
            }
        }
        (cached, unit)
    }

    pub fn save_unit(&self, storage: &Storage, unit: TempUnit) {
        storage.set_setting("weather_unit", unit.as_str());
    }

    pub fn invalidate_cache(&self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
        self.loading.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.snapshot.lock() {
            *g = None;
        }
        if let Ok(mut e) = self.error.lock() {
            *e = None;
        }
    }

    pub fn state(&self) -> (Option<WeatherSnapshot>, bool, Option<String>) {
        let snap = self.snapshot.lock().ok().and_then(|g| g.clone());
        let loading = self.loading.load(Ordering::Relaxed);
        let err = self.error.lock().ok().and_then(|g| g.clone());
        (snap, loading, err)
    }

    /// Triggers a short-lived background refresh only when cache is stale (>30m) or `force == true`.
    pub fn refresh_if_needed(
        &self,
        storage: Option<Arc<Storage>>,
        updated_str: String,
        hwnd_raw: isize,
        notify_msg: u32,
        force: bool,
    ) -> bool {
        if self.loading.load(Ordering::Relaxed) && !force {
            return false;
        }
        let now = unix_now_sec();
        if !force {
            if let Ok(g) = self.snapshot.lock() {
                if let Some(ref snap) = *g {
                    if !snap.offline && now - snap.updated_at < CACHE_TTL_SEC {
                        return false;
                    }
                }
            }
        }

        let my_gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.loading.store(true, Ordering::Relaxed);
        if let Ok(mut e) = self.error.lock() {
            *e = None;
        }

        let snap_arc = Arc::clone(&self.snapshot);
        let err_arc = Arc::clone(&self.error);
        let load_arc = Arc::clone(&self.loading);
        let gen_arc = Arc::clone(&self.gen);

        let spawn_res = thread::Builder::new()
            .name("ailand-weather".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let db = storage.or_else(|| Storage::open_default().map(Arc::new));
                let city = db
                    .as_ref()
                    .and_then(|s| s.get_setting("weather_city"))
                    .and_then(|raw| WeatherCity::from_json(&raw))
                    .unwrap_or_else(|| {
                        let (c, from_ip) = detect_city_by_ip();
                        // Never persist the offline locale fallback so IP lookup runs once online.
                        if from_ip {
                            if let Some(ref s) = db {
                                s.set_setting("weather_city", &c.to_json());
                            }
                        }
                        c
                    });

                let path = format!(
                    "/v1/forecast?latitude={:.5}&longitude={:.5}&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,precipitation,weather_code,wind_speed_10m&hourly=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=6",
                    city.latitude, city.longitude
                );

                let parsed = winhttp_get("api.open-meteo.com", &path, 6500, MAX_WEATHER_BYTES)
                    .and_then(|raw| {
                        parse_open_meteo_response(&raw, &city, unix_now_sec(), updated_str)
                    });

                if gen_arc.load(Ordering::SeqCst) != my_gen {
                    return;
                }

                match parsed {
                    Some(snap) => {
                        if let Some(ref s) = db {
                            s.put_weather_cache("current", &snap.to_cache_json(), snap.updated_at);
                        }
                        if let Ok(mut g) = snap_arc.lock() {
                            *g = Some(snap);
                        }
                        if let Ok(mut e) = err_arc.lock() {
                            *e = None;
                        }
                    }
                    None => {
                        let had_cached = if let Ok(mut g) = snap_arc.lock() {
                            if let Some(ref mut cached) = *g {
                                cached.offline = true;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if !had_cached {
                            if let Ok(mut e) = err_arc.lock() {
                                *e = Some("Sin conexión para consultar el clima".into());
                            }
                        }
                    }
                }
                load_arc.store(false, Ordering::Relaxed);
                post_notify(hwnd_raw, notify_msg);
            });
        if spawn_res.is_err() {
            self.loading.store(false, Ordering::Relaxed);
            if let Ok(mut e) = self.error.lock() {
                *e = Some("No se pudo iniciar la consulta del clima".into());
            }
            return false;
        }
        true
    }
}
