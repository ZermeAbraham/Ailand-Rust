//! Pure Rust application settings model & JSON serialization (zero OS dependencies).

use crate::hotkeys::HotkeyConfig;
use crate::json::{json_escape, parse_json};
use crate::theme::ThemeId;

/// Navigation sections for the native Settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Displays,
    Modules,
    Integrations,
    Hotkeys,
    System,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 7] = [
        SettingsSection::General,
        SettingsSection::Appearance,
        SettingsSection::Displays,
        SettingsSection::Modules,
        SettingsSection::Integrations,
        SettingsSection::Hotkeys,
        SettingsSection::System,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            SettingsSection::General => "General",
            SettingsSection::Appearance => "Apariencia",
            SettingsSection::Displays => "Pantallas",
            SettingsSection::Modules => "Módulos",
            SettingsSection::Integrations => "Integraciones",
            SettingsSection::Hotkeys => "Atajos",
            SettingsSection::System => "Sistema",
        }
    }
}

/// Persistent application settings stored under `settings["app_settings"]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    pub theme: ThemeId,
    pub show_lyrics: bool,
    pub audio_reactive_waves: bool,
    pub aura_intensity: u8,
    pub hover_to_open: bool,
    pub auto_close_on_leave: bool,
    pub oled_care: bool,
    pub game_mode_hide_island: bool,
    pub gamepad_haptics: bool,
    pub clipboard_max_texts: usize,
    pub clipboard_max_images: usize,
    pub tv_profile_id: String,
    pub desktop_profile_id: String,
    pub playnite_path: String,
    pub mod_clipboard: bool,
    pub mod_shelf: bool,
    pub mod_weather: bool,
    pub mod_gaming: bool,
    pub mod_otp: bool,
    pub mod_discord: bool,
    pub mod_notifications: bool,
    pub smart_browser_peek: bool,
    pub otp_allow_any_app: bool,
    pub imap_enabled: bool,
    pub imap_provider: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_email: String,
    pub discord_client_id: String,
    pub discord_channel_url: String,
    pub discord_trigger_games: String,
    pub onboarding_completed: bool,
    pub hotkeys: HotkeyConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeId::LiquidGlass,
            show_lyrics: true,
            audio_reactive_waves: true,
            aura_intensity: 40,
            hover_to_open: true,
            auto_close_on_leave: true,
            oled_care: true,
            game_mode_hide_island: true,
            gamepad_haptics: true,
            clipboard_max_texts: 30,
            clipboard_max_images: 10,
            tv_profile_id: String::new(),
            desktop_profile_id: String::new(),
            playnite_path: String::new(),
            mod_clipboard: true,
            mod_shelf: true,
            mod_weather: true,
            mod_gaming: true,
            mod_otp: true,
            mod_discord: false,
            mod_notifications: false,
            smart_browser_peek: true,
            otp_allow_any_app: false,
            imap_enabled: false,
            imap_provider: String::from("gmail"),
            imap_host: String::from("imap.gmail.com"),
            imap_port: 993,
            imap_email: String::new(),
            discord_client_id: String::new(),
            discord_channel_url: String::new(),
            discord_trigger_games: String::new(),
            onboarding_completed: false,
            hotkeys: HotkeyConfig::default(),
        }
    }
}

