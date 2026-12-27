//! Customizable global hotkeys model, parsing, and Windows-reserved shortcut validation.

use crate::json::{json_escape, JsonValue};

pub const HK_MOD_ALT: u32 = 0x0001;
pub const HK_MOD_CONTROL: u32 = 0x0002;
pub const HK_MOD_SHIFT: u32 = 0x0004;
pub const HK_MOD_WIN: u32 = 0x0008;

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
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 12] = [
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
        }
    }

    pub const fn id(self) -> i32 {
        (self.index() + 1) as i32
    }

    pub fn from_id(id: i32) -> Option<Self> {
        if id >= 1 && (id as usize) <= Self::ALL.len() {
            Some(Self::ALL[(id - 1) as usize])
        } else {
            None
        }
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
            HotkeyAction::QuickAsk => HotkeyBinding::new(ca, 0x20), // Space
            HotkeyAction::Screenshot => HotkeyBinding::new(ca, b'P' as u32),
            HotkeyAction::PasteOtp => HotkeyBinding::new(ca, b'O' as u32),
            HotkeyAction::DiscordVoice => HotkeyBinding::new(ca, b'D' as u32),
        }
    }
}

/// A Win32 `RegisterHotKey`-compatible `(modifiers, virtual_key)` binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct HotkeyBinding {
    pub modifiers: u32,
    pub vk: u32,
}

impl HotkeyBinding {
    pub const fn new(modifiers: u32, vk: u32) -> Self {
        Self { modifiers, vk }
    }

    pub const fn empty() -> Self {
        Self {
            modifiers: 0,
            vk: 0,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.vk == 0
    }

    pub fn format_label(self) -> String {
        if self.is_empty() {
            return String::from("Sin asignar");
        }
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if (self.modifiers & HK_MOD_CONTROL) != 0 {
            parts.push(String::from("Ctrl"));
        }
        if (self.modifiers & HK_MOD_ALT) != 0 {
            parts.push(String::from("Alt"));
        }
        if (self.modifiers & HK_MOD_SHIFT) != 0 {
            parts.push(String::from("Shift"));
        }
        if (self.modifiers & HK_MOD_WIN) != 0 {
            parts.push(String::from("Win"));
        }
        parts.push(vk_to_name(self.vk));
        parts.join(" + ")
    }

    pub fn to_spec(self) -> String {
        if self.is_empty() {
            return String::new();
        }
        format!("{}:{}", self.modifiers, self.vk)
    }

    pub fn parse_spec(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Some(Self::empty());
        }
        if let Some((m_str, v_str)) = trimmed.split_once(':') {
            let modifiers = m_str.trim().parse::<u32>().ok()?;
            let vk = v_str.trim().parse::<u32>().ok()?;
            return Some(Self { modifiers, vk });
        }
        // Also accept human-readable specs like "Ctrl+Alt+G".
        let mut mods = 0u32;
        let mut vk = 0u32;
        for tok in trimmed.split('+') {
            let t = tok.trim().to_ascii_uppercase();
            match t.as_str() {
                "CTRL" | "CONTROL" => mods |= HK_MOD_CONTROL,
                "ALT" => mods |= HK_MOD_ALT,
                "SHIFT" => mods |= HK_MOD_SHIFT,
                "WIN" | "SUPER" | "META" => mods |= HK_MOD_WIN,
                _ => {
                    vk = name_to_vk(&t)?;
                }
            }
        }
        (vk != 0).then_some(Self { modifiers: mods, vk })
    }
}

/// Result of validating a candidate hotkey against Windows-reserved shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyValidation {
    Valid,
    ReservedByWindows(&'static str),
    NeedsModifier,
    UnsupportedKey,
}

impl HotkeyValidation {
    pub fn error_message(self) -> Option<String> {
        match self {
            HotkeyValidation::Valid => None,
            HotkeyValidation::ReservedByWindows(reason) => {
                Some(format!("Reservado por Windows ({reason})"))
            }
            HotkeyValidation::NeedsModifier => {
                Some(String::from("Usa Ctrl, Alt o Win junto con otra tecla"))
            }
            HotkeyValidation::UnsupportedKey => {
                Some(String::from("Tecla no válida como atajo global"))
            }
        }
    }
}

