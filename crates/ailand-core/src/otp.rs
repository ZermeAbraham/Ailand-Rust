//! Pure Rust OTP (2FA) extractor with contextual proximity scoring, strong-anchor receipt
//! handling, explicit-label alphanumeric support, IMAP presets, and safe diagnostics.

/// Safe metadata snapshot for Settings → Integrations → Diagnóstico OTP.
/// Never stores OTP codes or message contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtpDiagnostic {
    pub permission: String,
    pub imap_status: String,
    pub channel: String,
    pub source_app: String,
    pub allowed_source: Option<bool>,
    pub outcome: String,
    pub timestamp: String,
}

impl Default for OtpDiagnostic {
    fn default() -> Self {
        Self {
            permission: String::from("Desactivado"),
            imap_status: String::from("Desactivado"),
            channel: String::new(),
            source_app: String::from("—"),
            allowed_source: None,
            outcome: String::from("Sin eventos aún"),
            timestamp: String::new(),
        }
    }
}

/// Supported IMAP IDLE presets `(id, label, default_host, default_port)`.
pub const IMAP_PRESETS: &[(&str, &str, &str, u16)] = &[
    ("gmail", "Gmail (imap.gmail.com)", "imap.gmail.com", 993),
    ("icloud", "iCloud (imap.mail.me.com)", "imap.mail.me.com", 993),
    ("yahoo", "Yahoo (imap.mail.yahoo.com)", "imap.mail.yahoo.com", 993),
    ("custom", "Otro servidor IMAP", "", 993),
];

pub fn imap_preset_by_id(id: &str) -> (&'static str, &'static str, &'static str, u16) {
    IMAP_PRESETS
        .iter()
        .copied()
        .find(|(pid, _, _, _)| pid.eq_ignore_ascii_case(id.trim()))
        .unwrap_or(IMAP_PRESETS[0])
}

pub fn imap_preset_next(current: &str) -> (&'static str, &'static str, &'static str, u16) {
    let idx = IMAP_PRESETS
        .iter()
        .position(|(pid, _, _, _)| pid.eq_ignore_ascii_case(current.trim()))
        .unwrap_or(0);
    IMAP_PRESETS[(idx + 1) % IMAP_PRESETS.len()]
}

pub fn is_imap_provider_available(provider: &str, host: &str) -> Result<(), &'static str> {
    let p = provider.trim().to_ascii_lowercase();
    let h = host.trim().to_ascii_lowercase();
    if p == "outlook"
        || p == "hotmail"
        || h.contains("office365.com")
        || h.contains("outlook.")
        || h.contains("hotmail.")
        || h.contains("live.com")
    {
        return Err("Outlook/Hotmail requiere OAuth 2.0; usa Gmail, iCloud, Yahoo o IMAP propio.");
    }
    Ok(())
}

const OTP_ALLOWED_APPS: &[&str] = &[
    "imap_email", "chrome", "chromium", "msedge", "edge", "brave", "firefox", "floorp", "waterfox",
    "librewolf", "thorium", "yandex", "opera", "vivaldi", "arc", "zen", "outlook", "olk",
    "thunderbird", "betterbird", "yourphone", "phoneexperiencehost", "phone", "phone link",
    "link to windows", "enlace móvil", "enlace movil", "enlace", "kdeconnect", "kde connect",
    "samsungflow", "samsung flow", "unison", "pushbullet", "correo", "mail", "gmail", "yahoo",
    "zoho", "fastmail", "tutanota", "proton", "icloud", "wino", "spark", "mailspring", "emclient",
    "whatsapp", "telegram", "signal", "beeper", "messenger", "viber", "discord", "slack", "teams",
    "authenticator", "authy", "1password", "bitwarden", "ente", "2fas", "duo", "okta",
    "mensajes", "messages", "sms", "google",
];

const MAIL_BRIDGE_APPS: &[&str] = &[
    "outlook", "olk", "mail", "correo", "gmail", "chrome", "edge", "msedge", "firefox", "brave",
    "opera", "vivaldi", "arc", "yourphone", "phone", "enlace", "thunderbird", "wino", "spark",
    "proton", "icloud", "yahoo",
];

