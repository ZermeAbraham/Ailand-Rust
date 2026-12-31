//! Customizable global hotkeys model, parsing, and Windows-reserved shortcut validation.

mod parse;

pub use parse::{
    validate_hotkey_binding, HotkeyValidation, HK_MOD_ALT, HK_MOD_CONTROL, HK_MOD_SHIFT,
    HK_MOD_WIN,
};
use parse::{name_to_vk, vk_to_name};

use crate::json::{json_escape, JsonValue};

/// All user-configurable global hotkey actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    GameBar,
    TogglePeek,
    ToggleHdr,
    Profile1,
    Profile2,
    Profile3,
    Profile4,
    Profile5,
    QuickAsk,
    Screenshot,
    PasteOtp,
    DiscordVoice,
    Vault,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 13] = [
        HotkeyAction::GameBar,
        HotkeyAction::TogglePeek,
        HotkeyAction::ToggleHdr,
        HotkeyAction::Profile1,
        HotkeyAction::Profile2,
        HotkeyAction::Profile3,
        HotkeyAction::Profile4,
        HotkeyAction::Profile5,
        HotkeyAction::QuickAsk,
        HotkeyAction::Screenshot,
        HotkeyAction::PasteOtp,
        HotkeyAction::DiscordVoice,
        HotkeyAction::Vault,
    ];

    pub const fn index(self) -> usize {
        match self {
            HotkeyAction::GameBar => 0,
            HotkeyAction::TogglePeek => 1,
            HotkeyAction::ToggleHdr => 2,
            HotkeyAction::Profile1 => 3,
            HotkeyAction::Profile2 => 4,
            HotkeyAction::Profile3 => 5,
            HotkeyAction::Profile4 => 6,
            HotkeyAction::Profile5 => 7,
            HotkeyAction::QuickAsk => 8,
            HotkeyAction::Screenshot => 9,
            HotkeyAction::PasteOtp => 10,
            HotkeyAction::DiscordVoice => 11,
            HotkeyAction::Vault => 12,
        }
    }

    pub const fn id(self) -> i32 { (self.index() + 1) as i32 }

    pub fn from_id(id: i32) -> Option<Self> {
        if id >= 1 && (id as usize) <= Self::ALL.len() { Some(Self::ALL[(id - 1) as usize]) } else { None }
    }

    pub const fn key(self) -> &'static str {
        match self {
            HotkeyAction::GameBar => "gamebar",
            HotkeyAction::TogglePeek => "toggle_peek",
            HotkeyAction::ToggleHdr => "toggle_hdr",
            HotkeyAction::Profile1 => "profile_1",
            HotkeyAction::Profile2 => "profile_2",
            HotkeyAction::Profile3 => "profile_3",
            HotkeyAction::Profile4 => "profile_4",
            HotkeyAction::Profile5 => "profile_5",
            HotkeyAction::QuickAsk => "quick_ask",
            HotkeyAction::Screenshot => "screenshot",
            HotkeyAction::PasteOtp => "paste_otp",
            HotkeyAction::DiscordVoice => "discord_voice",
            HotkeyAction::Vault => "vault",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            HotkeyAction::GameBar => "Game Bar",
            HotkeyAction::TogglePeek => "Replegar al borde",
            HotkeyAction::ToggleHdr => "Alternar HDR",
            HotkeyAction::Profile1 => "Perfil pantalla 1",
            HotkeyAction::Profile2 => "Perfil pantalla 2",
            HotkeyAction::Profile3 => "Perfil pantalla 3",
            HotkeyAction::Profile4 => "Perfil pantalla 4",
            HotkeyAction::Profile5 => "Perfil pantalla 5",
            HotkeyAction::QuickAsk => "Quick Ask (Gemini / Apps)",
            HotkeyAction::Screenshot => "Captura y Editor OCR",
            HotkeyAction::PasteOtp => "Pegar último OTP",
            HotkeyAction::DiscordVoice => "Discord Voz (Mute / Canal)",
            HotkeyAction::Vault => "Bóveda (Bitwarden / Vaultwarden)",
        }
    }

    pub const fn default_binding(self) -> HotkeyBinding {
        let ca = HK_MOD_CONTROL | HK_MOD_ALT;
        match self {
            HotkeyAction::GameBar => HotkeyBinding::new(ca, b'G' as u32),
            HotkeyAction::TogglePeek => HotkeyBinding::new(ca, b'S' as u32),
            HotkeyAction::ToggleHdr => HotkeyBinding::new(ca | HK_MOD_SHIFT, b'H' as u32),
            HotkeyAction::Profile1 => HotkeyBinding::new(ca, b'1' as u32),
            HotkeyAction::Profile2 => HotkeyBinding::new(ca, b'2' as u32),
            HotkeyAction::Profile3 => HotkeyBinding::new(ca, b'3' as u32),
            HotkeyAction::Profile4 => HotkeyBinding::new(ca, b'4' as u32),
            HotkeyAction::Profile5 => HotkeyBinding::new(ca, b'5' as u32),
            HotkeyAction::QuickAsk => HotkeyBinding::new(ca, 0x20),
            HotkeyAction::Screenshot => HotkeyBinding::new(ca, b'P' as u32),
            HotkeyAction::PasteOtp => HotkeyBinding::new(ca, b'O' as u32),
            HotkeyAction::DiscordVoice => HotkeyBinding::new(ca, b'D' as u32),
            HotkeyAction::Vault => HotkeyBinding::new(ca, b'K' as u32),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct HotkeyBinding {
    pub modifiers: u32,
    pub vk: u32,
}

impl HotkeyBinding {
    pub const fn new(modifiers: u32, vk: u32) -> Self { Self { modifiers, vk } }
    pub const fn empty() -> Self { Self { modifiers: 0, vk: 0 } }
    pub const fn is_empty(self) -> bool { self.vk == 0 }

    pub fn format_label(self) -> String {
        if self.is_empty() { return String::from("Sin asignar"); }
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if (self.modifiers & HK_MOD_CONTROL) != 0 { parts.push(String::from("Ctrl")); }
        if (self.modifiers & HK_MOD_ALT) != 0 { parts.push(String::from("Alt")); }
        if (self.modifiers & HK_MOD_SHIFT) != 0 { parts.push(String::from("Shift")); }
        if (self.modifiers & HK_MOD_WIN) != 0 { parts.push(String::from("Win")); }
        parts.push(vk_to_name(self.vk));
        parts.join(" + ")
    }

    pub fn to_spec(self) -> String {
        if self.is_empty() { String::new() } else { format!("{}:{}", self.modifiers, self.vk) }
    }

    pub fn parse_spec(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() { return Some(Self::empty()); }
        if let Some((m_str, v_str)) = trimmed.split_once(':') {
            return Some(Self { modifiers: m_str.trim().parse().ok()?, vk: v_str.trim().parse().ok()? });
        }
        let mut mods = 0u32;
        let mut vk = 0u32;
        for tok in trimmed.split('+') {
            let t = tok.trim().to_ascii_uppercase();
            match t.as_str() {
                "CTRL" | "CONTROL" => mods |= HK_MOD_CONTROL,
                "ALT" => mods |= HK_MOD_ALT,
                "SHIFT" => mods |= HK_MOD_SHIFT,
                "WIN" | "SUPER" | "META" => mods |= HK_MOD_WIN,
                _ => vk = name_to_vk(&t)?,
            }
        }
        (vk != 0).then_some(Self { modifiers: mods, vk })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConfig {
    bindings: [HotkeyBinding; 13],
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        let mut bindings = [HotkeyBinding::empty(); 13];
        for act in HotkeyAction::ALL {
            bindings[act.index()] = act.default_binding();
        }
        Self { bindings }
    }
}

impl HotkeyConfig {
    pub fn get(&self, action: HotkeyAction) -> HotkeyBinding { self.bindings[action.index()] }

    pub fn find_conflict(&self, action: HotkeyAction, binding: HotkeyBinding) -> Option<HotkeyAction> {
        if binding.is_empty() { return None; }
        HotkeyAction::ALL.into_iter().find(|&other| other != action && self.get(other) == binding)
    }

    pub fn set(&mut self, action: HotkeyAction, binding: HotkeyBinding) -> HotkeyValidation {
        let v = validate_hotkey_binding(binding);
        if v != HotkeyValidation::Valid {
            return v;
        }
        if !binding.is_empty() {
            if let Some(other) = self.find_conflict(action, binding) {
                return HotkeyValidation::Conflict(other.label());
            }
        }
        self.bindings[action.index()] = binding;
        HotkeyValidation::Valid
    }

    pub fn reset_defaults(&mut self) { *self = Self::default(); }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        for (i, act) in HotkeyAction::ALL.into_iter().enumerate() {
            if i > 0 { out.push(','); }
            out.push_str(&format!(r#""{}":"{}""#, act.key(), json_escape(&self.get(act).to_spec())));
        }
        out.push('}');
        out
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let defaults = Self::default();
        let mut parsed = defaults.bindings;
        for act in HotkeyAction::ALL {
            if let Some(raw) = v.get(act.key()).and_then(|x| x.as_str()) {
                if let Some(binding) = HotkeyBinding::parse_spec(raw) {
                    if validate_hotkey_binding(binding) == HotkeyValidation::Valid {
                        parsed[act.index()] = binding;
                    }
                }
            }
        }
        // Deduplicate any conflicting non-empty bindings by restoring later duplicates to empty.
        for i in 0..parsed.len() {
            if parsed[i].is_empty() {
                continue;
            }
            for j in (i + 1)..parsed.len() {
                if parsed[j] == parsed[i] {
                    parsed[j] = HotkeyBinding::empty();
                }
            }
        }
        Self { bindings: parsed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;

    #[test]
    fn hotkey_config_round_trip() {
        let mut cfg = HotkeyConfig::default();
        assert_eq!(cfg.set(HotkeyAction::GameBar, HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_SHIFT, b'J' as u32)), HotkeyValidation::Valid);
        assert!(matches!(
            cfg.set(HotkeyAction::QuickAsk, HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_SHIFT, b'J' as u32)),
            HotkeyValidation::Conflict(_)
        ));
        cfg.bindings[HotkeyAction::PasteOtp.index()] = HotkeyBinding::empty();
        let parsed = parse_json(&cfg.to_json()).expect("parse hotkey json");
        assert_eq!(HotkeyConfig::from_json_value(&parsed), cfg);
    }
}
