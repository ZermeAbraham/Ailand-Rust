//! Pure Rust models for Hito 2: Gaming, Display/Audio/HDR profiles, 2-Tab Game Bar, and OTP extractor.

use crate::json::{json_escape, parse_json, JsonValue};
use crate::media::MediaArtwork;
use crate::motion::{Spring1D, SpringParams};
use crate::theme::ColorRgba;

pub const GAMEBAR_W: f32 = 660.0;
pub const GAMEBAR_H: f32 = 296.0;
pub const GAMEBAR_RADIUS: f32 = 24.0;

pub const SETTINGS_WIN_W: f32 = 680.0;
pub const SETTINGS_WIN_H: f32 = 480.0;
pub const SETTINGS_WIN_RADIUS: f32 = 20.0;

pub const SPRING_CAROUSEL: SpringParams = SpringParams {
    stiffness: 210.0,
    damping: 22.0,
};

pub const SPRING_FOCUS_POP: SpringParams = SpringParams {
    stiffness: 340.0,
    damping: 24.0,
};

// ── Game Library ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct GameEntry {
    pub appid: String,
    pub title: String,
    pub playtime_minutes: u32,
    pub last_played: i64,
    pub cover_path: String,
    pub launch_uri: String,
    pub store: String,
    pub cover: Option<MediaArtwork>,
    pub accent: Option<ColorRgba>,
}

impl GameEntry {
    pub fn playtime_label(&self) -> String {
        let hrs = self.playtime_minutes as f32 / 60.0;
        if hrs >= 10.0 {
            format!("{hrs:.0} h")
        } else if hrs >= 1.0 {
            format!("{hrs:.1} h")
        } else if self.playtime_minutes > 0 {
            format!("{} min", self.playtime_minutes)
        } else if self.store.eq_ignore_ascii_case("epic") {
            String::from("Epic Games")
        } else if self.last_played > 0 {
            String::from("Reciente")
        } else {
            String::from("Instalado")
        }
    }
}

// ── Display / Audio / HDR ───────────────────────────────────────────────────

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
                        name: m
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        hw_id: m
                            .get("hw_id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        port_instance: m
                            .get("port_instance")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        device_path: m
                            .get("device_path")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        target_id: m.get("target_id").and_then(|x| x.as_i64()).unwrap_or(0).max(0)
                            as u32,
                        width: m.get("width").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32,
                        height: m.get("height").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32,
                        pos_x: m
                            .get("x")
                            .or_else(|| m.get("pos_x"))
                            .and_then(|x| x.as_i64())
                            .unwrap_or(0) as i32,
                        pos_y: m
                            .get("y")
                            .or_else(|| m.get("pos_y"))
                            .and_then(|x| x.as_i64())
                            .unwrap_or(0) as i32,
                        rotation: m
                            .get("rotation")
                            .and_then(|x| x.as_i64())
                            .unwrap_or(1)
                            .max(1) as u32,
                        primary: m.get("primary").and_then(|x| x.as_bool()).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let (audio_id, audio_name) = if let Some(a) = v.get("audio") {
            (
                a.get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                a.get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        } else {
            (String::new(), String::new())
        };
        Some(Self {
            id,
            name,
            monitors,
            audio_id,
            audio_name,
        })
    }
}

/// Parses both modern `{"profiles":[...]}` and legacy `{key: {...}}` Python profile JSON formats.
pub fn parse_profiles_json(raw: &str) -> Vec<DisplayAudioProfile> {
    let Some(root) = parse_json(raw) else {
        return Vec::new();
    };
    if let Some(arr) = root.get("profiles").and_then(|x| x.as_array()) {
        return arr
            .iter()
            .enumerate()
            .filter_map(|(i, v)| DisplayAudioProfile::from_json_value(&format!("perfil_{}", i + 1), v))
            .collect();
    }
    if let JsonValue::Object(entries) = root {
        return entries
            .iter()
            .filter_map(|(k, v)| DisplayAudioProfile::from_json_value(k, v))
            .collect();
    }
    Vec::new()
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

// ── Lightweight 2-Tab Game Bar ──────────────────────────────────────────────

/// Ultra-lightweight Game Bar with strictly 2 tabs: Utilities (Modo TV + Playnite) and Games carousel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GameBarTab {
    #[default]
    Utilities,
    Games,
}

impl GameBarTab {
    pub const ALL: [GameBarTab; 2] = [GameBarTab::Utilities, GameBarTab::Games];

