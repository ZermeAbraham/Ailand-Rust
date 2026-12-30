//! Weather snapshot JSON cache serialization and Open-Meteo `/v1/forecast` parsing.

use crate::json::{json_escape, parse_json, JsonValue};

use super::weather::{wmo_to_spanish, WeatherCity, WeatherDay, WeatherHour, WeatherSnapshot};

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

        let lat = if self.latitude.is_finite() { self.latitude } else { 0.0 };
        let lon = if self.longitude.is_finite() { self.longitude } else { 0.0 };
        format!(
            r#"{{"city":"{}","region":"{}","latitude":{:.6},"longitude":{:.6},"temp_c":{},"feels_like_c":{},"humidity":{},"wind_kmh":{},"is_day":{},"code":{},"condition":"{}","hourly":{},"daily":{},"updated_at":{},"updated_str":"{}"}}"#,
            json_escape(&self.city),
            json_escape(&self.region),
            lat,
            lon,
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
        let region = v.get("region").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let latitude = v.get("latitude").and_then(|x| x.as_f64()).filter(|n| n.is_finite()).unwrap_or(0.0);
        let longitude = v.get("longitude").and_then(|x| x.as_f64()).filter(|n| n.is_finite()).unwrap_or(0.0);
        let temp_c = v.get("temp_c").and_then(json_round_i64)? as i32;
        let feels_like_c = v.get("feels_like_c").and_then(json_round_i64).unwrap_or(temp_c as i64) as i32;
        let humidity = v.get("humidity").and_then(json_round_i64).unwrap_or(0).clamp(0, 100) as u8;
        let wind_kmh = v.get("wind_kmh").and_then(json_round_i64).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
        let is_day = v.get("is_day").and_then(|x| x.as_bool()).unwrap_or(true);
        let code = v.get("code").and_then(json_round_i64).unwrap_or(0) as i32;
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
                            date: item.get("date").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                            code: item.get("code").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                            max_c: item.get("max_c")?.as_i64()? as i32,
                            min_c: item.get("min_c")?.as_i64()? as i32,
                            rain_prob: item.get("rain_prob").and_then(|x| x.as_i64()).unwrap_or(0).clamp(0, 100) as u8,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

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
            updated_at: v.get("updated_at").and_then(|x| x.as_i64()).unwrap_or(0),
            updated_str: v.get("updated_str").and_then(|x| x.as_str()).unwrap_or("").to_string(),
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

fn json_round_i64(v: &JsonValue) -> Option<i64> {
    let n = v.as_f64()?;
    if !n.is_finite() || n < (i64::MIN as f64) || n >= 9_223_372_036_854_775_808.0 {
        return None;
    }
    Some(n.round() as i64)
}

fn json_is_day(v: &JsonValue) -> bool {
    v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)).unwrap_or(true)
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
    let temp_c = cur.get("temperature_2m").and_then(json_round_i64)? as i32;
    let feels_like_c = cur.get("apparent_temperature").and_then(json_round_i64).unwrap_or(temp_c as i64) as i32;
    let humidity = cur.get("relative_humidity_2m").and_then(json_round_i64).unwrap_or(0).clamp(0, 100) as u8;
    let wind_kmh = cur.get("wind_speed_10m").and_then(json_round_i64).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
    let code = cur.get("weather_code").and_then(json_round_i64).unwrap_or(0) as i32;
    let is_day = cur.get("is_day").map(json_is_day).unwrap_or(true);
    let cur_time = cur.get("time").and_then(|v| v.as_str()).unwrap_or("");
    let now_hour_prefix = if cur_time.contains('T') { cur_time.get(..13).unwrap_or("") } else { "" };

    let mut hourly = Vec::new();
    if let Some(hr) = root.get("hourly") {
        let times = hr.get("time").and_then(|v| v.as_array()).unwrap_or(&[]);
        let temps = hr.get("temperature_2m").and_then(|v| v.as_array()).unwrap_or(&[]);
        let codes = hr.get("weather_code").and_then(|v| v.as_array()).unwrap_or(&[]);
        let days = hr.get("is_day").and_then(|v| v.as_array()).unwrap_or(&[]);
        let start_idx = if !now_hour_prefix.is_empty() {
            times.iter().position(|t| t.as_str().and_then(|s| s.get(..13)).is_some_and(|p| p >= now_hour_prefix)).unwrap_or(0)
        } else { 0 };
        for (idx, time_val) in times.iter().enumerate().take(times.len().min(start_idx + 8)).skip(start_idx) {
            let Some(t_str) = time_val.as_str() else { continue };
            hourly.push(WeatherHour {
                hour: t_str.get(11..16).unwrap_or(t_str).to_string(),
                temp_c: temps.get(idx).and_then(json_round_i64).unwrap_or(temp_c as i64) as i32,
                code: codes.get(idx).and_then(json_round_i64).unwrap_or(code as i64) as i32,
                is_day: days.get(idx).map(json_is_day).unwrap_or(is_day),
            });
        }
    }

    let mut daily = Vec::new();
    if let Some(dl) = root.get("daily") {
        let dates = dl.get("time").and_then(|v| v.as_array()).unwrap_or(&[]);
        let codes = dl.get("weather_code").and_then(|v| v.as_array()).unwrap_or(&[]);
        let maxs = dl.get("temperature_2m_max").and_then(|v| v.as_array()).unwrap_or(&[]);
        let mins = dl.get("temperature_2m_min").and_then(|v| v.as_array()).unwrap_or(&[]);
        let probs = dl.get("precipitation_probability_max").and_then(|v| v.as_array()).unwrap_or(&[]);
        for (i, date_val) in dates.iter().enumerate().take(dates.len().min(5)) {
            let Some(d_str) = date_val.as_str() else { continue };
            daily.push(WeatherDay {
                day: if i == 0 { "Hoy" } else { spanish_short_day(d_str) }.to_string(),
                date: d_str.to_string(),
                code: codes.get(i).and_then(json_round_i64).unwrap_or(0) as i32,
                max_c: maxs.get(i).and_then(json_round_i64).unwrap_or(temp_c as i64) as i32,
                min_c: mins.get(i).and_then(json_round_i64).unwrap_or(temp_c as i64) as i32,
                rain_prob: probs.get(i).and_then(json_round_i64).unwrap_or(0).clamp(0, 100) as u8,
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
