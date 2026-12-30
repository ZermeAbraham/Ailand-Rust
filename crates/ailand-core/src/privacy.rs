//! Pure privacy state model (active microphone/camera apps, system mute state),
//! Windows `ConsentStore` subkey name parser, and single-source-of-truth hit-test rects.

use crate::layout::{rounded_rect_contains, ExpandedHeaderLayout, RectF};
use crate::settings::ModuleFlags;

/// Compact idle pill width when an app is actively using mic or camera.
/// Kept `<= COMPACT_W + 60.0` so it fits comfortably inside `StageMode::TightCompact` (278 DIP).
pub const COMPACT_PRIVACY_W: f32 = 210.0;

/// Extra horizontal width reserved on the right side of the compact media pill for the privacy dot.
pub const COMPACT_MEDIA_PRIVACY_RESERVE: f32 = 24.0;

/// Current microphone/camera privacy status pushed by the event-driven watcher.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrivacyState {
    pub mic_apps: Vec<String>,
    pub cam_apps: Vec<String>,
    pub mic_muted: bool,
    pub has_mic_device: bool,
}

impl PrivacyState {
    pub fn mic_active(&self) -> bool {
        !self.mic_apps.is_empty()
    }

    pub fn cam_active(&self) -> bool {
        !self.cam_apps.is_empty()
    }

    pub fn is_any_active(&self) -> bool {
        self.mic_active() || self.cam_active()
    }

    pub fn show_expanded_chip(&self) -> bool {
        self.is_any_active() || (self.mic_muted && self.has_mic_device)
    }

    pub fn can_toggle_mute_from_compact(&self) -> bool {
        self.has_mic_device && (self.mic_active() || self.mic_muted)
    }

    pub fn primary_app(&self) -> Option<&str> {
        if self.mic_active() && self.cam_active() {
            if let Some(m) = self.mic_apps.first() {
                return Some(m.as_str());
            }
            return self.cam_apps.first().map(String::as_str);
        }
        if self.cam_active() {
            return self.cam_apps.first().map(String::as_str);
        }
        self.mic_apps.first().map(String::as_str)
    }

    pub fn compact_label(&self) -> String {
        if let Some(app) = self.primary_app() {
            return app.to_string();
        }
        if self.mic_muted && self.has_mic_device {
            return String::from("Mic OFF");
        }
        if self.cam_active() {
            return String::from("Cámara");
        }
        String::from("Mic")
    }
}

/// Converts a Windows `ConsentStore` subkey name into a short, human-readable app label.
/// Returns an empty string for Ailand's own process so it never triggers a false self-alert.
pub fn parse_consent_subkey_app_name(subkey: &str, non_packaged: bool) -> String {
    let trimmed = subkey.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if non_packaged {
        let last = trimmed
            .rsplit(['#', '\\', '/'])
            .next()
            .unwrap_or(trimmed)
            .trim();
        let stem = strip_exe_suffix(last);
        if stem.is_empty() {
            return String::new();
        }
        let low = stem.to_ascii_lowercase();
        if low == "ailand" || low == "ailand-native" || low.starts_with("ailand_") {
            return String::new();
        }
        if let Some(mapped) = map_known_exe(&low) {
            return mapped.to_string();
        }
        humanize_stem(stem)
    } else {
        let without_pub = match trimmed.rsplit_once('_') {
            Some((prefix, _pub_id)) if !prefix.is_empty() => prefix,
            _ => trimmed,
        };
        let cleaned = strip_known_uwp_prefix(without_pub);
        let low = cleaned.to_ascii_lowercase();
        if low.is_empty() || low == "ailand" || low == "ailandnative" {
            return String::new();
        }
        if let Some(mapped) = map_known_uwp(&low) {
            return mapped.to_string();
        }
        let tail = cleaned.rsplit('.').next().unwrap_or(cleaned).trim();
        if tail.is_empty() {
            String::new()
        } else {
            humanize_stem(tail)
        }
    }
}

