//! Pure Rust OTP (2FA) extractor, IMAP presets, and safe diagnostics (zero regex crate).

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
/// Outlook/Hotmail requires OAuth 2.0 and is intentionally rejected.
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
    "imap_email", "chrome", "msedge", "edge", "brave", "firefox", "outlook", "olk",
    "thunderbird", "yourphone", "phoneexperiencehost", "phone", "link to windows", "enlace",
    "correo", "mail", "gmail", "yahoo", "proton", "icloud", "wino", "spark", "whatsapp",
    "telegram", "signal", "discord", "slack", "teams", "authenticator", "authy", "1password",
    "bitwarden", "mensajes", "messages", "sms",
];

const MAIL_BRIDGE_APPS: &[&str] = &[
    "outlook", "olk", "mail", "correo", "gmail", "chrome", "edge", "msedge", "firefox", "brave",
    "yourphone", "phone", "enlace", "thunderbird", "wino", "spark", "proton", "icloud", "yahoo",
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

const OTP_BLOCK_CONTEXT: &[&str] = &[
    "transferencia realizada", "transferencia exitosa", "comprobante de transferencia",
    "compra aprobada", "cargo a tu tarjeta", "pedido confirmado", "factura electrónica",
    "invoice paid", "order confirmed", "order shipped", "payment received",
    "código postal", "codigo postal", "zip code", "promo code", "discount code",
    "clave de rastreo", "rastre", "tracking", "estado de cuenta",
];

fn clean_invisible(src: &str) -> String {
    src.chars()
        .filter(|&c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'))
        .map(|c| {
            if matches!(c, '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{2007}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

pub fn is_allowed_otp_source(app_hint: &str) -> bool {
    let low = app_hint.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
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

fn strip_google_g_code(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(7) {
        if bytes[i] == b'G'
            && bytes[i + 1] == b'-'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 2..i + 8].iter().all(|b| b.is_ascii_digit())
            && (i + 8 == bytes.len() || !bytes[i + 8].is_ascii_digit())
        {
            return std::str::from_utf8(&bytes[i + 2..i + 8])
                .ok()
                .map(|s| s.to_string());
        }
    }
    None
}

fn is_currency_neighbor(before: &str, after: &str) -> bool {
    let bt = before.trim_end();
    if bt.ends_with(['$', '€', '£', '¥']) {
        return true;
    }
    let at = after.trim_start().to_ascii_lowercase();
    for cur in ["mxn", "usd", "eur", "gbp", "pesos", "dólares", "dolares", "euros"] {
        if at.starts_with(cur) {
            return true;
        }
    }
    let bl = bt.to_ascii_lowercase();
    for bad in [
        "pedido", "orden", "order", "factura", "invoice", "folio", "total", "monto", "importe",
        "terminación", "terminacion", "ending in", "zip", "c.p.", "cp",
    ] {
        if bl.ends_with(bad) || bl.ends_with(&format!("{bad}:")) || bl.ends_with(&format!("{bad} #")) {
            return true;
        }
    }
    false
}

/// Extracts an OTP code AND returns a safe diagnostic reason (never leaks raw content).
pub fn diagnose_otp_extraction(
    app_hint: &str,
    raw_text: &str,
    allow_any_app: bool,
) -> (Option<String>, &'static str) {
    if !allow_any_app && !is_allowed_otp_source(app_hint) {
        return (None, "App fuera de la lista permitida");
    }
    let text = clean_invisible(raw_text);
    let low = text.to_lowercase();
    if OTP_BLOCK_CONTEXT.iter().any(|b| low.contains(b)) {
        return (None, "Descartado (contexto compra/rastreo)");
    }
    if let Some(g) = strip_google_g_code(&text) {
        return (Some(g), "Código Google detectado");
    }
    if !OTP_ANCHORS.iter().any(|a| low.contains(a)) {
        return (None, "Sin palabras clave de verificación");
    }

    let mut best: Option<(u8, String)> = None;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let mut end = i;
        let tok = &text[start..end];

        let mut combined = String::new();
        if tok.len() == 3
            && tok.bytes().all(|b| b.is_ascii_digit())
            && i + 4 <= bytes.len()
            && matches!(bytes[i], b' ' | b'-')
            && bytes[i + 1..i + 4].iter().all(|b| b.is_ascii_digit())
        {
            end = i + 4;
            if end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end == bytes.len() || !bytes[end].is_ascii_alphanumeric() {
                combined.push_str(tok);
                combined.push_str(std::str::from_utf8(&bytes[i + 1..end]).unwrap_or(""));
                i = end;
            }
        } else if tok.len() == 1 && tok.as_bytes()[0].is_ascii_digit() {
            // Merge HTML-spaced single digits like "4 8 2 9 1 0" or "4 - 8 - 2 - 9 - 1 - 0".
            let mut merged = String::with_capacity(8);
            merged.push(tok.as_bytes()[0] as char);
            let mut cursor = i;
            while merged.len() < 8 {
                let mut sep = cursor;
                while sep < bytes.len() && matches!(bytes[sep], b' ' | b'-') {
                    sep += 1;
                }
                if sep == cursor
                    || sep >= bytes.len()
                    || !bytes[sep].is_ascii_digit()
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

        let cand = if !combined.is_empty() {
            combined.as_str()
        } else {
            tok
        };
        let len = cand.len();
        if !(4..=8).contains(&len) {
            continue;
        }
        if !cand.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if len == 4
            && matches!(
                cand,
                "2020" | "2021" | "2022" | "2023" | "2024" | "2025" | "2026" | "2027" | "2028"
                    | "2029" | "2030"
            )
        {
            continue;
        }
        let b_start = text.floor_char_boundary(start.saturating_sub(24));
        let a_end = text.ceil_char_boundary(text.len().min(end + 12));
        let before = &text[b_start..start];
        let after = &text[end..a_end];
        if is_currency_neighbor(before, after) {
            continue;
        }
        let score = match len {
            6 => 3,
            8 => 2,
            5 | 7 => 2,
            _ => 1,
        };
        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
            best = Some((score, cand.to_string()));
        }
    }

    match best {
        Some((_, code)) => (Some(code), "OTP detectado en RAM"),
        None => (None, "Sin secuencia numérica OTP válida"),
    }
}

/// Extracts a 4–8 digit OTP code when the source app and message context confirm 2FA.
pub fn extract_otp_code(app_hint: &str, raw_text: &str) -> Option<String> {
    diagnose_otp_extraction(app_hint, raw_text, false).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_real_otp_and_rejects_false_positives() {
        assert_eq!(
            extract_otp_code("chrome", "Tu código de verificación es 482910. Expira en 5 min."),
            Some("482910".into())
        );
        assert_eq!(
            extract_otp_code("outlook", "Use G-771234 to verify your Google account."),
            Some("771234".into())
        );
        assert_eq!(
            extract_otp_code("whatsapp", "Tu clave OTP: 519 204"),
            Some("519204".into())
        );
        assert_eq!(
            extract_otp_code("outlook", "Compra aprobada por $1250 MXN código de rastreo 998877"),
            None
        );
        assert_eq!(extract_otp_code("chrome", "Pedido confirmado #482910"), None);
    }

    #[test]
    fn diagnoses_allow_any_app_and_imap_providers() {
        let (c1, r1) = diagnose_otp_extraction("mi_banco_app", "Código de verificación 654321", false);
        assert_eq!(c1, None);
        assert_eq!(r1, "App fuera de la lista permitida");

        let (c2, _r2) = diagnose_otp_extraction("mi_banco_app", "Código de verificación 654321", true);
        assert_eq!(c2, Some("654321".into()));

        assert!(is_imap_provider_available("gmail", "imap.gmail.com").is_ok());
        assert!(is_imap_provider_available("outlook", "").is_err());
        assert!(is_imap_provider_available("custom", "outlook.office365.com").is_err());
    }

    #[test]
    fn extracts_spanish_confirmation_and_spaced_html_digits() {
        assert_eq!(
            extract_otp_code("imap_email", "Tu código de confirmación: 4 8 2 9 1 0"),
            Some("482910".into())
        );
        assert_eq!(
            extract_otp_code("imap_email", "Código de acceso temporal: 839201"),
            Some("839201".into())
        );
        assert_eq!(
            extract_otp_code("imap_email", "Validar inicio de sesión 7 - 4 - 1 - 9 - 2 - 5"),
            Some("741925".into())
        );
    }
}
