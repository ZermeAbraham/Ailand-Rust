//! Hotkey virtual-key names and Windows-reserved shortcut validation.

use super::HotkeyBinding;

pub const HK_MOD_ALT: u32 = 0x0001;
pub const HK_MOD_CONTROL: u32 = 0x0002;
pub const HK_MOD_SHIFT: u32 = 0x0004;
pub const HK_MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyValidation {
    Valid,
    ReservedByWindows(&'static str),
    Conflict(&'static str),
    NeedsModifier,
    UnsupportedKey,
}

impl HotkeyValidation {
    pub fn error_message(self) -> Option<String> {
        match self {
            HotkeyValidation::Valid => None,
            HotkeyValidation::ReservedByWindows(r) => Some(format!("Reservado por Windows ({r})")),
            HotkeyValidation::Conflict(other) => Some(format!("Ya asignado a «{other}»")),
            HotkeyValidation::NeedsModifier => Some("Usa Ctrl, Alt o Win junto con otra tecla".into()),
            HotkeyValidation::UnsupportedKey => Some("Tecla no válida como atajo global".into()),
        }
    }
}

fn is_pure_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn is_blocked_standalone_vk(vk: u32) -> bool {
    matches!(vk, 0x08 | 0x09 | 0x0D | 0x14 | 0x1B)
}

pub fn validate_hotkey_binding(b: HotkeyBinding) -> HotkeyValidation {
    if b.is_empty() { return HotkeyValidation::Valid; }
    if !(1..=0xFE).contains(&b.vk) || (0x01..=0x06).contains(&b.vk) || is_pure_modifier_vk(b.vk) {
        return HotkeyValidation::UnsupportedKey;
    }
    let m = b.modifiers & (HK_MOD_CONTROL | HK_MOD_ALT | HK_MOD_SHIFT | HK_MOD_WIN);
    if (m & (HK_MOD_CONTROL | HK_MOD_ALT | HK_MOD_WIN)) == 0 {
        return HotkeyValidation::NeedsModifier;
    }
    let (c, a, s, w) = ((m & HK_MOD_CONTROL) != 0, (m & HK_MOD_ALT) != 0, (m & HK_MOD_SHIFT) != 0, (m & HK_MOD_WIN) != 0);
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
    if let Some(r) = reserved {
        return HotkeyValidation::ReservedByWindows(r);
    }
    if is_blocked_standalone_vk(b.vk) {
        return HotkeyValidation::UnsupportedKey;
    }
    HotkeyValidation::Valid
}

pub(super) fn vk_to_name(vk: u32) -> String {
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
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0xBA => String::from(";"),
        0xBB => String::from("="),
        0xBC => String::from(","),
        0xBD => String::from("-"),
        0xBE => String::from("."),
        0xBF => String::from("/"),
        0xC0 => String::from("`"),
        0xDB => String::from("["),
        0xDC => String::from("\\"),
        0xDD => String::from("]"),
        0xDE => String::from("'"),
        _ => format!("VK_{vk:02X}"),
    }
}

pub(super) fn name_to_vk(s: &str) -> Option<u32> {
    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(s.as_bytes()[0] as u32);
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
        ";" => Some(0xBA),
        "=" => Some(0xBB),
        "," => Some(0xBC),
        "-" => Some(0xBD),
        "." => Some(0xBE),
        "/" => Some(0xBF),
        "`" => Some(0xC0),
        "[" => Some(0xDB),
        "\\" => Some(0xDC),
        "]" => Some(0xDD),
        "'" => Some(0xDE),
        _ if s.starts_with("VK_") => {
            let val = u32::from_str_radix(&s[3..], 16).ok()?;
            (1..=0xFE).contains(&val).then_some(val)
        }
        _ if s.starts_with('F') => {
            let n = s[1..].parse::<u32>().ok()?;
            (1..=24).contains(&n).then_some(0x6F + n)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_windows_reserved_shortcuts_and_accepts_safe_ones() {
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN | HK_MOD_ALT, b'B' as u32)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_ALT, b'B' as u32)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN, b'V' as u32)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN | HK_MOD_SHIFT, b'S' as u32)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_SHIFT, b'G' as u32)), HotkeyValidation::NeedsModifier));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_WIN, 0x09)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_ALT, 0x09)), HotkeyValidation::ReservedByWindows(_)));
        assert!(matches!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_SHIFT, 0x1B)), HotkeyValidation::ReservedByWindows(_)));
        assert_eq!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_ALT, 0x300)), HotkeyValidation::UnsupportedKey);
        assert_eq!(validate_hotkey_binding(HotkeyBinding::new(HK_MOD_CONTROL | HK_MOD_ALT, b'G' as u32)), HotkeyValidation::Valid);
        for vk in [0xBAu32, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0x90] {
            let name = vk_to_name(vk);
            assert_eq!(name_to_vk(&name), Some(vk), "OEM round-trip failed for {vk:#x} -> {name}");
        }
    }
}