    pub const fn label(self) -> &'static str {
        match self {
            GameBarTab::Utilities => "Utilidades",
            GameBarTab::Games => "Juegos",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GameBarModel {
    pub active_tab: GameBarTab,
    pub utility_focus: usize, // 0 = Modo TV, 1 = Playnite
    pub tv_mode_active: bool,
    pub tv_profile_label: String,
    pub playnite_available: bool,
    pub status_text: String,
    pub game_name: String,
    pub clock_text: String,
    pub games: Vec<GameEntry>,
    pub selected_game: usize,
    pub carousel_spring: Spring1D,
    pub focus_pop_spring: Spring1D,
    pub hover_close: bool,
    pub hover_tab: Option<GameBarTab>,
}

impl Default for GameBarModel {
    fn default() -> Self {
        Self::new()
    }
}

impl GameBarModel {
    pub fn new() -> Self {
        Self {
            active_tab: GameBarTab::Utilities,
            utility_focus: 0,
            tv_mode_active: false,
            tv_profile_label: String::from("Perfil TV"),
            playnite_available: false,
            status_text: String::new(),
            game_name: String::new(),
            clock_text: String::from("00:00"),
            games: Vec::new(),
            selected_game: 0,
            carousel_spring: Spring1D::new(0.0),
            focus_pop_spring: Spring1D::new(1.0),
            hover_close: false,
            hover_tab: None,
        }
    }

    pub fn set_games(&mut self, games: Vec<GameEntry>) {
        self.games = games;
        if self.selected_game >= self.games.len() {
            self.selected_game = 0;
        }
        self.carousel_spring.snap(self.selected_game as f32);
    }

    pub fn step_tab(&mut self, delta: i32) {
        let idx = match self.active_tab {
            GameBarTab::Utilities => 0i32,
            GameBarTab::Games => 1i32,
        };
        let next = (idx + delta).rem_euclid(2);
        self.active_tab = if next == 0 {
            GameBarTab::Utilities
        } else {
            GameBarTab::Games
        };
        self.pulse_focus();
    }

    pub fn move_focus(&mut self, delta: i32) {
        match self.active_tab {
            GameBarTab::Utilities => {
                let next = (self.utility_focus as i32 + delta).rem_euclid(2) as usize;
                if next != self.utility_focus {
                    self.utility_focus = next;
                    self.pulse_focus();
                }
            }
            GameBarTab::Games => {
                if self.games.is_empty() {
                    return;
                }
                let len = self.games.len() as i32;
                let next = (self.selected_game as i32 + delta).clamp(0, len - 1) as usize;
                if next != self.selected_game {
                    self.selected_game = next;
                    self.carousel_spring.set_target(next as f32);
                    self.pulse_focus();
                }
            }
        }
    }

    pub fn select_game(&mut self, idx: usize) {
        if idx < self.games.len() {
            self.selected_game = idx;
            self.carousel_spring.set_target(idx as f32);
            self.pulse_focus();
        }
    }

    /// Smooth continuous right-stick or wheel scrubbing inside the games carousel.
    pub fn scrub_carousel(&mut self, delta: f32) {
        if self.active_tab != GameBarTab::Games || self.games.is_empty() {
            return;
        }
        let max_idx = (self.games.len() - 1) as f32;
        let next = (self.carousel_spring.target + delta).clamp(0.0, max_idx);
        self.carousel_spring.set_target(next);
        self.selected_game = next.round() as usize;
    }

    pub fn pulse_focus(&mut self) {
        self.focus_pop_spring.value = 0.88;
        self.focus_pop_spring.velocity = 0.0;
        self.focus_pop_spring.set_target(1.0);
    }

    pub fn step(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0, 0.033);
        self.carousel_spring.step(dt, SPRING_CAROUSEL);
        let c_active = !self.carousel_spring.settle_if_close(0.002, 0.008);
        self.focus_pop_spring.step(dt, SPRING_FOCUS_POP);
        let p_active = !self.focus_pop_spring.settle_if_close(0.003, 0.01);
        c_active || p_active
    }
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
    }

    #[test]
    fn gamebar_carousel_spring_converges_and_clamps() {
        let mut gb = GameBarModel::new();
        gb.set_games(
            (0..5)
                .map(|i| GameEntry {
                    appid: i.to_string(),
                    title: format!("Game {i}"),
                    playtime_minutes: 120 * (i + 1),
                    last_played: 100,
                    cover_path: String::new(),
                    launch_uri: String::new(),
                    store: "steam".into(),
                    cover: None,
                    accent: None,
                })
                .collect(),
        );
        gb.step_tab(1);
        assert_eq!(gb.active_tab, GameBarTab::Games);
        gb.move_focus(1);
        gb.move_focus(1);
        assert_eq!(gb.selected_game, 2);
        for _ in 0..120 {
            if !gb.step(1.0 / 60.0) {
                break;
            }
        }
        assert!((gb.carousel_spring.value - 2.0).abs() < 0.02);
        gb.move_focus(10);
        assert_eq!(gb.selected_game, 4);
    }
}
