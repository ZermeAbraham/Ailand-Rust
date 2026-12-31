//! JSON serialization & deserialization helpers for `AppSettings`.

use crate::hotkeys::HotkeyConfig;
use crate::json::{json_escape, parse_json, JsonValue};
use crate::settings::AppSettings;

impl AppSettings {
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"theme":"{}","show_lyrics":{},"audio_reactive_waves":{},"aura_intensity":{},"hover_to_open":{},"auto_close_on_leave":{},"oled_care":{},"eco_mode":{},"game_mode_hide_island":{},"app_launch_animations":{},"gamepad_haptics":{},"clipboard_max_texts":{},"clipboard_max_images":{},"tv_profile_id":"{}","desktop_profile_id":"{}","playnite_path":"{}","mod_clipboard":{},"mod_shelf":{},"mod_weather":{},"mod_gaming":{},"mod_vault":{},"vault_autolock_mins":{},"vault_hello_enabled":{},"mod_otp":{},"mod_discord":{},"mod_notifications":{},"otp_windows_notifications":{},"smooth_auto_lite":{},"battery_alerts":{},"smart_browser_peek":{},"otp_allow_any_app":{},"imap_enabled":{},"imap_provider":"{}","imap_host":"{}","imap_port":{},"imap_email":"{}","discord_client_id":"{}","discord_channel_url":"{}","discord_trigger_games":"{}","discord_target_channel_id":"{}","discord_target_channel_name":"{}","discord_target_guild_name":"{}","discord_close_after_call":{},"onboarding_completed":{},"monitor_index":{},"x_offset_dip":{},"hotkeys":{}}}"#,
            Self::theme_key(self.theme),
            self.show_lyrics,
            self.audio_reactive_waves,
            self.aura_intensity,
            self.hover_to_open,
            self.auto_close_on_leave,
            self.oled_care,
            self.eco_mode,
            self.game_mode_hide_island,
            self.app_launch_animations,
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
            self.mod_vault,
            self.vault_autolock_mins,
            self.vault_hello_enabled,
            self.mod_otp,
            self.mod_discord,
            self.mod_notifications,
            self.otp_windows_notifications,
            self.smooth_auto_lite,
            self.battery_alerts,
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
            json_escape(&self.discord_target_channel_id),
            json_escape(&self.discord_target_channel_name),
            json_escape(&self.discord_target_guild_name),
            self.discord_close_after_call,
            self.onboarding_completed,
            self.monitor_index,
            self.x_offset_dip,
            self.hotkeys.to_json(),
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let v = parse_json(raw)?;
        if !matches!(v, JsonValue::Object(_)) {
            return None;
        }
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
            s.aura_intensity = n.clamp(0, 100) as u8;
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
        if let Some(b) = v.get("eco_mode").and_then(|x| x.as_bool()) {
            s.eco_mode = b;
        }
        if let Some(b) = v.get("game_mode_hide_island").and_then(|x| x.as_bool()) {
            s.game_mode_hide_island = b;
        }
        if let Some(b) = v.get("app_launch_animations").and_then(|x| x.as_bool()) {
            s.app_launch_animations = b;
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
        if let Some(b) = v.get("mod_vault").and_then(|x| x.as_bool()) {
            s.mod_vault = b;
        }
        if let Some(n) = v.get("vault_autolock_mins").and_then(|x| x.as_i64()) {
            s.vault_autolock_mins = n.clamp(1, 60) as u16;
        }
        if let Some(b) = v.get("vault_hello_enabled").and_then(|x| x.as_bool()) {
            s.vault_hello_enabled = b;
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
        if let Some(b) = v.get("otp_windows_notifications").and_then(|x| x.as_bool()) {
            s.otp_windows_notifications = b;
        }
        if let Some(b) = v.get("smooth_auto_lite").and_then(|x| x.as_bool()) {
            s.smooth_auto_lite = b;
        }
        if let Some(b) = v.get("battery_alerts").and_then(|x| x.as_bool()) {
            s.battery_alerts = b;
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
        if let Some(st) = v.get("discord_target_channel_id").and_then(|x| x.as_str()) {
            s.discord_target_channel_id = st.to_string();
        }
        if let Some(st) = v.get("discord_target_channel_name").and_then(|x| x.as_str()) {
            s.discord_target_channel_name = st.to_string();
        }
        if let Some(st) = v.get("discord_target_guild_name").and_then(|x| x.as_str()) {
            s.discord_target_guild_name = st.to_string();
        }
        if let Some(b) = v.get("discord_close_after_call").and_then(|x| x.as_bool()) {
            s.discord_close_after_call = b;
        }
        // Existing v0/v4 configs without the field are assumed already onboarded.
        s.onboarding_completed = v
            .get("onboarding_completed")
            .and_then(|x| x.as_bool())
            .unwrap_or(true);
        if let Some(n) = v.get("monitor_index").and_then(|x| x.as_i64()) {
            s.monitor_index = n.clamp(-1, 15) as i32;
        }
        if let Some(n) = v.get("x_offset_dip").and_then(|x| x.as_i64()) {
            s.x_offset_dip = n.clamp(-4000, 4000) as i32;
        }
        if let Some(hk) = v.get("hotkeys") {
            s.hotkeys = HotkeyConfig::from_json_value(hk);
        }
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_object_settings_json() {
        assert!(AppSettings::from_json("null").is_none());
        assert!(AppSettings::from_json("123").is_none());
        assert!(AppSettings::from_json("[]").is_none());
        assert!(AppSettings::from_json("\"hello\"").is_none());
        assert!(AppSettings::from_json("{}").is_some());
    }
}