fn strip_exe_suffix(name: &str) -> &str {
    if name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
        &name[..name.len() - 4]
    } else {
        name
    }
}

fn map_known_exe(low: &str) -> Option<&'static str> {
    match low {
        "discord" | "discordptb" | "discordcanary" => Some("Discord"),
        "obs64" | "obs32" => Some("OBS Studio"),
        "steamwebhelper" | "steam" => Some("Steam"),
        "chrome" => Some("Chrome"),
        "msedge" => Some("Edge"),
        "firefox" => Some("Firefox"),
        "brave" => Some("Brave"),
        "opera" | "opera_gx" => Some("Opera"),
        "code" => Some("VS Code"),
        "zoom" => Some("Zoom"),
        "ms-teams" | "teams" => Some("Teams"),
        "whatsapp" | "whatsapp.root" => Some("WhatsApp"),
        "telegram" => Some("Telegram"),
        "nvcontainer" | "nvidia broadcast" => Some("NVIDIA Broadcast"),
        "voicemeeter" | "voicemeeterpro" | "voicemeeter8" => Some("Voicemeeter"),
        "audacity" => Some("Audacity"),
        "cs2" => Some("CS2"),
        _ => None,
    }
}

fn strip_known_uwp_prefix(name: &str) -> &str {
    if let Some((first, rest)) = name.split_once('.') {
        if first.eq_ignore_ascii_case("microsoft")
            || (!first.is_empty()
                && first.len() >= 6
                && first.len() <= 10
                && first.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return rest;
        }
    }
    name
}

fn map_known_uwp(low: &str) -> Option<&'static str> {
    match low {
        "whatsappdesktop" => Some("WhatsApp"),
        "windowscamera" => Some("Cámara"),
        "gamingapp" => Some("Xbox Game Bar"),
        "screensketch" => Some("Recortes"),
        "msteams" => Some("Teams"),
        "skypeapp" => Some("Skype"),
        "soundrecorder" | "windowssoundrecorder" => Some("Grabadora"),
        "yourphone" => Some("Enlace Móvil"),
        _ => None,
    }
}

fn humanize_stem(stem: &str) -> String {
    let replaced = stem.replace(['_', '-'], " ");
    let trimmed = replaced.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.chars().all(|c| !c.is_ascii_uppercase()) {
        let mut chars = trimmed.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(trimmed.len());
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
            return out;
        }
    }
    trimmed.to_string()
}

/// Hit-test rectangle for the privacy badge/dot inside `IslandState::Compact`.
/// Single source of truth shared between renderer and click handler.
pub fn compact_privacy_hit_rect(
    pill: RectF,
    has_media: bool,
    privacy: &PrivacyState,
) -> Option<RectF> {
    if !privacy.is_any_active() {
        return None;
    }
    if has_media {
        if pill.w < 180.0 {
            return None;
        }
        Some(RectF::new(pill.right() - 28.0, pill.center_y() - 11.0, 22.0, 22.0))
    } else {
        let w = 72.0f32.min((pill.w - 60.0).max(24.0));
        Some(RectF::new(pill.x + 7.0, pill.center_y() - 11.0, w, 22.0))
    }
}