fn is_modifier_or_blocked_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x08 | 0x09 | 0x0D | 0x10..=0x12 | 0x14 | 0x1B | 0x5B | 0x5C | 0xA0..=0xA5
    )
}

pub fn validate_hotkey_binding(b: HotkeyBinding) -> HotkeyValidation {
    if b.is_empty() {
        return HotkeyValidation::Valid;
    }
    if is_modifier_or_blocked_vk(b.vk) {
        return HotkeyValidation::UnsupportedKey;
    }
    let m = b.modifiers & (HK_MOD_CONTROL | HK_MOD_ALT | HK_MOD_SHIFT | HK_MOD_WIN);
    let has_primary_mod = (m & (HK_MOD_CONTROL | HK_MOD_ALT | HK_MOD_WIN)) != 0;
    if !has_primary_mod {
        return HotkeyValidation::NeedsModifier;
    }

    let c = (m & HK_MOD_CONTROL) != 0;
    let a = (m & HK_MOD_ALT) != 0;
    let s = (m & HK_MOD_SHIFT) != 0;
    let w = (m & HK_MOD_WIN) != 0;

    let reserved = match (w, c, a, s, b.vk) {
        (true, false, true, false, 0x42) => Some("Win+Alt+B · HDR"),
        (false, true, true, false, 0x42) => Some("Ctrl+Alt+B · HDR"),
        (true, false, false, false, 0x56) => Some("Win+V · Portapapeles"),
        (true, false, false, true, 0x53) => Some("Win+Shift+S · Recortes"),
        (true, false, false, false, 0x47) => Some("Win+G · Xbox Game Bar"),
        (true, false, false, false, 0x4C) => Some("Win+L · Bloquear"),
        (true, false, false, false, 0x44) => Some("Win+D · Escritorio"),
        (true, false, false, false, 0x4D) => Some("Win+M · Minimizar"),
        (true, false, false, false, 0x45) => Some("Win+E · Explorador"),
        (true, false, false, false, 0x52) => Some("Win+R · Ejecutar"),
        (true, false, false, false, 0x49) => Some("Win+I · Configuración"),
        (true, false, false, false, 0x58) => Some("Win+X · Menú sistema"),
        (true, false, false, false, 0x09) => Some("Win+Tab · Vista tareas"),
        (true, false, false, false, 0x20) => Some("Win+Space · Idioma"),
        (true, false, false, false, 0x50) => Some("Win+P · Proyectar"),
        (true, false, false, false, 0x4B) => Some("Win+K · Transmitir"),
        (true, false, false, false, 0x41) => Some("Win+A · Acciones rápidas"),
        (true, false, false, false, 0x4E) => Some("Win+N · Notificaciones"),
        (true, false, false, false, 0x57) => Some("Win+W · Widgets"),
        (true, false, false, false, 0x5A) => Some("Win+Z · Snap Layouts"),
        (true, true, false, false, 0x44) => Some("Win+Ctrl+D · Nuevo escritorio"),
        (true, true, false, false, 0x73) => Some("Win+Ctrl+F4 · Cerrar escritorio"),
        (true, true, false, false, 0x25) => Some("Win+Ctrl+Izq · Escritorio"),
        (true, true, false, false, 0x27) => Some("Win+Ctrl+Der · Escritorio"),
        (false, false, true, false, 0x09) => Some("Alt+Tab · Cambiar ventana"),
        (false, false, true, false, 0x73) => Some("Alt+F4 · Cerrar ventana"),
        (false, false, true, false, 0x20) => Some("Alt+Space · Menú ventana"),
        (false, true, false, true, 0x1B) => Some("Ctrl+Shift+Esc · Administrador tareas"),
        (false, true, true, false, 0x2E) => Some("Ctrl+Alt+Supr · Seguridad"),
        _ => None,
    };

    if let Some(reason) = reserved {
        HotkeyValidation::ReservedByWindows(reason)
    } else {
        HotkeyValidation::Valid
    }
}

