//! Contextual word-boundary, anchor, split-digit, currency, and year-context helpers for OTP.

pub(super) const OTP_ALLOWED_APPS: &[&str] = &[
    "imap_email", "chrome", "chromium", "msedge", "microsoftedge", "edge", "brave", "firefox",
    "floorp", "waterfox", "librewolf", "thorium", "yandex", "opera", "vivaldi", "arc", "zen",
    "outlook", "olk", "thunderbird", "betterbird", "yourphone", "phoneexperiencehost", "phone",
    "phone link", "link to windows", "enlace móvil", "enlace movil", "enlace", "kdeconnect",
    "kde connect", "samsungflow", "samsung flow", "unison", "pushbullet", "correo", "mail",
    "gmail", "yahoo", "zoho", "fastmail", "tutanota", "proton", "icloud", "wino", "spark",
    "mailspring", "emclient", "whatsapp", "telegram", "signal", "beeper", "messenger", "viber",
    "discord", "slack", "teams", "authenticator", "authy", "1password", "bitwarden", "ente",
    "2fas", "duo", "okta", "mensajes", "messages", "sms", "google",
];

pub(super) const MAIL_BRIDGE_APPS: &[&str] = &[
    "outlook", "olk", "mail", "correo", "gmail", "chrome", "edge", "msedge", "microsoftedge",
    "firefox", "brave", "opera", "vivaldi", "arc", "yourphone", "phone", "enlace", "thunderbird",
    "wino", "spark", "proton", "icloud", "yahoo",
];