/// Hit-test check for the privacy/mute chip inside the expanded hub header.
pub fn hit_test_expanded_privacy(
    pill: RectF,
    modules: ModuleFlags,
    privacy: &PrivacyState,
    px: f32,
    py: f32,
) -> bool {
    if !privacy.show_expanded_chip() {
        return false;
    }
    let header = ExpandedHeaderLayout::for_pill_with_modules(pill, modules);
    header.privacy_btn.w >= 24.0 && rounded_rect_contains(header.privacy_btn, 12.0, px, py)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{EXPANDED_H, EXPANDED_W};

    #[test]
    fn parses_non_packaged_and_uwp_consent_subkeys() {
        assert_eq!(
            parse_consent_subkey_app_name(
                "C:#Users#abrah#AppData#Local#Discord#app-1.0.9217#Discord.exe",
                true
            ),
            "Discord"
        );
        assert_eq!(
            parse_consent_subkey_app_name(
                "C:#Program Files (x86)#Steam#bin#cef#cef.win64#steamwebhelper.exe",
                true
            ),
            "Steam"
        );
        assert_eq!(
            parse_consent_subkey_app_name("C:#Program Files#obs-studio#bin#64bit#obs64.exe", true),
            "OBS Studio"
        );
        assert_eq!(
            parse_consent_subkey_app_name("C:#Users#abrah#AppData#Local#AilandNative#ailand.exe", true),
            ""
        );
        assert_eq!(
            parse_consent_subkey_app_name("C:#Tools#my_audio-app.exe", true),
            "My audio app"
        );
        assert_eq!(
            parse_consent_subkey_app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm", false),
            "WhatsApp"
        );
        assert_eq!(
            parse_consent_subkey_app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", false),
            "Cámara"
        );
        assert_eq!(
            parse_consent_subkey_app_name("MSTeams_8wekyb3d8bbwe", false),
            "Teams"
        );
    }

    #[test]
    fn compact_and_expanded_hit_rects_respect_state_and_bounds() {
        let idle = PrivacyState::default();
        let pill_idle = RectF::new(0.0, 12.0, 152.0, 34.0);
        assert_eq!(compact_privacy_hit_rect(pill_idle, false, &idle), None);

        let active = PrivacyState {
            mic_apps: vec!["Discord".into()],
            cam_apps: Vec::new(),
            mic_muted: false,
            has_mic_device: true,
        };
        let pill_priv = RectF::new(0.0, 12.0, COMPACT_PRIVACY_W, 34.0);
        let badge = compact_privacy_hit_rect(pill_priv, false, &active).expect("idle badge");
        assert!(badge.w >= 70.0 && badge.right() < pill_priv.right() - 80.0);

        let pill_media = RectF::new(0.0, 12.0, 260.0, 40.0);
        let dot = compact_privacy_hit_rect(pill_media, true, &active).expect("media dot");
        assert!(dot.right() <= pill_media.right());

        let expanded = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let hdr = ExpandedHeaderLayout::for_pill_with_modules(expanded, ModuleFlags::ALL_ON);
        assert!(hdr.privacy_btn.w >= 24.0);
        assert!(hit_test_expanded_privacy(
            expanded,
            ModuleFlags::ALL_ON,
            &active,
            hdr.privacy_btn.center_x(),
            hdr.privacy_btn.center_y(),
        ));
    }

    #[test]
    fn island_model_widens_and_restores_compact_pill_for_privacy() {
        use crate::layout::{COMPACT_W, StageMode};
        use crate::state::{IslandModel, IslandState};

        let mut model = IslandModel::new();
        assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
        assert_eq!(model.target_pill_for(IslandState::Compact).rect.w, COMPACT_W);

        let active = PrivacyState {
            mic_apps: vec!["Discord".into()],
            cam_apps: Vec::new(),
            mic_muted: false,
            has_mic_device: true,
        };
        assert!(model.apply_privacy_state(active.clone()));
        assert!(!model.apply_privacy_state(active));
        assert_eq!(model.target_pill_for(IslandState::Compact).rect.w, COMPACT_PRIVACY_W);
        assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
        for _ in 0..180 {
            if !model.step(1.0 / 60.0) {
                break;
            }
        }
        assert!(model.is_settled());
        assert!((model.current_pill().rect.w - COMPACT_PRIVACY_W).abs() < 1.0);

        let cleared = PrivacyState {
            has_mic_device: true,
            ..Default::default()
        };
        assert!(model.apply_privacy_state(cleared));
        assert_eq!(model.target_pill_for(IslandState::Compact).rect.w, COMPACT_W);
        for _ in 0..180 {
            if !model.step(1.0 / 60.0) {
                break;
            }
        }
        assert!(model.is_settled());
        assert!((model.current_pill().rect.w - COMPACT_W).abs() < 1.0);
    }
}
