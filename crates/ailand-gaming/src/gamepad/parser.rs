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
    pub guide_pressed: bool,
    pub rstick_x: f32,
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
}

impl UnifiedGamepadInput {
    /// Merges two simultaneous controller snapshots, preferring active directions/axes and OR-ing buttons.
    pub fn merge(self, other: Self) -> Self {
        let rstick_x = if other.rstick_x.abs() > self.rstick_x.abs() {
            other.rstick_x
        } else {
            self.rstick_x
        };
        let (battery_percent, battery_charging) = if self.battery_percent.is_some() {
            (self.battery_percent, self.battery_charging)
        } else {
            (other.battery_percent, other.battery_charging)
        };
        Self {
            dir: self.dir.or(other.dir),
            confirm: self.confirm || other.confirm,
            back: self.back || other.back,
            tab_prev: self.tab_prev || other.tab_prev,
            tab_next: self.tab_next || other.tab_next,
            combo_held: self.combo_held || other.combo_held,
            guide_pressed: self.guide_pressed || other.guide_pressed,
            rstick_x,
            battery_percent,
            battery_charging,
        }
    }
}

/// Detects HID Consumer Control `AC Home` (`0x0223` little-endian) inside short RawInput frames.
pub fn is_raw_consumer_home_report(raw: &[u8]) -> bool {
    if raw.is_empty() || raw.len() > 12 {
        return false;
    }
    raw.windows(2).any(|w| w[0] == 0x23 && w[1] == 0x02)
}

fn hat_to_dir(hat: u8) -> Option<u8> {
    match hat {
        0 | 1 | 7 => Some(3), // Up
        2 => Some(2),         // Right
        3..=5 => Some(4),     // Down
        6 => Some(1),         // Left
        _ => None,
    }
}

fn norm_byte_axis(raw: u8, deadzone: f32) -> f32 {
    let n = ((raw as f32 - 128.0) / 127.0).clamp(-1.0, 1.0);
    if n.abs() < deadzone { 0.0 } else { n }
}

/// Decodes DualSense battery byte (USB byte 53 / BT `0x31` byte 54).
pub fn decode_dualsense_battery(bat_byte: u8) -> (u8, bool) {
    let level_raw = bat_byte & 0x0F;
    let status = (bat_byte >> 4) & 0x0F;
    let charging = status == 0x01;
    let percent = if status == 0x02 {
        100
    } else {
        (level_raw.saturating_mul(10)).min(100)
    };
    (percent, charging)
}

/// Decodes DualShock 4 battery byte (USB byte 30 / BT `0x11` byte 32).
pub fn decode_dualshock4_battery(bat_byte: u8) -> (u8, bool) {
    let level_raw = bat_byte & 0x0F;
    let cable = (bat_byte & 0x10) != 0;
    let charging = cable && level_raw < 10;
    let percent = if level_raw >= 10 {
        100
    } else {
        (level_raw.saturating_mul(10)).min(100)
    };
    (percent, charging)
}

#[allow(clippy::too_many_arguments)]
fn decode_sony_common(
    lx: u8,
    ly: u8,
    rx: u8,
    b0: u8,
    b1: u8,
    b2: u8,
    battery_percent: Option<u8>,
    battery_charging: bool,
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
        combo_held: create_options,
        guide_pressed: ps_button,
        rstick_x: norm_byte_axis(rx, 0.25),
        battery_percent,
        battery_charging,
    }
}

/// Parses DualSense HID input reports (USB `0x01` 54B+ or Bluetooth `0x31` 55B+).
pub fn parse_dualsense_report(report: &[u8], is_bt: bool) -> Option<UnifiedGamepadInput> {
    let id = *report.first()?;
    if id == 0x31 && report.len() >= 12 {
        let (pct, chg) = if report.len() >= 55 {
            let (p, c) = decode_dualsense_battery(report[54]);
            (Some(p), c)
        } else {
            (None, false)
        };
        Some(decode_sony_common(
            report[2], report[3], report[4], report[9], report[10], report[11], pct, chg,
        ))
    } else if id == 0x01 && !is_bt && report.len() >= 11 {
        let (pct, chg) = if report.len() >= 54 {
            let (p, c) = decode_dualsense_battery(report[53]);
            (Some(p), c)
        } else {
            (None, false)
        };
        Some(decode_sony_common(
            report[1], report[2], report[3], report[8], report[9], report[10], pct, chg,
        ))
    } else if id == 0x01 && is_bt && report.len() >= 8 {
        Some(decode_sony_common(
            report[1], report[2], report[3], report[5], report[6], report[7], None, false,
        ))
    } else {
        None
    }
}