pub(super) const OTP_ANCHORS: &[&str] = &[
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

pub(super) const OTP_STRONG_ANCHORS: &[&str] = &[
    "otp", "2fa", "mfa", "un solo uso", "one-time", "one time", "single-use",
    "código de verificación", "codigo de verificacion", "código de seguridad",
    "codigo de seguridad", "código de confirmación", "codigo de confirmacion",
    "código de acceso", "codigo de acceso", "verification code", "security code",
    "login code", "passcode", "token", "nip",
];

pub(super) const OTP_BLOCK_CONTEXT: &[&str] = &[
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

pub(super) fn clean_invisible(src: &str) -> String {
    src.chars()
        .filter(|&c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'))
        .map(|c| if matches!(c, '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{2007}') { ' ' } else { c })
        .collect()
}

pub(super) fn is_word_boundary_at(text: &str, start: usize, end: usize) -> bool {
    let before_ok = !text[..start].chars().next_back().is_some_and(char::is_alphanumeric);
    let after_ok = !text[end..].chars().next().is_some_and(char::is_alphanumeric);
    before_ok && after_ok
}

pub(super) fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(pos) = haystack[from..].find(needle) {
        let abs = from + pos;
        let end = abs + needle.len();
        if is_word_boundary_at(haystack, abs, end) {
            return true;
        }
        let step = haystack[abs..].chars().next().map_or(1, char::len_utf8);
        from = abs + step;
    }
    false
}

fn ends_with_word(s: &str, word: &str) -> bool {
    if !s.ends_with(word) {
        return false;
    }
    let start = s.len() - word.len();
    !s[..start].chars().next_back().is_some_and(char::is_alphanumeric)
}

pub(super) fn needs_word_match(app_key: &str) -> bool {
    matches!(app_key, "arc" | "zen" | "edge" | "olk" | "sms" | "duo" | "okta" | "mail")
}

pub(super) fn find_word_spans(low: &str, anchors: &[&str]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for a in anchors {
        let mut from = 0;
        while let Some(pos) = low[from..].find(a) {
            let abs = from + pos;
            let end = abs + a.len();
            if is_word_boundary_at(low, abs, end) {
                spans.push((abs, end));
                from = end;
            } else {
                let step = low[abs..].chars().next().map_or(1, char::len_utf8);
                from = abs + step;
            }
        }
    }
    spans
}

pub(super) fn min_dist_to_anchors(start: usize, end: usize, spans: &[(usize, usize)]) -> usize {
    spans.iter().map(|&(a0, a1)| {
        if end <= a0 { a0 - end } else { start.saturating_sub(a1) }
    }).min().unwrap_or(usize::MAX)
}

pub(super) fn strip_google_g_code(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(7) {
        if bytes[i] == b'G'
            && bytes[i + 1] == b'-'
            && bytes[i + 2..i + 8].iter().all(|b| b.is_ascii_digit())
            && text.is_char_boundary(i)
            && text.is_char_boundary(i + 8)
            && is_word_boundary_at(text, i, i + 8)
        {
            return std::str::from_utf8(&bytes[i + 2..i + 8]).ok().map(str::to_string);
        }
    }
    None
}

/// Lowercases ASCII and Latin-1/Spanish uppercase accented letters while preserving
/// exact 1:1 UTF-8 byte offsets (every accented pair is 2 bytes -> 2 bytes).
pub(super) fn lowercase_preserving_utf8_len(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for c in src.chars() {
        let mapped = match c {
            'A'..='Z' => (c as u8 + 32) as char,
            'Á' => 'á', 'É' => 'é', 'Í' => 'í', 'Ó' => 'ó', 'Ú' => 'ú',
            'Ü' => 'ü', 'Ñ' => 'ñ',
            'À' => 'à', 'È' => 'è', 'Ì' => 'ì', 'Ò' => 'ò', 'Ù' => 'ù',
            other => other,
        };
        out.push(mapped);
    }
    out
}

pub(super) fn is_currency_or_bad_neighbor(before: &str, after: &str) -> bool {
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

pub(super) fn has_explicit_label(before: &str, after: &str) -> bool {
    let bt = lowercase_preserving_utf8_len(before.trim_end());
    let kw = ["código", "codigo", "code", "otp", "pin", "nip", "passcode", "clave", "token", "2fa", "mfa"];
    let label_sep = bt.ends_with(':')
        || ends_with_word(&bt, "es")
        || ends_with_word(&bt, "is")
        || bt.ends_with('-')
        || bt.ends_with('—');
    if label_sep && kw.iter().any(|k| contains_word(&bt, k)) {
        return true;
    }
    let al = lowercase_preserving_utf8_len(after.trim_start());
    al.starts_with("es tu código") || al.starts_with("es tu codigo") || al.starts_with("is your")
}

pub(super) fn is_year_in_date_or_copyright(cand: &str, before: &str, after: &str) -> bool {
    let Ok(year) = cand.parse::<u32>() else { return false };
    if !(1900..=2099).contains(&year) {
        return false;
    }
    let bt = lowercase_preserving_utf8_len(before.trim_end());
    let at = lowercase_preserving_utf8_len(after.trim_start());
    if bt.contains('©')
        || bt.contains("(c)")
        || contains_word(&bt, "copyright")
        || contains_word(&bt, "año")
        || contains_word(&bt, "year")
        || at.starts_with("©")
    {
        return true;
    }
    let date_after = (at.starts_with('/') || at.starts_with('-'))
        && at.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        && at.as_bytes().get(2).is_some_and(u8::is_ascii_digit);
    let date_before = (bt.ends_with('/') || bt.ends_with('-'))
        && bt.len() >= 3
        && bt.as_bytes()[bt.len() - 3..bt.len() - 1]
            .iter()
            .all(u8::is_ascii_digit);
    date_after || date_before
}

fn is_followed_by_sep_digits(bytes: &[u8], pos: usize) -> bool {
    pos + 1 < bytes.len()
        && matches!(bytes[pos], b' ' | b'-')
        && bytes[pos + 1].is_ascii_digit()
}

/// Attempts to merge split digit groups (`3+3`/`3+4`, `4+4`, `2+2+2`/`2+2+2+2`, or `1+1+...`).
pub(super) fn try_merge_split_digits(bytes: &[u8], tok: &str, start_after_tok: usize) -> Option<(String, usize)> {
    let i = start_after_tok;
    if !tok.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if tok.len() == 3
        && i + 4 <= bytes.len()
        && matches!(bytes[i], b' ' | b'-')
        && bytes[i + 1..i + 4].iter().all(u8::is_ascii_digit)
    {
        let mut end = i + 4;
        if end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; }
        if (end == bytes.len() || !bytes[end].is_ascii_alphanumeric())
            && !is_followed_by_sep_digits(bytes, end)
        {
            let mut combined = String::with_capacity(7);
            combined.push_str(tok);
            combined.push_str(std::str::from_utf8(&bytes[i + 1..end]).ok()?);
            return Some((combined, end));
        }
    }
    if tok.len() == 4
        && i + 5 <= bytes.len()
        && matches!(bytes[i], b' ' | b'-')
        && bytes[i + 1..i + 5].iter().all(u8::is_ascii_digit)
    {
        let end = i + 5;
        if (end == bytes.len() || !bytes[end].is_ascii_alphanumeric())
            && !is_followed_by_sep_digits(bytes, end)
        {
            let mut combined = String::with_capacity(8);
            combined.push_str(tok);
            combined.push_str(std::str::from_utf8(&bytes[i + 1..end]).ok()?);
            return Some((combined, end));
        }
    }
    if tok.len() == 2 {
        let mut merged = String::with_capacity(8);
        merged.push_str(tok);
        let mut cursor = i;
        while merged.len() < 8
            && cursor + 3 <= bytes.len()
            && matches!(bytes[cursor], b' ' | b'-')
            && bytes[cursor + 1].is_ascii_digit()
            && bytes[cursor + 2].is_ascii_digit()
            && (cursor + 3 == bytes.len() || !bytes[cursor + 3].is_ascii_alphanumeric())
        {
            merged.push(bytes[cursor + 1] as char);
            merged.push(bytes[cursor + 2] as char);
            cursor += 3;
        }
        if matches!(merged.len(), 6 | 8) && !is_followed_by_sep_digits(bytes, cursor) {
            return Some((merged, cursor));
        }
    }
    if tok.len() == 1 {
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
            return Some((merged, cursor));
        }
    }
    None
}

pub(super) fn is_tech_alnum_fp(cand: &str) -> bool {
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
