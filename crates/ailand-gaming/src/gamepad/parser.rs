//! Pure Rust parsers and rumble builders for Sony DualSense / DualShock 4 HID reports.

const SONY_STICK_THRESHOLD: i16 = 64;

/// Unified controller input snapshot produced by XInput or Sony HID backends.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnifiedGamepadInput {
    pub dir: Option<u8>, // 1=L, 2=R, 3=U, 4=D
    pub confirm: bool,
    pub back: bool,
    pub tab_prev: bool,
    pub tab_next: bool,
    pub combo_held: bool,
    pub rstick_x: f32,
}

fn hat_to_dir(hat: u8) -> Option<u8> {
    match hat {
        0 | 1 | 7 => Some(3), // Up
        2 => Some(2),         // Right
        3..=5 => Some(4), // Down
        6 => Some(1),         // Left
        _ => None,
    }
}

fn norm_byte_axis(raw: u8, deadzone: f32) -> f32 {
    let n = ((raw as f32 - 128.0) / 127.0).clamp(-1.0, 1.0);
    if n.abs() < deadzone { 0.0 } else { n }
}

fn decode_sony_common(
    lx: u8,
    ly: u8,
    rx: u8,
    b0: u8,
    b1: u8,
    b2: u8,
) -> UnifiedGamepadInput {
    let mut dir = hat_to_dir(b0 & 0x0F);
    if dir.is_none() {
        let dx = lx as i16 - 128;
        let dy = ly as i16 - 128;
        if dy.abs() >= SONY_STICK_THRESHOLD && dy.abs() >= dx.abs() {
            dir = Some(if dy < 0 { 3 } else { 4 });
        } else if dx.abs() >= SONY_STICK_THRESHOLD {
            dir = Some(if dx > 0 { 2 } else { 1 });
        }
    }
    let create_options = (b1 & 0x10) != 0 && (b1 & 0x20) != 0;
    let ps_button = (b2 & 0x01) != 0;
    UnifiedGamepadInput {
        dir,
        confirm: (b0 & 0x20) != 0,  // Cross
        back: (b0 & 0x40) != 0,     // Circle
        tab_prev: (b1 & 0x01) != 0, // L1
        tab_next: (b1 & 0x02) != 0, // R1
        combo_held: create_options || ps_button,
        rstick_x: norm_byte_axis(rx, 0.25),
    }
}

/// Parses DualSense HID input reports (USB `0x01` 54B+ or Bluetooth `0x31` 55B+).
pub fn parse_dualsense_report(report: &[u8], is_bt: bool) -> Option<UnifiedGamepadInput> {
    let id = *report.first()?;
    if id == 0x31 && report.len() >= 12 {
        Some(decode_sony_common(report[2], report[3], report[4], report[9], report[10], report[11]))
    } else if id == 0x01 && !is_bt && report.len() >= 11 {
        Some(decode_sony_common(report[1], report[2], report[3], report[8], report[9], report[10]))
    } else if id == 0x01 && is_bt && report.len() >= 8 {
        Some(decode_sony_common(report[1], report[2], report[3], report[5], report[6], report[7]))
    } else {
        None
    }
}

/// Parses DualShock 4 HID input reports (USB `0x01` 31B+ or Bluetooth `0x11` 33B+).
pub fn parse_dualshock4_report(report: &[u8], _is_bt: bool) -> Option<UnifiedGamepadInput> {
    let id = *report.first()?;
    if id == 0x11 && report.len() >= 10 {
        Some(decode_sony_common(report[3], report[4], report[5], report[7], report[8], report[9]))
    } else if id == 0x01 && report.len() >= 8 {
        Some(decode_sony_common(report[1], report[2], report[3], report[5], report[6], report[7]))
    } else {
        None
    }
}

/// Standard IEEE 802.3 CRC-32 seeded with a single HID Bluetooth prefix byte (e.g. `0xA2`).
pub fn crc32_with_prefix(prefix: u8, data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in std::iter::once(prefix).chain(data.iter().copied()) {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Builds a DualSense rumble output report (48B USB `0x02` or 78B BT `0x31` + CRC32).
pub fn build_dualsense_rumble_report(left: f32, right: f32, is_bt: bool) -> Vec<u8> {
    let l = (left.clamp(0.0, 1.0) * 255.0).round() as u8;
    let r = (right.clamp(0.0, 1.0) * 255.0).round() as u8;
    if is_bt {
        let mut buf = vec![0u8; 78];
        buf[0] = 0x31;
        buf[1] = 0x02;
        buf[2] = 0x03;
        buf[4] = r;
        buf[5] = l;
        let crc = crc32_with_prefix(0xA2, &buf[..74]);
        buf[74..78].copy_from_slice(&crc.to_le_bytes());
        buf
    } else {
        let mut buf = vec![0u8; 48];
        buf[0] = 0x02;
        buf[1] = 0x03;
        buf[3] = r;
        buf[4] = l;
        buf
    }
}

/// Builds a DualShock 4 rumble output report (32B USB `0x05` or 78B BT `0x11` + CRC32).
pub fn build_dualshock4_rumble_report(left: f32, right: f32, is_bt: bool) -> Vec<u8> {
    let l = (left.clamp(0.0, 1.0) * 255.0).round() as u8;
    let r = (right.clamp(0.0, 1.0) * 255.0).round() as u8;
    if is_bt {
        let mut buf = vec![0u8; 78];
        buf[0] = 0x11;
        buf[1] = 0xC0;
        buf[3] = 0x01;
        buf[6] = r;
        buf[7] = l;
        let crc = crc32_with_prefix(0xA2, &buf[..74]);
        buf[74..78].copy_from_slice(&crc.to_le_bytes());
        buf
    } else {
        let mut buf = vec![0u8; 32];
        buf[0] = 0x05;
        buf[1] = 0x01;
        buf[4] = r;
        buf[5] = l;
        buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dualsense_usb_and_builds_bt_rumble_crc() {
        let mut rep = [0u8; 54];
        rep[0] = 0x01;
        rep[1] = 128;
        rep[2] = 128;
        rep[3] = 240; // right stick pushed right
        rep[8] = 0x22; // Cross + Hat Right
        rep[9] = 0x02; // R1
        let parsed = parse_dualsense_report(&rep, false).expect("parse ds usb");
        assert_eq!(parsed.dir, Some(2));
        assert!(parsed.confirm);
        assert!(parsed.tab_next);
        assert!(parsed.rstick_x > 0.5);

        let bt = build_dualsense_rumble_report(0.5, 1.0, true);
        assert_eq!(bt.len(), 78);
        assert_eq!(bt[0], 0x31);
        assert_eq!(bt[4], 255);
        let expected = crc32_with_prefix(0xA2, &bt[..74]);
        assert_eq!(&bt[74..78], &expected.to_le_bytes());
    }
}
