//! Instant offline converter & safe arithmetic evaluator (units, currencies, %, math).
//! Zero external crates, zero network at idle.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickCalcResult {
    pub headline: String,
    pub detail: String,
    pub copy_value: String,
}

const CURRENCY_USD_RATES: &[(&str, &str, f64)] = &[
    ("usd", "USD", 1.0),
    ("mxn", "MXN", 20.15),
    ("eur", "EUR", 0.92),
    ("gbp", "GBP", 0.79),
    ("cad", "CAD", 1.39),
    ("jpy", "JPY", 151.0),
    ("brl", "BRL", 5.80),
    ("cop", "COP", 4380.0),
    ("ars", "ARS", 1005.0),
    ("clp", "CLP", 970.0),
    ("pen", "PEN", 3.77),
    ("chf", "CHF", 0.88),
    ("cny", "CNY", 7.24),
    ("btc", "BTC", 0.0000105),
];

fn resolve_currency(tok: &str) -> Option<(&'static str, f64)> {
    let low = tok.trim().to_ascii_lowercase();
    let key = match low.as_str() {
        "$" | "dolar" | "dolares" | "dólar" | "dólares" => "usd",
        "peso" | "pesos" => "mxn",
        "€" | "euro" | "euros" => "eur",
        "£" | "libra" | "libras" => "gbp",
        "yen" | "yenes" => "jpy",
        "sol" | "soles" => "pen",
        other => other,
    };
    CURRENCY_USD_RATES
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, code, rate)| (*code, *rate))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnitGroup {
    Len,
    Mass,
    Data,
    Speed,
}

fn resolve_linear_unit(tok: &str) -> Option<(UnitGroup, &'static str, f64)> {
    match tok.trim().to_ascii_lowercase().as_str() {
        // Length (base: meters)
        "m" | "metro" | "metros" => Some((UnitGroup::Len, "m", 1.0)),
        "km" => Some((UnitGroup::Len, "km", 1000.0)),
        "cm" => Some((UnitGroup::Len, "cm", 0.01)),
        "mm" => Some((UnitGroup::Len, "mm", 0.001)),
        "mi" | "milla" | "millas" => Some((UnitGroup::Len, "mi", 1609.344)),
        "ft" | "pie" | "pies" => Some((UnitGroup::Len, "ft", 0.3048)),
        "in" | "pulg" | "pulgada" | "pulgadas" => Some((UnitGroup::Len, "in", 0.0254)),
        // Mass (base: kg)
        "kg" => Some((UnitGroup::Mass, "kg", 1.0)),
        "g" | "gr" => Some((UnitGroup::Mass, "g", 0.001)),
        "lb" | "lbs" | "libra" | "libras" => Some((UnitGroup::Mass, "lb", 0.45359237)),
        "oz" | "onza" | "onzas" => Some((UnitGroup::Mass, "oz", 0.028349523)),
        // Data (base: bytes, binary-friendly 1024)
        "b" | "byte" | "bytes" => Some((UnitGroup::Data, "B", 1.0)),
        "kb" => Some((UnitGroup::Data, "KB", 1024.0)),
        "mb" => Some((UnitGroup::Data, "MB", 1024.0 * 1024.0)),
        "gb" => Some((UnitGroup::Data, "GB", 1024.0 * 1024.0 * 1024.0)),
        "tb" => Some((UnitGroup::Data, "TB", 1024.0 * 1024.0 * 1024.0 * 1024.0)),
        // Speed (base: m/s)
        "m/s" | "ms" => Some((UnitGroup::Speed, "m/s", 1.0)),
        "km/h" | "kmh" | "kph" => Some((UnitGroup::Speed, "km/h", 1.0 / 3.6)),
        "mph" => Some((UnitGroup::Speed, "mph", 0.44704)),
        _ => None,
    }
}

fn resolve_temp(tok: &str) -> Option<&'static str> {
    match tok.trim().to_ascii_lowercase().as_str() {
        "c" | "°c" | "celsius" => Some("°C"),
        "f" | "°f" | "fahrenheit" => Some("°F"),
        "k" | "kelvin" => Some("K"),
        _ => None,
    }
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "NaN".into();
    }
    let abs = v.abs();
    if abs > 0.0 && abs < 0.001 {
        format!("{v:.6}")
    } else if (v - v.round()).abs() < 1e-9 && abs < 1e12 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn parse_percent_of(q: &str) -> Option<QuickCalcResult> {
    let low = q.to_ascii_lowercase();
    let (pct_s, rest) = low.split_once("% de ").or_else(|| low.split_once("% of "))?;
    let pct: f64 = pct_s.trim().replace(',', ".").parse().ok()?;
    let base: f64 = rest.trim().replace(',', ".").parse().ok()?;
    let out = base * (pct / 100.0);
    let formatted = fmt_num(out);
    Some(QuickCalcResult {
        headline: formatted.clone(),
        detail: format!("{}% de {}", fmt_num(pct), fmt_num(base)),
        copy_value: formatted,
    })
}

