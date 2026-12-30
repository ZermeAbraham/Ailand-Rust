//! Open-Meteo weather snapshot, unit conversion, WMO mapping, and JSON cache helpers.

use crate::json::{json_escape, parse_json};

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

    pub const fn label(self) -> &'static str {
        match self {
            TempUnit::Celsius => "°C",
            TempUnit::Fahrenheit => "°F",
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
        56 => "Llovizna helada ligera",
        57 => "Llovizna helada intensa",
        61 => "Lluvia ligera",
        63 => "Lluvia moderada",
        65 => "Lluvia fuerte",
        66 => "Lluvia helada ligera",
        67 => "Lluvia helada intensa",
        71 => "Nieve ligera",
        73 => "Nieve moderada",
        75 => "Nieve fuerte",
        77 => "Granos de nieve",
        80 => "Chubascos ligeros",
        81 => "Chubascos",
        82 => "Chubascos intensos",
        85 => "Chubascos de nieve ligeros",
        86 => "Chubascos de nieve fuertes",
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
        let lat = if self.latitude.is_finite() { self.latitude } else { 0.0 };
        let lon = if self.longitude.is_finite() { self.longitude } else { 0.0 };
        format!(
            r#"{{"name":"{}","region":"{}","latitude":{:.6},"longitude":{:.6}}}"#,
            json_escape(&self.name),
            json_escape(&self.region),
            lat,
            lon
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
        if !latitude.is_finite()
            || !(-90.0..=90.0).contains(&latitude)
            || !longitude.is_finite()
            || !(-180.0..=180.0).contains(&longitude)
        {
            return None;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::productivity::weather_parse::{parse_open_meteo_response, weekday_from_ymd};

    #[test]
    fn open_meteo_parse_and_cache_round_trip() {
        let raw = r#"{
            "current":{"time":"2026-12-26T14:15","temperature_2m":22.4,"relative_humidity_2m":48,"apparent_temperature":21.8,"is_day":1,"weather_code":2,"wind_speed_10m":14.2},
            "hourly":{"time":["2026-12-26T13:00","2026-12-26T14:00","2026-12-26T15:00","2026-12-26T16:00"],"temperature_2m":[20.0,22.0,23.2,21.5],"weather_code":[1,2,2,3],"is_day":[1,1,1,0]},
            "daily":{"time":["2026-12-26","2026-12-27","2026-12-28"],"weather_code":[2,61,0],"temperature_2m_max":[24.1,19.8,21.2],"temperature_2m_min":[11.0,9.4,10.0],"precipitation_probability_max":[20,75,5]}
        }"#;
        let city = default_city_for_country("MX");
        let snap = parse_open_meteo_response(raw, &city, 1_700_000_000, "14:15".into()).expect("parse");
        assert_eq!(snap.temp_c, 22);
        assert_eq!(snap.hourly[0].hour, "14:00");
        assert_eq!(snap.daily[1].day, "Dom");
        let restored = WeatherSnapshot::from_cache_json(&snap.to_cache_json()).expect("round-trip");
        assert_eq!(restored.city, snap.city);
        assert_eq!(restored.daily, snap.daily);
    }

    #[test]
    fn temp_unit_and_weekday_helpers() {
        assert_eq!(TempUnit::Celsius.convert(20), 20);
        assert_eq!(TempUnit::Fahrenheit.convert(0), 32);
        assert_eq!(TempUnit::Fahrenheit.format(20), "68°F");
        assert_eq!(TempUnit::Celsius.toggle(), TempUnit::Fahrenheit);
        assert_eq!(weekday_from_ymd(2026, 12, 26), 6);
        assert_eq!(wmo_to_spanish(56), "Llovizna helada ligera");
        assert_eq!(wmo_to_spanish(67), "Lluvia helada intensa");
        assert_eq!(wmo_to_spanish(77), "Granos de nieve");
        assert_eq!(wmo_to_spanish(86), "Chubascos de nieve fuertes");
        assert!(WeatherCity::from_json(r#"{"name":"X","latitude":199.0,"longitude":0.0}"#).is_none());
    }
}