const OTP_ANCHORS: &[&str] = &[
    "otp", "2fa", "mfa", "one-time", "one time", "one-time password", "single-use", "un solo uso",
    "verificación", "verificacion", "verification", "verify", "verificar",
    "confirmación", "confirmacion", "confirmation", "confirmar", "confirm",
    "código", "codigo", "code", "passcode", "clave", "token", "autenticación", "autenticacion",
    "authentication", "nip", "pin", "two-factor", "doble factor", "dos pasos", "security code",
    "código de seguridad", "codigo de seguridad", "seguridad", "acceso", "access code",
    "código de acceso", "codigo de acceso", "clave de acceso", "validar", "validación",
    "validacion", "temporal", "temporary", "inicio de sesión", "iniciar sesión",
    "iniciar sesion", "login code", "sign-in", "sign in",
];

const OTP_STRONG_ANCHORS: &[&str] = &[
    "otp", "2fa", "mfa", "un solo uso", "one-time", "one time", "single-use",
    "código de verificación", "codigo de verificacion", "código de seguridad",
    "codigo de seguridad", "código de confirmación", "codigo de confirmacion",
    "código de acceso", "codigo de acceso", "verification code", "security code",
    "login code", "passcode", "token", "nip",
];

const OTP_BLOCK_CONTEXT: &[&str] = &[
    "transferencia realizada", "transferencia exitosa", "comprobante de transferencia",
    "compra aprobada", "cargo a tu tarjeta", "pedido confirmado", "factura electrónica",
    "invoice paid", "order confirmed", "order shipped", "payment received",
    "clave de rastreo", "estado de cuenta",
];

const TECH_ALNUM_PREFIXES: &[&str] = &[
    "HTTP", "ERR", "VER", "WIN", "RTX", "GTX", "UTF", "TLS", "CVE", "USD", "MXN", "EUR", "GBP",
    "ORD", "REF", "INV", "FAC", "FOL", "TRK", "SKU", "EXT", "TEL", "CEL", "PID", "SHA", "CRC",
    "RFC", "CURP", "ZIP", "ID", "NO", "NUM",
];

const MAX_ANCHOR_DIST: usize = 120;

fn clean_invisible(src: &str) -> String {
    src.chars()
        .filter(|&c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'))
        .map(|c| if matches!(c, '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{2007}') { ' ' } else { c })
        .collect()
}

pub fn is_allowed_otp_source(app_hint: &str) -> bool {
    let low = app_hint.trim().to_ascii_lowercase();
    if low.is_empty() { return false; }
    OTP_ALLOWED_APPS.iter().any(|k| low.contains(k))
}

pub fn is_mail_or_bridge_app(app_hint: &str) -> bool {
    let low = app_hint.trim().to_ascii_lowercase();
    MAIL_BRIDGE_APPS.iter().any(|k| low.contains(k))
}

pub fn text_has_otp_anchor(raw_text: &str) -> bool {
    let low = clean_invisible(raw_text).to_lowercase();
    OTP_ANCHORS.iter().any(|a| low.contains(a))
}

fn find_anchor_spans(low: &str, anchors: &[&str]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for a in anchors {
        let mut from = 0;
        while let Some(pos) = low[from..].find(a) {
            let abs = from + pos;
            spans.push((abs, abs + a.len()));
            from = abs + a.len();
        }
    }
    spans
}

fn min_dist_to_anchors(start: usize, end: usize, spans: &[(usize, usize)]) -> usize {
    spans.iter().map(|&(a0, a1)| {
        if end <= a0 { a0 - end } else { start.saturating_sub(a1) }
    }).min().unwrap_or(usize::MAX)
}

fn strip_google_g_code(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(7) {
        if bytes[i] == b'G'
            && bytes[i + 1] == b'-'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 2..i + 8].iter().all(|b| b.is_ascii_digit())
            && (i + 8 == bytes.len() || !bytes[i + 8].is_ascii_digit())
        {
            return std::str::from_utf8(&bytes[i + 2..i + 8]).ok().map(str::to_string);
        }
    }
    None
}

/// Lowercases ASCII and Latin-1/Spanish uppercase accented letters while preserving
/// exact 1:1 UTF-8 byte offsets (every accented pair is 2 bytes -> 2 bytes).
fn lowercase_preserving_utf8_len(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for c in src.chars() {
        let mapped = match c {
            'A'..='Z' => (c as u8 + 32) as char,
            'Á' => 'á',
            'É' => 'é',
            'Í' => 'í',
            'Ó' => 'ó',
            'Ú' => 'ú',
            'Ü' => 'ü',
            'Ñ' => 'ñ',
            'À' => 'à',
            'È' => 'è',
            'Ì' => 'ì',
            'Ò' => 'ò',
            'Ù' => 'ù',
            other => other,
        };
        out.push(mapped);
    }
    out
}