fn vk_to_name(vk: u32) -> String {
    match vk {
        0x20 => String::from("Space"),
        0x21 => String::from("PgUp"),
        0x22 => String::from("PgDn"),
        0x23 => String::from("End"),
        0x24 => String::from("Home"),
        0x25 => String::from("Izq"),
        0x26 => String::from("Arr"),
        0x27 => String::from("Der"),
        0x28 => String::from("Aba"),
        0x2C => String::from("ImprPant"),
        0x2D => String::from("Ins"),
        0x2E => String::from("Del"),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0xC0 => String::from("`"),
        0xBD => String::from("-"),
        0xBB => String::from("="),
        0xDB => String::from("["),
        0xDD => String::from("]"),
        _ => format!("VK_{vk:02X}"),
    }
}

fn name_to_vk(s: &str) -> Option<u32> {
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b as u32);
        }
    }
    match s {
        "SPACE" => Some(0x20),
        "PGUP" => Some(0x21),
        "PGDN" => Some(0x22),
        "END" => Some(0x23),
        "HOME" => Some(0x24),
        "LEFT" | "IZQ" => Some(0x25),
        "UP" | "ARR" => Some(0x26),
        "RIGHT" | "DER" => Some(0x27),
        "DOWN" | "ABA" => Some(0x28),
        "PRTSC" | "IMPRPANT" => Some(0x2C),
        "INS" => Some(0x2D),
        "DEL" | "DELETE" | "SUPR" => Some(0x2E),
        _ if s.starts_with('F') => {
            let n = s[1..].parse::<u32>().ok()?;
            (1..=24).contains(&n).then_some(0x6F + n)
        }
        _ => None,
    }
}

/// Complete map of customizable global hotkeys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConfig {
    bindings: [HotkeyBinding; 12],
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        let mut bindings = [HotkeyBinding::empty(); 12];
        for act in HotkeyAction::ALL {
            bindings[act.index()] = act.default_binding();
        }
        Self { bindings }
    }
}

impl HotkeyConfig {
    pub fn get(&self, action: HotkeyAction) -> HotkeyBinding {
        self.bindings[action.index()]
    }

    pub fn set(&mut self, action: HotkeyAction, binding: HotkeyBinding) -> HotkeyValidation {
        let v = validate_hotkey_binding(binding);
        if v == HotkeyValidation::Valid {
            self.bindings[action.index()] = binding;
        }
        v
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        for (i, act) in HotkeyAction::ALL.into_iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let spec = self.get(act).to_spec();
            out.push_str(&format!(r#""{}":"{}""#, act.key(), json_escape(&spec)));
        }
        out.push('}');
        out
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let mut cfg = Self::default();
        for act in HotkeyAction::ALL {
            if let Some(raw) = v.get(act.key()).and_then(|x| x.as_str()) {
                if let Some(binding) = HotkeyBinding::parse_spec(raw) {
                    if validate_hotkey_binding(binding) == HotkeyValidation::Valid {
                        cfg.bindings[act.index()] = binding;
                    }
                }
            }
        }
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;

    #[test]
    fn rejects_windows_reserved_shortcuts_and_accepts_safe_ones() {
        assert!(matches!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN | HK_MOD_ALT, b'B' as u32)),
            HotkeyValidation::ReservedByWindows(_)
        ));
        assert!(matches!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_ALT, b'B' as u32)),
            HotkeyValidation::ReservedByWindows(_)
        ));
        assert!(matches!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN, b'V' as u32)),
            HotkeyValidation::ReservedByWindows(_)
        ));
        assert!(matches!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN | HK_MOD_SHIFT, b'S' as u32)),
            HotkeyValidation::ReservedByWindows(_)
        ));
        assert!(matches!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_SHIFT, b'G' as u32)),
            HotkeyValidation::NeedsModifier
        ));
        assert_eq!(
            validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_ALT, b'G' as u32)),
            HotkeyValidation::Valid
        );
        assert_eq!(validate_hotkey_binding(HotkeyBinding::empty()), HotkeyValidation::Valid);
    }

    #[test]
    fn hotkey_config_round_trip() {
        let mut cfg = HotkeyConfig::default();
        assert_eq!(
            cfg.set(
                HotkeyAction::GameBar,
                HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_SHIFT, b'J' as u32),
            ),
            HotkeyValidation::Valid
        );
        cfg.bindings[HotkeyAction::PasteOtp.index()] = HotkeyBinding::empty();
        let raw = cfg.to_json();
        let parsed = parse_json(&raw).expect("parse hotkey json");
        let restored = HotkeyConfig::from_json_value(&parsed);
        assert_eq!(restored, cfg);
    }
}
