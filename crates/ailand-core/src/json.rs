//! Zero-dependency RFC-8259 JSON parser and string escaper.

const MAX_DEPTH: usize = 32;

/// Compact JSON value representation used for Open-Meteo, IP lookup, and SQLite cache.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        let n = self.as_f64()?;
        if n.fract() != 0.0 || n < (i64::MIN as f64) || n >= 9_223_372_036_854_775_808.0 {
            return None;
        }
        Some(n as i64)
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

/// Parses an RFC-8259 JSON document into a `JsonValue`.
pub fn parse_json(input: &str) -> Option<JsonValue> {
    let mut parser = Parser {
        input,
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    Some(val)
}

/// Escapes a Rust string for safe inclusion inside JSON double quotes.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self, depth: usize) -> Option<JsonValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.expect_bytes(b"true").then_some(JsonValue::Bool(true)),
            b'f' => self.expect_bytes(b"false").then_some(JsonValue::Bool(false)),
            b'n' => self.expect_bytes(b"null").then_some(JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            _ => None,
        }
    }

    fn expect_bytes(&mut self, lit: &[u8]) -> bool {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<JsonValue> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return None;
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(JsonValue::Object(entries));
                }
                _ => return None,
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Option<JsonValue> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value(depth)?;
            items.push(val);
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(JsonValue::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        let mut run_start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                if self.pos > run_start {
                    out.push_str(&self.input[run_start..self.pos]);
                }
                self.pos += 1;
                return Some(out);
            }
            if b == b'\\' {
                if self.pos > run_start {
                    out.push_str(&self.input[run_start..self.pos]);
                }
                self.pos += 1;
                let esc = *self.bytes.get(self.pos)?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            // UTF-16 high surrogate: consume following \uXXXX only if it is a low surrogate.
                            let saved = self.pos;
                            let mut combined_char = None;
                            if self.bytes[self.pos..].starts_with(b"\\u") {
                                self.pos += 2;
                                if let Some(low) = self.parse_hex4() {
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let combined = 0x10000
                                            + (((code - 0xD800) as u32) << 10)
                                            + ((low - 0xDC00) as u32);
                                        combined_char = char::from_u32(combined);
                                    }
                                }
                            }
                            if let Some(ch) = combined_char {
                                out.push(ch);
                            } else {
                                self.pos = saved;
                                out.push('\u{FFFD}');
                            }
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            out.push('\u{FFFD}');
                        } else if let Some(ch) = char::from_u32(code as u32) {
                            out.push(ch);
                        }
                    }
                    _ => return None,
                }
                run_start = self.pos;
            } else if b < 0x20 {
                return None;
            } else {
                // Multi-byte UTF-8 runs are already guaranteed valid by `&str`.
                self.pos += 1;
            }
        }
        None
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.bytes.get(self.pos..self.pos + 4)?;
        let s = std::str::from_utf8(slice).ok()?;
        let val = u16::from_str_radix(s, 16).ok()?;
        self.pos += 4;
        Some(val)
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek()? {
            b'0' => self.pos += 1,
            b'1'..=b'9' => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let n = s.parse::<f64>().ok()?;
        n.is_finite().then_some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_utf16_surrogates_and_long_utf8_strings() {
        let valid = parse_json(r#""\uD83D\uDE00""#).unwrap();
        assert_eq!(valid.as_str(), Some("😀"));

        let broken_then_ascii = parse_json(r#""\uD800\u0041""#).unwrap();
        assert_eq!(broken_then_ascii.as_str(), Some("\u{FFFD}A"));

        let lone_high = parse_json(r#""\uD800""#).unwrap();
        assert_eq!(lone_high.as_str(), Some("\u{FFFD}"));

        let lone_low = parse_json(r#""\uDC00x""#).unwrap();
        assert_eq!(lone_low.as_str(), Some("\u{FFFD}x"));

        let long_utf8 = "café日本語".repeat(2000);
        let json = format!("\"{long_utf8}\"");
        assert_eq!(parse_json(&json).unwrap().as_str(), Some(long_utf8.as_str()));
    }

    #[test]
    fn as_i64_rejects_non_integers_and_out_of_range_floats() {
        assert_eq!(parse_json("42").unwrap().as_i64(), Some(42));
        assert_eq!(parse_json("-9007199254740992").unwrap().as_i64(), Some(-9_007_199_254_740_992));
        assert_eq!(parse_json("0").unwrap().as_i64(), Some(0));
        assert_eq!(parse_json("1.5").unwrap().as_i64(), None);
        assert_eq!(parse_json("1e30").unwrap().as_i64(), None);
        assert_eq!(parse_json("-1e30").unwrap().as_i64(), None);
        assert_eq!(parse_json("9223372036854775808.0").unwrap().as_i64(), None);
        assert_eq!(parse_json("123 trailing"), None);
    }

    #[test]
    fn escapes_nested_structures_and_invalid_numbers() {
        let raw = r#"{"msg":"a\"b\\c\nd\te\u0041","arr":[1,-2.5,1e2,{"ok":true,"n":null}]}"#;
        let v = parse_json(raw).expect("parse nested");
        let msg = v.get("msg").and_then(JsonValue::as_str).unwrap();
        assert_eq!(msg, "a\"b\\c\nd\teA");
        let escaped = json_escape(msg);
        let round = parse_json(&format!("\"{escaped}\"")).expect("round-trip");
        assert_eq!(round.as_str(), Some(msg));

        assert_eq!(v.get("arr").and_then(JsonValue::as_array).map(|a| a.len()), Some(4));
        assert_eq!(parse_json("01"), None);
        assert_eq!(parse_json("1."), None);
        assert_eq!(parse_json("1e+"), None);
        assert_eq!(parse_json(r#""bad\xescape""#), None);
        assert_eq!(parse_json("{\"a\":1,}"), None);
    }

    #[test]
    fn rejects_excessive_nesting_depth() {
        let deep = "[".repeat(MAX_DEPTH + 2) + &"]".repeat(MAX_DEPTH + 2);
        assert_eq!(parse_json(&deep), None);
    }
}
