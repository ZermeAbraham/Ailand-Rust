//! Formatting helpers for Smart Pill: RGB->HSL conversion, JSON pretty-printing,
//! Base64URL decoding, and O(1) civil Unix timestamp formatting.

use crate::base64;
use crate::json::{json_escape, JsonValue};

pub(super) fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let l = (max + min) * 0.5;
    if delta < 0.0001 {
        return (0, 0, (l * 100.0).round() as i32);
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(0.0001);
    let h = if (max - rf).abs() < 0.0001 {
        ((gf - bf) / delta).rem_euclid(6.0)
    } else if (max - gf).abs() < 0.0001 {
        (bf - rf) / delta + 2.0
    } else {
        (rf - gf) / delta + 4.0
    } * 60.0;
    (h.round() as i32, (s * 100.0).round() as i32, (l * 100.0).round() as i32)
}

pub(super) fn decode_b64url(input: &str) -> Option<Vec<u8>> {
    let mut std_b64 = String::with_capacity(input.len() + 4);
    for ch in input.chars() {
        match ch {
            '-' => std_b64.push('+'),
            '_' => std_b64.push('/'),
            _ => std_b64.push(ch),
        }
    }
    while !std_b64.len().is_multiple_of(4) {
        std_b64.push('=');
    }
    base64::decode(&std_b64)
}

pub(super) fn pretty_print_json(val: &JsonValue, depth: usize) -> String {
    let mut out = String::new();
    write_pretty_json(val, depth, &mut out);
    out
}

fn write_pretty_json(val: &JsonValue, depth: usize, out: &mut String) {
    match val {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                out.push_str(&format!("{:.0}", n));
            } else {
                out.push_str(&n.to_string());
            }
        }
        JsonValue::String(s) => {
            out.push('"');
            out.push_str(&json_escape(s));
            out.push('"');
        }
        JsonValue::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                push_indent(out, depth + 1);
                write_pretty_json(item, depth + 1, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, depth);
            out.push(']');
        }
        JsonValue::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (i, (k, v)) in map.iter().enumerate() {
                push_indent(out, depth + 1);
                out.push('"');
                out.push_str(&json_escape(k));
                out.push_str("\": ");
                write_pretty_json(v, depth + 1, out);
                if i + 1 < map.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, depth);
            out.push('}');
        }
    }
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth.min(12) {
        out.push_str("  ");
    }
}

/// Exact O(1) Unix-seconds to `YYYY-MM-DD HH:MM:SS` conversion (Howard Hinnant's civil algorithm).
pub fn format_unix_iso(unix_sec: i64) -> String {
    let days = unix_sec.div_euclid(86_400);
    let sod = unix_sec.rem_euclid(86_400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
}