fn is_currency_or_bad_neighbor(before: &str, after: &str) -> bool {
    let bt = before.trim_end();
    if bt.ends_with(['$', '€', '£', '¥']) { return true; }
    let at = lowercase_preserving_utf8_len(after.trim_start());
    if ["mxn", "usd", "eur", "gbp", "pesos", "dólares", "dolares", "euros"].iter().any(|c| at.starts_with(c)) {
        return true;
    }
    let bl = lowercase_preserving_utf8_len(bt);
    for bad in [
        "pedido", "orden", "order", "factura", "invoice", "folio", "total", "monto", "importe",
        "terminación", "terminacion", "ending in", "zip", "c.p.", "cp", "postal", "promo", "descuento",
        "rastreo", "tracking", "teléfono", "telefono", "tel",
    ] {
        if bl.ends_with(bad) || bl.ends_with(&format!("{bad}:")) || bl.ends_with(&format!("{bad} #")) {
            return true;
        }
    }
    false
}

fn has_explicit_label(before: &str, after: &str) -> bool {
    let bt = before.trim_end().to_lowercase();
    let kw = ["código", "codigo", "code", "otp", "pin", "nip", "passcode", "clave", "token", "2fa", "mfa"];
    if (bt.ends_with(':') || bt.ends_with("es") || bt.ends_with("is") || bt.ends_with('-') || bt.ends_with('—'))
        && kw.iter().any(|k| bt.contains(k))
    {
        return true;
    }
    let al = after.trim_start().to_lowercase();
    al.starts_with("es tu código") || al.starts_with("es tu codigo") || al.starts_with("is your")
}

fn is_tech_alnum_fp(cand: &str) -> bool {
    let up = cand.to_ascii_uppercase();
    if TECH_ALNUM_PREFIXES.iter().any(|p| up.starts_with(p) && up[p.len()..].bytes().all(|b| b.is_ascii_digit())) {
        return true;
    }
    if let Some(last) = up.bytes().last() {
        if matches!(last, b'P' | b'K' | b'W' | b'V' | b'X') && up[..up.len() - 1].bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    false
}

/// Extracts an OTP code using contextual proximity scoring and returns a safe diagnostic reason.
pub fn diagnose_otp_extraction(app_hint: &str, raw_text: &str, allow_any_app: bool) -> (Option<String>, &'static str) {
    if !allow_any_app && !is_allowed_otp_source(app_hint) {
        return (None, "App fuera de la lista permitida");
    }
    let text = clean_invisible(raw_text);
    // Preserve exact 1:1 UTF-8 byte offsets while lowercasing Spanish accented uppercase letters.
    let low = lowercase_preserving_utf8_len(&text);
    let is_receipt = OTP_BLOCK_CONTEXT.iter().any(|b| low.contains(b));
    let strong_spans = find_anchor_spans(&low, OTP_STRONG_ANCHORS);
    if is_receipt && strong_spans.is_empty() {
        return (None, "Descartado (contexto compra/rastreo)");
    }
    if let Some(g) = strip_google_g_code(&text) {
        return (Some(g), "Código Google detectado");
    }
    let anchor_spans = if is_receipt { strong_spans } else { find_anchor_spans(&low, OTP_ANCHORS) };
    if anchor_spans.is_empty() {
        return (None, "Sin palabras clave de verificación");
    }

    let mut best: Option<(i32, String)> = None;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphanumeric() { i += 1; continue; }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() { i += 1; }
        let mut end = i;
        let tok = &text[start..end];

        let mut combined = String::new();
        if tok.len() == 3 && tok.bytes().all(|b| b.is_ascii_digit())
            && i + 4 <= bytes.len() && matches!(bytes[i], b' ' | b'-')
            && bytes[i + 1..i + 4].iter().all(|b| b.is_ascii_digit())
        {
            end = i + 4;
            if end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; }
            if end == bytes.len() || !bytes[end].is_ascii_alphanumeric() {
                combined.push_str(tok);
                combined.push_str(std::str::from_utf8(&bytes[i + 1..end]).unwrap_or(""));
                i = end;
            }
        } else if tok.len() == 1 && tok.as_bytes()[0].is_ascii_digit() {
            let mut merged = String::with_capacity(8);
            merged.push(tok.as_bytes()[0] as char);
            let mut cursor = i;
            while merged.len() < 8 {
                let mut sep = cursor;
                while sep < bytes.len() && matches!(bytes[sep], b' ' | b'-') { sep += 1; }
                if sep == cursor || sep >= bytes.len() || !bytes[sep].is_ascii_digit()
                    || (sep + 1 < bytes.len() && bytes[sep + 1].is_ascii_alphanumeric())
                {
                    break;
                }
                merged.push(bytes[sep] as char);
                cursor = sep + 1;
            }
            if (4..=8).contains(&merged.len()) {
                combined = merged;
                end = cursor;
                i = cursor;
            }
        }

        let cand = if !combined.is_empty() { combined.as_str() } else { tok };
        let len = cand.len();
        if !(4..=8).contains(&len) { continue; }
        let pure_digits = cand.bytes().all(|b| b.is_ascii_digit());
        let digits = cand.bytes().filter(|b| b.is_ascii_digit()).count();
        let has_upper = cand.bytes().any(|b| b.is_ascii_uppercase());
        if !pure_digits && (len < 5 || digits < 2 || !has_upper || is_tech_alnum_fp(cand)) {
            continue;
        }
        if pure_digits && len == 4 && matches!(cand, "2020" | "2021" | "2022" | "2023" | "2024" | "2025" | "2026" | "2027" | "2028" | "2029" | "2030") {
            continue;
        }
        let b_start = text.floor_char_boundary(start.saturating_sub(42));
        let a_end = text.ceil_char_boundary(text.len().min(end + 28));
        let before = &text[b_start..start];
        let after = &text[end..a_end];
        if is_currency_or_bad_neighbor(before, after) { continue; }
        let explicit = has_explicit_label(before, after);
        if !pure_digits && !explicit { continue; }
        let dist = min_dist_to_anchors(start, end, &anchor_spans);
        if dist > MAX_ANCHOR_DIST && !explicit { continue; }

        let mut score: i32 = match (pure_digits, len) {
            (true, 6) => 42,
            (true, 8) => 32,
            (true, 5 | 7) => 30,
            (true, _) => 18,
            (false, _) => 20,
        };
        if explicit { score += 45; }
        if dist <= MAX_ANCHOR_DIST {
            score += (30.0 * (1.0 - dist as f32 / MAX_ANCHOR_DIST as f32)) as i32;
        }
        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
            best = Some((score, cand.to_string()));
        }
    }

    match best {
        Some((_, code)) => (Some(code), "OTP detectado en RAM"),
        None => (None, "Sin secuencia numérica OTP válida"),
    }
}

