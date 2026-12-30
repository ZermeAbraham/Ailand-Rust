//! OLED monitor detection heuristic from EDID friendly name / hardware ID.

use super::list_displays;

const OLED_MARKERS: &[&str] = &[
    "oled",
    "qd-oled",
    "woled",
    "amoled",
    "lg tv",
    "s95",
    "s90",
    "c1",
    "c2",
    "c3",
    "c4",
    "g2",
    "g3",
    "g4",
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

/// Returns `true` if any active display name or hardware ID matches known OLED panels.
pub fn is_oled_display_detected() -> bool {
    list_displays().iter().any(|d| is_oled_name(&d.name, &d.hw_id))
}

pub fn is_oled_name(friendly: &str, hw_id: &str) -> bool {
    let f = friendly.to_ascii_lowercase();
    let h = hw_id.to_ascii_lowercase();
    OLED_MARKERS.iter().any(|m| f.contains(m) || h.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_oled_monitors() {
        assert!(is_oled_name("LG TV SSCR2 OLED C3", "GSM5C01"));
        assert!(is_oled_name("ASUS ROG PG32UCDM", "AUS32A1"));
        assert!(is_oled_name("Alienware AW3423DWF", "DELA203"));
        assert!(!is_oled_name("Dell U2723QE", "DEL42B0"));
    }
}