impl AppSettings {
    pub fn theme_key(theme: ThemeId) -> &'static str {
        match theme {
            ThemeId::LiquidGlass => "glass",
            ThemeId::AlbumAura => "aura",
            ThemeId::OledPure => "oled",
        }
    }

    pub fn parse_theme_key(s: &str) -> ThemeId {
        match s.trim().to_ascii_lowercase().as_str() {
            "aura" | "album-aura" | "album_aura" => ThemeId::AlbumAura,
            "oled" | "oled-pure" | "oled_pure" => ThemeId::OledPure,
            _ => ThemeId::LiquidGlass,
        }
    }

    pub fn to_json(&self) -> String {
        format!(
            r#"{{"theme":"{}","show_lyrics":{},"audio_reactive_waves":{},"aura_intensity":{},"hover_to_open":{},"auto_close_on_leave":{},"oled_care":{},"game_mode_hide_island":{},"gamepad_haptics":{},"clipboard_max_texts":{},"clipboard_max_images":{},"tv_profile_id":"{}","desktop_profile_id":"{}","playnite_path":"{}","mod_clipboard":{},"mod_shelf":{},"mod_weather":{},"mod_gaming":{},"mod_otp":{},"mod_discord":{},"mod_notifications":{},"smart_browser_peek":{},"otp_allow_any_app":{},"imap_enabled":{},"imap_provider":"{}","imap_host":"{}","imap_port":{},"imap_email":"{}","discord_client_id":"{}","discord_channel_url":"{}","discord_trigger_games":"{}","onboarding_completed":{},"hotkeys":{}}}"#,
            Self::theme_key(self.theme),
            self.show_lyrics,
            self.audio_reactive_waves,
            self.aura_intensity,
            self.hover_to_open,
            self.auto_close_on_leave,
            self.oled_care,
            self.game_mode_hide_island,
            self.gamepad_haptics,
            self.clipboard_max_texts,
            self.clipboard_max_images,
            json_escape(&self.tv_profile_id),
            json_escape(&self.desktop_profile_id),
            json_escape(&self.playnite_path),
            self.mod_clipboard,
            self.mod_shelf,
            self.mod_weather,
            self.mod_gaming,
            self.mod_otp,
            self.mod_discord,
            self.mod_notifications,
            self.smart_browser_peek,
            self.otp_allow_any_app,
            self.imap_enabled,
            json_escape(&self.imap_provider),
            json_escape(&self.imap_host),
            self.imap_port,
            json_escape(&self.imap_email),
            json_escape(&self.discord_client_id),
            json_escape(&self.discord_channel_url),
            json_escape(&self.discord_trigger_games),
            self.onboarding_completed,
            self.hotkeys.to_json(),
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let v = parse_json(raw)?;
        let mut s = Self::default();
        if let Some(t) = v.get("theme").and_then(|x| x.as_str()) {
            s.theme = Self::parse_theme_key(t);
        }
        if let Some(b) = v.get("show_lyrics").and_then(|x| x.as_bool()) {
            s.show_lyrics = b;
        }
        if let Some(b) = v.get("audio_reactive_waves").and_then(|x| x.as_bool()) {
            s.audio_reactive_waves = b;
        }
        if let Some(n) = v.get("aura_intensity").and_then(|x| x.as_i64()) {
            s.aura_intensity = n.clamp(10, 100) as u8;
        }
        if let Some(b) = v.get("hover_to_open").and_then(|x| x.as_bool()) {
            s.hover_to_open = b;
        }
        if let Some(b) = v.get("auto_close_on_leave").and_then(|x| x.as_bool()) {
            s.auto_close_on_leave = b;
        }
        if let Some(b) = v.get("oled_care").and_then(|x| x.as_bool()) {
            s.oled_care = b;
        }
        if let Some(b) = v.get("game_mode_hide_island").and_then(|x| x.as_bool()) {
            s.game_mode_hide_island = b;
        }
        if let Some(b) = v.get("gamepad_haptics").and_then(|x| x.as_bool()) {
            s.gamepad_haptics = b;
        }
        if let Some(n) = v.get("clipboard_max_texts").and_then(|x| x.as_i64()) {
            s.clipboard_max_texts = n.clamp(5, 200) as usize;
        }
        if let Some(n) = v.get("clipboard_max_images").and_then(|x| x.as_i64()) {
            s.clipboard_max_images = n.clamp(2, 100) as usize;
        }
        if let Some(st) = v.get("tv_profile_id").and_then(|x| x.as_str()) {
            s.tv_profile_id = st.to_string();
        }
        if let Some(st) = v.get("desktop_profile_id").and_then(|x| x.as_str()) {
            s.desktop_profile_id = st.to_string();
        }
        if let Some(st) = v.get("playnite_path").and_then(|x| x.as_str()) {
            s.playnite_path = st.to_string();
        }
        if let Some(b) = v.get("mod_clipboard").and_then(|x| x.as_bool()) {
            s.mod_clipboard = b;
        }
        if let Some(b) = v.get("mod_shelf").and_then(|x| x.as_bool()) {
            s.mod_shelf = b;
        }
        if let Some(b) = v.get("mod_weather").and_then(|x| x.as_bool()) {
            s.mod_weather = b;
        }
        if let Some(b) = v.get("mod_gaming").and_then(|x| x.as_bool()) {
            s.mod_gaming = b;
        }
        if let Some(b) = v.get("mod_otp").and_then(|x| x.as_bool()) {
            s.mod_otp = b;
        }
        if let Some(b) = v.get("mod_discord").and_then(|x| x.as_bool()) {
            s.mod_discord = b;
        }
        if let Some(b) = v.get("mod_notifications").and_then(|x| x.as_bool()) {
            s.mod_notifications = b;
        }
        if let Some(b) = v.get("smart_browser_peek").and_then(|x| x.as_bool()) {
            s.smart_browser_peek = b;
        }
        if let Some(b) = v.get("otp_allow_any_app").and_then(|x| x.as_bool()) {
            s.otp_allow_any_app = b;
        }
        if let Some(b) = v.get("imap_enabled").and_then(|x| x.as_bool()) {
            s.imap_enabled = b;
        }
        if let Some(st) = v.get("imap_provider").and_then(|x| x.as_str()) {
            s.imap_provider = st.to_string();
        }
        if let Some(st) = v.get("imap_host").and_then(|x| x.as_str()) {
            s.imap_host = st.to_string();
        }
        if let Some(n) = v.get("imap_port").and_then(|x| x.as_i64()) {
            if (1..=65535).contains(&n) {
                s.imap_port = n as u16;
            }
        }
        if let Some(st) = v.get("imap_email").and_then(|x| x.as_str()) {
            s.imap_email = st.to_string();
        }
        if let Some(st) = v.get("discord_client_id").and_then(|x| x.as_str()) {
            s.discord_client_id = st.to_string();
        }
        if let Some(st) = v.get("discord_channel_url").and_then(|x| x.as_str()) {
            s.discord_channel_url = st.to_string();
        }
        if let Some(st) = v.get("discord_trigger_games").and_then(|x| x.as_str()) {
            s.discord_trigger_games = st.to_string();
        }
        // Existing v0/v4 configs without the field are assumed already onboarded.
        s.onboarding_completed = v
            .get("onboarding_completed")
            .and_then(|x| x.as_bool())
            .unwrap_or(true);
        if let Some(hk) = v.get("hotkeys") {
            s.hotkeys = HotkeyConfig::from_json_value(hk);
        }
        Some(s)
    }

    pub fn cycle_aura_intensity(&mut self) {
        self.aura_intensity = match self.aura_intensity {
            0..=29 => 40,
            30..=54 => 70,
            55..=84 => 100,
            _ => 20,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_round_trip() {
        let orig = AppSettings {
            theme: ThemeId::OledPure,
            show_lyrics: false,
            aura_intensity: 70,
            tv_profile_id: "tv_couch".into(),
            mod_discord: true,
            otp_allow_any_app: true,
            imap_enabled: true,
            imap_provider: "icloud".into(),
            imap_host: "imap.mail.me.com".into(),
            imap_port: 993,
            imap_email: "user@example.com".into(),
            ..Default::default()
        };
        let encoded = orig.to_json();
        let decoded = AppSettings::from_json(&encoded).expect("decode settings");
        assert_eq!(decoded, orig);
    }
}