pub fn extract_otp_code(app_hint: &str, raw_text: &str) -> Option<String> {
    diagnose_otp_extraction(app_hint, raw_text, false).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_real_otp_and_rejects_false_positives() {
        assert_eq!(extract_otp_code("chrome", "Tu código de verificación es 482910. Expira en 5 min."), Some("482910".into()));
        assert_eq!(extract_otp_code("outlook", "Use G-771234 to verify your Google account."), Some("771234".into()));
        assert_eq!(extract_otp_code("whatsapp", "Tu clave OTP: 519 204"), Some("519204".into()));
        assert_eq!(extract_otp_code("outlook", "Compra aprobada por $1250 MXN código de rastreo 998877"), None);
        assert_eq!(extract_otp_code("chrome", "Pedido confirmado #482910"), None);
    }

    #[test]
    fn scores_proximity_alnum_and_strong_receipt_anchors() {
        assert_eq!(extract_otp_code("imap_email", "Tu código de confirmación: 4 8 2 9 1 0"), Some("482910".into()));
        assert_eq!(extract_otp_code("imap_email", "Código de acceso temporal: AB49K2"), Some("AB49K2".into()));
        assert_eq!(extract_otp_code("imap_email", "Ref 2026: tu código de verificación es 741925 © 2026 Portal"), Some("741925".into()));
        assert_eq!(extract_otp_code("imap_email", "Compra aprobada. Tu código de verificación OTP es 882104"), Some("882104".into()));
        assert_eq!(extract_otp_code("imap_email", "Tu código es HTTP404"), None);
        assert!(!is_allowed_otp_source(""));
        assert_eq!(extract_otp_code("", "Tu código es 482910"), None);
    }

    #[test]
    fn handles_all_caps_spanish_otp_and_currency_reject() {
        assert_eq!(
            diagnose_otp_extraction("messages", "TU CÓDIGO DE VERIFICACIÓN ES 482910", false).0,
            Some("482910".into())
        );
        assert_eq!(
            diagnose_otp_extraction("outlook", "TU CARGO DE 123456 DÓLARES", false).0,
            None
        );
    }
}
