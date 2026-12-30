//! OLED monitor detection heuristic from EDID friendly name / hardware ID.

use super::list_displays;

const OLED_MARKERS: &[&str] = &[
    "oled",
    "qd-oled",
    "woled",
    "amoled",
    "lg tv",
    "s90c",
    "s90d",
    "s95b",
    "s95c",
    "s95d",
    "aw3423",
    "aw3225",
    "aw2725",
    "fo32u2",
    "pg32ucdm",
    "pg27aqdm",
    "mpg 321urx",
    "mag 271qpx",
    "g80sd",
];

const SHORT_LG_OLED_TOKENS: &[&str] = &["c1", "c2", "c3", "c4", "g2", "g3", "g4"];

/// Returns `true` if any active display name matches known OLED panels.
pub fn is_oled_display_detected() -> bool {
    list_displays().iter().any(|d| is_oled_name(&d.name, &d.hw_id))
}

pub fn is_oled_name(friendly: &str, hw_id: &str) -> bool {
    let f = friendly.to_ascii_lowercase();
    let h = hw_id.to_ascii_lowercase();
    if OLED_MARKERS.iter().any(|m| f.contains(m)) {
        return true;
    }
    let is_lg = f.contains("lg") || h.starts_with("gsm");
    if is_lg {
        return f
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| SHORT_LG_OLED_TOKENS.contains(&tok));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_oled_monitors_without_hex_false_positives() {
        assert!(is_oled_name("LG TV SSCR2 OLED C3", "GSM5C01"));
        assert!(is_oled_name("LG C3", "GSM5C01"));
        assert!(is_oled_name("ASUS ROG PG32UCDM", "AUS32A1"));
        assert!(is_oled_name("Alienware AW3423DWF", "DELA203"));
        assert!(!is_oled_name("Dell U2723QE", "DEL4C20"));
        assert!(!is_oled_name("AOC 24G2", "AOC24G2"));
        assert!(!is_oled_name("Dell C2422HE", "DELC242"));
        assert!(!is_oled_name("Lenovo G27q-20", "LEN66C3"));
    }
}
