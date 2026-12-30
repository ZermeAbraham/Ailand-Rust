//! Pure Rust OTP (2FA) extractor with contextual proximity scoring, strong-anchor receipt
//! handling, explicit-label alphanumeric support, IMAP presets, and safe diagnostics.

mod matching;

use matching::{
    clean_invisible, contains_word, find_word_spans, has_explicit_label,
    is_currency_or_bad_neighbor, is_tech_alnum_fp, is_year_in_date_or_copyright,
    lowercase_preserving_utf8_len, min_dist_to_anchors, needs_word_match, strip_google_g_code,
    try_merge_split_digits, MAIL_BRIDGE_APPS, OTP_ALLOWED_APPS, OTP_ANCHORS, OTP_BLOCK_CONTEXT,
    OTP_STRONG_ANCHORS,
};

const MAX_ANCHOR_DIST: usize = 120;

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

pub fn is_allowed_otp_source(app_hint: &str) -> bool {
    let low = app_hint.trim().to_ascii_lowercase();
    if low.is_empty() { return false; }
    OTP_ALLOWED_APPS.iter().any(|k| {
        if needs_word_match(k) { contains_word(&low, k) } else { low.contains(k) }
    })
}

pub fn is_mail_or_bridge_app(app_hint: &str) -> bool {
    let low = app_hint.trim().to_ascii_lowercase();
    MAIL_BRIDGE_APPS.iter().any(|k| {
        if needs_word_match(k) { contains_word(&low, k) } else { low.contains(k) }
    })
}

pub fn text_has_otp_anchor(raw_text: &str) -> bool {
    let low = lowercase_preserving_utf8_len(&clean_invisible(raw_text));
    OTP_ANCHORS.iter().any(|a| contains_word(&low, a))
}

/// Extracts an OTP code using contextual proximity scoring and returns a safe diagnostic reason.
pub fn diagnose_otp_extraction(app_hint: &str, raw_text: &str, allow_any_app: bool) -> (Option<String>, &'static str) {
    if !allow_any_app && !is_allowed_otp_source(app_hint) {
        return (None, "App fuera de la lista permitida");
    }
    let text = clean_invisible(raw_text);
    let low = lowercase_preserving_utf8_len(&text);
    let is_receipt = OTP_BLOCK_CONTEXT.iter().any(|b| low.contains(b));
    let strong_spans = find_word_spans(&low, OTP_STRONG_ANCHORS);
    if is_receipt && strong_spans.is_empty() {
        return (None, "Descartado (contexto compra/rastreo)");
    }
    if let Some(g) = strip_google_g_code(&text) {
        return (Some(g), "Código Google detectado");
    }
    let anchor_spans = if is_receipt { strong_spans } else { find_word_spans(&low, OTP_ANCHORS) };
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

        let combined = if let Some((merged, new_end)) = try_merge_split_digits(bytes, tok, i) {
            end = new_end;
            i = new_end;
            merged
        } else {
            String::new()
        };

        let cand = if !combined.is_empty() { combined.as_str() } else { tok };
        let len = cand.len();
        if !(4..=8).contains(&len) { continue; }
        let pure_digits = cand.bytes().all(|b| b.is_ascii_digit());
        let digits = cand.bytes().filter(|b| b.is_ascii_digit()).count();
        let has_upper = cand.bytes().any(|b| b.is_ascii_uppercase());
        if !pure_digits && (len < 5 || digits < 2 || !has_upper || is_tech_alnum_fp(cand)) {
            continue;
        }
        let b_start = text.floor_char_boundary(start.saturating_sub(42));
        let a_end = text.ceil_char_boundary(text.len().min(end + 28));
        let before = &text[b_start..start];
        let after = &text[end..a_end];
        if is_currency_or_bad_neighbor(before, after) { continue; }
        let explicit = has_explicit_label(before, after);
        if pure_digits && len == 4 && !explicit && is_year_in_date_or_copyright(cand, before, after) {
            continue;
        }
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

    #[test]
    fn enforces_word_boundaries_split_groups_and_contextual_years() {
        assert_eq!(extract_otp_code("outlook", "Use G-123456ABC as reference."), None);
        assert_eq!(extract_otp_code("outlook", "Tu opinion vale 482910 puntos."), None);
        assert_eq!(extract_otp_code("outlook", "Decode result 482910 ok."), None);
        assert!(!is_allowed_otp_source("search_helper"));
        assert!(!is_allowed_otp_source("citizen_app"));
        assert!(is_allowed_otp_source("MicrosoftEdge"));
        assert!(!has_explicit_label("antes", ""));
        assert_eq!(extract_otp_code("imap_email", "Código: 4829-1034"), Some("48291034".into()));
        assert_eq!(extract_otp_code("imap_email", "OTP: 48 29 10"), Some("482910".into()));
        assert_eq!(extract_otp_code("imap_email", "Tu PIN es 2026"), Some("2026".into()));
        assert_eq!(extract_otp_code("imap_email", "Aviso de verificación © 2026 Portal"), None);
    }
}
