//! Display/Audio/HDR profile models and JSON serialization (modern & legacy Python formats).

use crate::json::{json_escape, parse_json, JsonValue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayMonitorInfo {
    pub target_id: u32,
    pub adapter_low: u32,
    pub adapter_high: i32,
    pub name: String,
    pub hw_id: String,
    pub width: u32,
    pub height: u32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub primary: bool,
    pub active: bool,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileMonitorSpec {
    pub name: String,
    pub hw_id: String,
    pub port_instance: String,
    pub device_path: String,
    pub target_id: u32,
    pub width: u32,
    pub height: u32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub rotation: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayAudioProfile {
    pub id: String,
    pub name: String,
    pub monitors: Vec<ProfileMonitorSpec>,
    pub audio_id: String,
    pub audio_name: String,
}

impl DisplayAudioProfile {
    pub fn to_json(&self) -> String {
        let mut mons = String::from("[");
        for (i, m) in self.monitors.iter().enumerate() {
            if i > 0 {
                mons.push(',');
            }
            mons.push_str(&format!(
                r#"{{"name":"{}","hw_id":"{}","port_instance":"{}","device_path":"{}","target_id":{},"width":{},"height":{},"x":{},"y":{},"rotation":{},"primary":{}}}"#,
                json_escape(&m.name),
                json_escape(&m.hw_id),
                json_escape(&m.port_instance),
                json_escape(&m.device_path),
                m.target_id,
                m.width,
                m.height,
                m.pos_x,
                m.pos_y,
                m.rotation,
                m.primary,
            ));
        }
        mons.push(']');
        let audio = if self.audio_id.is_empty() && self.audio_name.is_empty() {
            String::from("null")
        } else {
            format!(
                r#"{{"id":"{}","name":"{}"}}"#,
                json_escape(&self.audio_id),
                json_escape(&self.audio_name)
            )
        };
        format!(
            r#"{{"id":"{}","name":"{}","monitors":{},"audio":{}}}"#,
            json_escape(&self.id),
            json_escape(&self.name),
            mons,
            audio,
        )
    }

    pub fn from_json_value(fallback_id: &str, v: &JsonValue) -> Option<Self> {
        if !matches!(v, JsonValue::Object(_)) {
            return None;
        }
        let id = v
            .get("id")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_id)
            .trim()
            .to_string();
        if id.is_empty() {
            return None;
        }
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&id)
            .trim()
            .to_string();
        let monitors = v
            .get("monitors")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|m| ProfileMonitorSpec {
                        name: m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        hw_id: m.get("hw_id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        port_instance: m.get("port_instance").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        device_path: m.get("device_path").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        target_id: m.get("target_id").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32,
                        width: m.get("width").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32,
                        height: m.get("height").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32,
                        pos_x: m.get("x").or_else(|| m.get("pos_x")).and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                        pos_y: m.get("y").or_else(|| m.get("pos_y")).and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                        rotation: m.get("rotation").and_then(|x| x.as_i64()).unwrap_or(1).max(1) as u32,
                        primary: m.get("primary").and_then(|x| x.as_bool()).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let (audio_id, audio_name) = if let Some(a) = v.get("audio") {
            (
                a.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            )
        } else {
            (String::new(), String::new())
        };
        Some(Self { id, name, monitors, audio_id, audio_name })
    }
}

/// Parses both modern `{"profiles":[...]}` and legacy `{key: {...}}` Python profile JSON formats.
pub fn parse_profiles_json(raw: &str) -> Vec<DisplayAudioProfile> {
    let Some(root) = parse_json(raw) else {
        return Vec::new();
    };
    let JsonValue::Object(entries) = root else {
        return Vec::new();
    };
    if let Some((_, prof_val)) = entries.iter().find(|(k, _)| k == "profiles") {
        let Some(arr) = prof_val.as_array() else {
            return Vec::new();
        };
        return arr
            .iter()
            .enumerate()
            .filter_map(|(i, v)| DisplayAudioProfile::from_json_value(&format!("perfil_{}", i + 1), v))
            .collect();
    }
    entries
        .iter()
        .filter_map(|(k, v)| DisplayAudioProfile::from_json_value(k, v))
        .collect()
}

pub fn serialize_profiles_json(profiles: &[DisplayAudioProfile]) -> String {
    let mut out = String::from(r#"{"profiles":["#);
    for (i, p) in profiles.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&p.to_json());
    }
    out.push_str("]}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_profiles_parse_legacy_and_modern_json() {
        let modern = r#"{"profiles":[{"id":"tv","name":"TV OLED","monitors":[{"name":"LG C3","hw_id":"GSM1234","width":3840,"height":2160,"x":0,"y":0,"primary":true}],"audio":{"id":"{abc}","name":"LG HDMI"}}]}"#;
        let list = parse_profiles_json(modern);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "TV OLED");
        assert_eq!(list[0].monitors[0].width, 3840);
        assert_eq!(list[0].audio_name, "LG HDMI");

        let legacy = r#"{"tv_couch":{"name":"TV","monitors":[{"name":"LG","width":3840,"height":2160,"x":0,"y":0,"primary":true}]}}"#;
        let list2 = parse_profiles_json(legacy);
        assert_eq!(list2.len(), 1);
        assert_eq!(list2[0].id, "tv_couch");

        assert!(parse_profiles_json("null").is_empty());
        assert!(parse_profiles_json("123").is_empty());
        assert!(parse_profiles_json(r#"{"profiles":null}"#).is_empty());
        assert!(parse_profiles_json(r#"{"profiles":"bad"}"#).is_empty());
    }
}