fn parse_conversion(q: &str) -> Option<QuickCalcResult> {
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let (val_s, from_tok, to_tok) = match tokens.as_slice() {
        [a, f, sep, t] if matches!(sep.to_ascii_lowercase().as_str(), "a" | "en" | "to" | "in" | "->") => {
            (*a, *f, *t)
        }
        [af, sep, t] if matches!(sep.to_ascii_lowercase().as_str(), "a" | "en" | "to" | "in" | "->") => {
            let split = af.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',' && c != '-')?;
            (&af[..split], &af[split..], *t)
        }
        _ => return None,
    };
    let val: f64 = val_s.replace(',', ".").parse().ok()?;

    // Temperature
    if let (Some(u1), Some(u2)) = (resolve_temp(from_tok), resolve_temp(to_tok)) {
        let c = match u1 {
            "°C" => val,
            "°F" => (val - 32.0) * 5.0 / 9.0,
            _ => val - 273.15,
        };
        let out = match u2 {
            "°C" => c,
            "°F" => c * 9.0 / 5.0 + 32.0,
            _ => c + 273.15,
        };
        let s = fmt_num(out);
        return Some(QuickCalcResult {
            headline: format!("{s} {u2}"),
            detail: format!("{} {u1} → {u2}", fmt_num(val)),
            copy_value: s,
        });
    }

    // Linear units
    if let (Some((g1, l1, f1)), Some((g2, l2, f2))) =
        (resolve_linear_unit(from_tok), resolve_linear_unit(to_tok))
    {
        if g1 == g2 {
            let out = val * f1 / f2;
            let s = fmt_num(out);
            return Some(QuickCalcResult {
                headline: format!("{s} {l2}"),
                detail: format!("{} {l1} → {l2}", fmt_num(val)),
                copy_value: s,
            });
        }
    }

    // Currencies (reference rates)
    if let (Some((c1, r1)), Some((c2, r2))) =
        (resolve_currency(from_tok), resolve_currency(to_tok))
    {
        let out = (val / r1) * r2;
        let s = if c2 == "BTC" {
            format!("{out:.6}")
        } else {
            format!("{out:.2}")
        };
        return Some(QuickCalcResult {
            headline: format!("{s} {c2}"),
            detail: format!("{} {c1} → {c2} (tasa ref.)", fmt_num(val)),
            copy_value: s,
        });
    }
    None
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.s.get(self.i).copied()
    }
    fn parse_expr(&mut self) -> Option<f64> {
        let mut v = self.parse_term()?;
        while let Some(op) = self.peek() {
            if op == b'+' || op == b'-' {
                self.i += 1;
                let r = self.parse_term()?;
                v = if op == b'+' { v + r } else { v - r };
            } else {
                break;
            }
        }
        Some(v)
    }
    fn parse_term(&mut self) -> Option<f64> {
        let mut v = self.parse_power()?;
        while let Some(op) = self.peek() {
            if op == b'*' || op == b'/' {
                self.i += 1;
                let r = self.parse_power()?;
                v = if op == b'*' {
                    v * r
                } else if r.abs() < f64::EPSILON {
                    return None;
                } else {
                    v / r
                };
            } else {
                break;
            }
        }
        Some(v)
    }
    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            let exp = self.parse_power()?;
            return Some(base.powf(exp));
        }
        Some(base)
    }
    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'+' => {
                self.i += 1;
                self.parse_unary()
            }
            b'-' => {
                self.i += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }
    fn parse_primary(&mut self) -> Option<f64> {
        let ch = self.peek()?;
        if ch == b'(' {
            self.i += 1;
            let v = self.parse_expr()?;
            if self.peek()? == b')' {
                self.i += 1;
                return Some(v);
            }
            return None;
        }
        if ch.is_ascii_alphabetic() {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i].is_ascii_alphabetic() {
                self.i += 1;
            }
            let ident = std::str::from_utf8(&self.s[start..self.i])
                .ok()?
                .to_ascii_lowercase();
            if ident == "pi" {
                return Some(std::f64::consts::PI);
            }
            if ident == "sqrt" && self.peek() == Some(b'(') {
                self.i += 1;
                let inner = self.parse_expr()?;
                if self.peek()? == b')' && inner >= 0.0 {
                    self.i += 1;
                    return Some(inner.sqrt());
                }
            }
            return None;
        }
        let start = self.i;
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.' || self.s[self.i] == b',')
        {
            self.i += 1;
        }
        if self.i == start {
            return None;
        }
        let num_s = std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .replace(',', ".");
        num_s.parse().ok()
    }
}

fn parse_math(q: &str) -> Option<QuickCalcResult> {
    let clean = q.trim().trim_end_matches('=').trim();
    if !clean.bytes().any(|b| matches!(b, b'+' | b'-' | b'*' | b'/' | b'^'))
        && !clean.to_ascii_lowercase().starts_with("sqrt(")
    {
        return None;
    }
    let mut p = Parser {
        s: clean.as_bytes(),
        i: 0,
    };
    let val = p.parse_expr()?;
    if p.peek().is_some() || !val.is_finite() {
        return None;
    }
    let formatted = fmt_num(val);
    Some(QuickCalcResult {
        headline: format!("= {formatted}"),
        detail: clean.to_string(),
        copy_value: formatted,
    })
}

/// Evaluates a Quick Ask query locally for instant math, percentages, units, or currency.
pub fn evaluate_quick_query(raw: &str) -> Option<QuickCalcResult> {
    let q = raw.trim();
    if q.len() < 3 {
        return None;
    }
    parse_percent_of(q)
        .or_else(|| parse_conversion(q))
        .or_else(|| parse_math(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_math_percentages_units_and_currency() {
        assert_eq!(evaluate_quick_query("(2+3)*4^2").unwrap().copy_value, "80");
        assert_eq!(evaluate_quick_query("sqrt(81)").unwrap().copy_value, "9");
        assert_eq!(evaluate_quick_query("15% de 200").unwrap().copy_value, "30");
        assert_eq!(evaluate_quick_query("100 c a f").unwrap().headline, "212 °F");
        assert_eq!(evaluate_quick_query("5 km en m").unwrap().headline, "5000 m");
        assert!(evaluate_quick_query("100 usd a mxn").unwrap().headline.contains("MXN"));
        assert!(evaluate_quick_query("hola mundo").is_none());
    }
}
