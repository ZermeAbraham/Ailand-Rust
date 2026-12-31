//! Pure Rust application settings model (zero OS dependencies).
//! JSON serialization/deserialization lives in `settings_serde.rs`.

use crate::hotkeys::HotkeyConfig;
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

/// Lightweight `Copy` snapshot of module visibility flags (avoids cloning `AppSettings` per frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleFlags {
    pub clipboard: bool,
    pub shelf: bool,
    pub weather: bool,
    pub gaming: bool,
    pub vault: bool,
    pub discord: bool,
}

impl ModuleFlags {
    pub const ALL_ON: Self = Self {
        clipboard: true,
        shelf: true,
        weather: true,
        gaming: true,
        vault: true,
        discord: true,
    };

    pub const fn from_settings(s: &AppSettings) -> Self {
        Self {
            clipboard: s.mod_clipboard,
            shelf: s.mod_shelf,
            weather: s.mod_weather,
            gaming: s.mod_gaming,
            vault: s.mod_vault,
            discord: s.mod_discord,
        }
    }

    pub const fn default_hub() -> Self {
        Self {
            clipboard: true,
            shelf: true,
            weather: true,
            gaming: true,
            vault: true,
            discord: false,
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
    pub eco_mode: bool,
    pub game_mode_hide_island: bool,
    pub app_launch_animations: bool,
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
    pub mod_vault: bool,
    pub vault_autolock_mins: u16,
    pub vault_hello_enabled: bool,
    pub mod_otp: bool,
    pub mod_discord: bool,
    pub mod_notifications: bool,
    pub otp_windows_notifications: bool,
    pub smooth_auto_lite: bool,
    pub battery_alerts: bool,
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
    pub discord_target_channel_id: String,
    pub discord_target_channel_name: String,
    pub discord_target_guild_name: String,
    pub discord_close_after_call: bool,
    pub onboarding_completed: bool,
    pub monitor_index: i32,
    pub x_offset_dip: i32,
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
            eco_mode: false,
            game_mode_hide_island: true,
            app_launch_animations: true,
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
            mod_vault: true,
            vault_autolock_mins: 5,
            vault_hello_enabled: true,
            mod_otp: true,
            mod_discord: false,
            mod_notifications: false,
            otp_windows_notifications: true,
            smooth_auto_lite: true,
            battery_alerts: true,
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
            discord_target_channel_id: String::new(),
            discord_target_channel_name: String::new(),
            discord_target_guild_name: String::new(),
            discord_close_after_call: true,
            onboarding_completed: false,
            monitor_index: -1,
            x_offset_dip: 0,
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

    pub fn cycle_aura_intensity(&mut self) {
        self.aura_intensity = match self.aura_intensity {
            0..=12 => 25,
            13..=37 => 50,
            38..=62 => 75,
            63..=87 => 100,
            _ => 0,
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
            discord_target_channel_id: "123456789012345678".into(),
            discord_target_channel_name: "General".into(),
            discord_target_guild_name: "Squad".into(),
            discord_close_after_call: false,
            otp_allow_any_app: true,
            otp_windows_notifications: false,
            smooth_auto_lite: false,
            battery_alerts: false,
            eco_mode: true,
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