/// Parses DualShock 4 HID input reports (USB `0x01` 31B+ or Bluetooth `0x11` 33B+).
pub fn parse_dualshock4_report(report: &[u8], is_bt: bool) -> Option<UnifiedGamepadInput> {
    let id = *report.first()?;
    if id == 0x11 && report.len() >= 10 {
        let (pct, chg) = if report.len() >= 33 {
            let (p, c) = decode_dualshock4_battery(report[32]);
            (Some(p), c)
        } else {
            (None, false)
        };
        Some(decode_sony_common(
            report[3], report[4], report[5], report[7], report[8], report[9], pct, chg,
        ))
    } else if id == 0x01 && !is_bt && report.len() >= 8 {
        let (pct, chg) = if report.len() >= 31 {
            let (p, c) = decode_dualshock4_battery(report[30]);
            (Some(p), c)
        } else {
            (None, false)
        };
        Some(decode_sony_common(
            report[1], report[2], report[3], report[5], report[6], report[7], pct, chg,
        ))
    } else if id == 0x01 && is_bt && report.len() >= 8 {
        Some(decode_sony_common(
            report[1], report[2], report[3], report[5], report[6], report[7], None, false,
        ))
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
    fn parses_dualsense_usb_battery_guide_and_bt_rumble_crc() {
        let mut rep = [0u8; 54];
        rep[0] = 0x01;
        rep[1] = 128;
        rep[2] = 128;
        rep[3] = 240; // right stick pushed right
        rep[8] = 0x22; // Cross + Hat Right
        rep[9] = 0x02; // R1
        rep[10] = 0x01; // PS button
        rep[53] = 0x18; // charging, 80%
        let parsed = parse_dualsense_report(&rep, false).expect("parse ds usb");
        assert_eq!(parsed.dir, Some(2));
        assert!(parsed.confirm);
        assert!(parsed.tab_next);
        assert!(parsed.guide_pressed);
        assert!(!parsed.combo_held);
        assert!(parsed.rstick_x > 0.5);
        assert_eq!(parsed.battery_percent, Some(80));
        assert!(parsed.battery_charging);

        let bt = build_dualsense_rumble_report(0.5, 1.0, true);
        assert_eq!(bt.len(), 78);
        assert_eq!(bt[0], 0x31);
        assert_eq!(bt[4], 255);
        let expected = crc32_with_prefix(0xA2, &bt[..74]);
        assert_eq!(&bt[74..78], &expected.to_le_bytes());
    }

    #[test]
    fn parses_ds4_bt_battery_and_consumer_home() {
        let mut rep = [0u8; 33];
        rep[0] = 0x11;
        rep[7] = 0x08; // neutral hat
        rep[32] = 0x07; // discharging 70%
        let parsed = parse_dualshock4_report(&rep, true).expect("parse ds4 bt");
        assert_eq!(parsed.battery_percent, Some(70));
        assert!(!parsed.battery_charging);

        assert!(is_raw_consumer_home_report(&[0x01, 0x23, 0x02]));
        assert!(!is_raw_consumer_home_report(&[0x01, 0x24, 0x02]));
        assert!(!is_raw_consumer_home_report(&[]));
        assert!(!is_raw_consumer_home_report(&[0x23; 13]));
    }

    #[test]
    fn merges_simultaneous_controllers_without_shadowing() {
        let idle_xinput = UnifiedGamepadInput::default();
        let active_sony = UnifiedGamepadInput {
            dir: Some(2),
            guide_pressed: true,
            battery_percent: Some(90),
            ..Default::default()
        };
        let merged = idle_xinput.merge(active_sony);
        assert_eq!(merged.dir, Some(2));
        assert!(merged.guide_pressed);
        assert_eq!(merged.battery_percent, Some(90));
    }
}
