//! Pure-Rust magic link / email verification extractor and scorer.
//!
//! ZERO HTTP / network calls: never performs GET, HEAD, or redirect resolution.
//! Full URLs are redacted in `Debug` output and wiped with volatile writes on `Drop`.

use std::fmt;
use std::ptr;
use std::sync::atomic::{compiler_fence, Ordering};

use super::mime_decode::decode_html_entities;

const MAX_URL_LEN: usize = 2048;
const MAX_ANCHORS: usize = 128;
pub const MIN_MAGIC_LINK_SCORE: i32 = 65;

const INTENT_PATTERNS: &[&str] = &[
    "verifica",
    "confirma",
    "activa",
    "sigue el enlace",
    "continuar creando tu cuenta",
    "iniciar sesion",
    "enlace magico",
    "restablec",
    "completar registro",
    "verify",
    "confirm",
    "activate",
    "magic link",
    "sign in",
    "log in",
    "complete registration",
    "passwordless",
    "reset password",
    "one-time link",
];

const CTA_PATTERNS: &[&str] = &[
    "verificar",
    "confirmar",
    "continuar",
    "activar",
    "iniciar sesion",
    "validar",
    "restablecer",
    "verify",
    "confirm",
    "continue",
    "activate",
    "sign in",
    "log in",
    "get started",
    "complete",
    "accept invite",
    "reset password",
];

const PATH_SIGNALS: &[&str] = &[
    "/verify",
    "/confirm",
    "/auth",
    "/magic",
    "/token",
    "/activate",
    "/register",
    "/signup",
    "/signin",
    "/login",
    "/callback",
    "/reset",
    "/validate",
    "/email-verification",
    "/action",
];

const QUERY_SIGNALS: &[&str] = &[
    "token=",
    "code=",
    "oobcode=",
    "sig=",
    "key=",
    "ticket=",
    "hash=",
    "nonce=",
    "jwt=",
    "secret=",
    "verification=",
];

const ASSET_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".css", ".ico", ".js", ".woff", ".woff2",
    ".ttf", ".pdf", ".mp4",
];

const SOCIAL_DOMAINS: &[&str] = &[
    "facebook.com",
    "fb.com",
    "x.com",
    "twitter.com",
    "instagram.com",
    "linkedin.com",
    "youtube.com",
    "youtu.be",
    "tiktok.com",
    "discord.gg",
    "pinterest.com",
    "reddit.com",
    "threads.net",
    "whatsapp.com",
    "t.me",
];

const NOISE_WORDS: &[&str] = &[
    "unsubscribe",
    "darse de baja",
    "cancelar suscripcion",
    "opt-out",
    "optout",
    "privacy",
    "privacidad",
    "terms",
    "terminos",
    "support",
    "soporte",
    "help",
    "ayuda",
    "preferences",
    "preferencias",
    "status",
    "blog",
    "view in browser",
    "ver en navegador",
];

const PROMO_WORDS: &[&str] = &[
    "% off",
    "descuento",
    "oferta",
    "newsletter",
    "boletin",
    "promocion",
    "black friday",
    "shop now",
    "comprar ahora",
    "weekly digest",
];

fn wipe_string(s: &mut String) {
    unsafe {
        let bytes = s.as_bytes_mut();
        for b in bytes.iter_mut() {
            ptr::write_volatile(b, 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
    s.clear();
}

/// Scored verification or magic-link candidate extracted locally without network access.
/// `url` is redacted in `Debug` and zeroized on `Drop`.
#[derive(Clone, PartialEq, Eq)]
pub struct MagicLinkCandidate {
    pub url: String,
    pub domain: String,
    pub action_title: String,
    pub sender_name: String,
    pub score: i32,
}

impl fmt::Debug for MagicLinkCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MagicLinkCandidate")
            .field("url", &"<redacted>")
            .field("domain", &self.domain)
            .field("action_title", &self.action_title)
            .field("sender_name", &self.sender_name)
            .field("score", &self.score)
            .finish()
    }
}

impl Drop for MagicLinkCandidate {
    fn drop(&mut self) {
        wipe_string(&mut self.url);
    }
}

fn fold_accents_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let mapped = match ch {
            'á' | 'à' | 'ä' | 'â' | 'Á' | 'À' | 'Ä' | 'Â' => 'a',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'Ó' | 'Ò' | 'Ö' | 'Ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out
}

/// Validates a candidate URL strictly as `https://` with a safe DNS host and no credentials,
/// control characters, whitespace, or local/UNC syntax. Returns the lowercased host.
pub fn validate_https_magic_url(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_URL_LEN {
        return None;
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return None;
    }
    if raw
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '\\' | '<' | '>' | '"' | '\''))
    {
        return None;
    }
    let rest = if raw.len() >= 8 && raw[..8].eq_ignore_ascii_case("https://") {
        &raw[8..]
    } else {
        return None;
    };
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('[') || authority.contains(']') {
        return None;
    }
    let host_part = match authority.rsplit_once(':') {
        Some((h, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let p: u16 = port.parse().ok()?;
            if p == 0 {
                return None;
            }
            h
        }
        None => authority,
    };
    let host = host_part.to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return None;
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return None;
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return None;
        }
    }
    Some(host)
}

fn registrable_domain(host: &str) -> String {
    let clean = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = clean.split('.').collect();
    if parts.len() <= 2 {
        return clean;
    }
    let last2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    let is_cc_multi = matches!(
        last2.as_str(),
        "co.uk" | "org.uk" | "com.mx" | "com.br" | "com.ar" | "com.es" | "edu.mx" | "co.jp" | "com.au"
    );
    if is_cc_multi && parts.len() >= 3 {
        format!("{}.{last2}", parts[parts.len() - 3])
    } else {
        last2
    }
}

fn is_social_domain(host: &str) -> bool {
    let reg = registrable_domain(host);
    SOCIAL_DOMAINS
        .iter()
        .any(|d| host == *d || reg == *d || host.ends_with(&format!(".{d}")))
}

fn split_path_and_query(url: &str) -> (&str, &str) {
    let after_scheme = &url[8..];
    let Some(slash_idx) = after_scheme.find('/') else {
        return ("", after_scheme.split_once('?').map_or("", |(_, q)| q.split('#').next().unwrap_or("")));
    };
    let rest = &after_scheme[slash_idx..];
    let no_frag = rest.split('#').next().unwrap_or(rest);
    match no_frag.split_once('?') {
        Some((p, q)) => (p, q),
        None => (no_frag, ""),
    }
}

fn has_asset_extension(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    ASSET_EXTS.iter().any(|ext| low.ends_with(ext))
}

fn title_case_label(raw: &str) -> String {
    let mut chars = raw.trim().chars();
    let Some(first) = chars.next() else {
        return String::from("Correo");
    };
    let mut out = String::with_capacity(raw.len());
    out.extend(first.to_uppercase());
    out.extend(chars);
    out
}

fn extract_sender_info(from: &str) -> (String, Option<String>) {
    let trimmed = from.trim();
    let email = if let Some(lt) = trimmed.find('<') {
        let after = &trimmed[lt + 1..];
        after.split('>').next().unwrap_or("").trim()
    } else {
        trimmed
    };
    let sender_domain = email
        .rsplit_once('@')
        .map(|(_, d)| d.trim().trim_matches(['>', '<', '"', ' ']))
        .filter(|d| d.contains('.'))
        .map(registrable_domain);

    let display_raw = if let Some(lt) = trimmed.find('<') {
        trimmed[..lt].trim().trim_matches('"').trim()
    } else {
        ""
    };
    let sender_name = if !display_raw.is_empty() {
        display_raw.chars().take(28).collect()
    } else if let Some(ref dom) = sender_domain {
        title_case_label(dom.split('.').next().unwrap_or(dom))
    } else {
        String::from("Correo")
    };
    (sender_name, sender_domain)
}

#[derive(Debug, Default)]
struct HtmlAnchor {
    href: String,
    text: String,
    is_button_like: bool,
    from_html: bool,
}

fn skip_until(lower: &str, bytes: &[u8], start: usize, end_pat: &str) -> usize {
    if let Some(rel) = lower[start..].find(end_pat) {
        start + rel + end_pat.len()
    } else {
        bytes.len()
    }
}

fn parse_tag_attrs(tag_inner: &str) -> (String, String, String, String, String, String) {
    let bytes = tag_inner.as_bytes();
    let mut i = 0usize;
    let mut href = String::new();
    let mut role = String::new();
    let mut class = String::new();
    let mut style = String::new();
    let mut title = String::new();
    let mut aria = String::new();

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if name_start == i {
            i += 1;
            continue;
        }
        let name = tag_inner[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let vs = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let slice = &tag_inner[vs..i];
                if i < bytes.len() {
                    i += 1;
                }
                slice
            } else {
                let vs = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &tag_inner[vs..i]
            }
        } else {
            ""
        };
        match name.as_str() {
            "href" if href.is_empty() => href = decode_html_entities(val).trim().to_string(),
            "role" => role = val.to_ascii_lowercase(),
            "class" => class = val.to_ascii_lowercase(),
            "style" => style = val.to_ascii_lowercase(),
            "title" => title = decode_html_entities(val),
            "aria-label" => aria = decode_html_entities(val),
            _ => {}
        }
    }
    (href, role, class, style, title, aria)
}

fn strip_inner_tags_collapse(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(256));
    let mut in_tag = false;
    let mut last_space = true;
    for ch in raw.chars() {
        if ch == '<' {
            in_tag = true;
            if !last_space {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if in_tag {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
        if out.len() >= 256 {
            break;
        }
    }
    decode_html_entities(out.trim())
}

fn is_button_style(role: &str, class: &str, style: &str) -> bool {
    if role == "button" {
        return true;
    }
    if class.contains("btn") || class.contains("button") || class.contains("cta") {
        return true;
    }
    let has_bg = style.contains("background-color") || style.contains("background:");
    let has_box = style.contains("padding") || style.contains("border-radius");
    has_bg && has_box
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn extract_html_anchors(html: &str) -> Vec<HtmlAnchor> {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut anchors = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() && anchors.len() < MAX_ANCHORS {
        let Some(rel_lt) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let pos = i + rel_lt;
        if lower[pos..].starts_with("<!--") {
            i = skip_until(&lower, bytes, pos + 4, "-->");
            continue;
        }
        if lower[pos..].starts_with("<style") {
            i = skip_until(&lower, bytes, pos + 6, "</style>");
            continue;
        }
        if lower[pos..].starts_with("<script") {
            i = skip_until(&lower, bytes, pos + 7, "</script>");
            continue;
        }
        if lower[pos..].starts_with("<a")
            && bytes
                .get(pos + 2)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            let Some(gt) = find_tag_end(html, pos + 2) else {
                break;
            };
            let attr_slice = &html[pos + 2..gt];
            let (href, role, class, style, title, aria) = parse_tag_attrs(attr_slice);
            let close_pos = lower[gt + 1..].find("</a>").map(|r| gt + 1 + r);
            let inner = match close_pos {
                Some(cp) => &html[gt + 1..cp],
                None => &html[gt + 1..html.floor_char_boundary((gt + 257).min(html.len()))],
            };
            let mut text = strip_inner_tags_collapse(inner);
            if text.is_empty() {
                if !aria.trim().is_empty() {
                    text = aria.trim().to_string();
                } else if !title.trim().is_empty() {
                    text = title.trim().to_string();
                }
            }
            if !href.is_empty() {
                anchors.push(HtmlAnchor {
                    href,
                    text,
                    is_button_like: is_button_style(&role, &class, &style),
                    from_html: true,
                });
            }
            i = close_pos.map_or(gt + 1, |cp| cp + 4);
            continue;
        }
        i = pos + 1;
    }
    anchors
}

fn extract_plain_urls(plain: &str) -> Vec<HtmlAnchor> {
    let mut out = Vec::new();
    let lower = plain.to_ascii_lowercase();
    let mut cursor = 0usize;
    while cursor < plain.len() && out.len() < 32 {
        let Some(rel) = lower[cursor..].find("https://") else {
            break;
        };
        let start = cursor + rel;
        let end_rel = plain[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .unwrap_or(plain.len() - start);
        let mut raw_url = &plain[start..start + end_rel];
        raw_url = raw_url.trim_end_matches(['.', ',', ';', ':', ')', '>', ']', '\'', '"']);
        let ctx_start = plain.floor_char_boundary(start.saturating_sub(80));
        let context = plain[ctx_start..start].trim().to_string();
        if !raw_url.is_empty() {
            out.push(HtmlAnchor {
                href: raw_url.to_string(),
                text: context,
                is_button_like: false,
                from_html: false,
            });
        }
        cursor = start + end_rel.max(8);
    }
    out
}

fn choose_action_title(subject_folded: &str, text_folded: &str) -> String {
    let combined = format!("{subject_folded} {text_folded}");
    if combined.contains("restablec") || combined.contains("reset password") {
        "Restablecer acceso".into()
    } else if combined.contains("iniciar sesion")
        || combined.contains("magic link")
        || combined.contains("enlace magico")
        || combined.contains("sign in")
        || combined.contains("log in")
        || combined.contains("passwordless")
    {
        "Iniciar sesión".into()
    } else if combined.contains("activar") || combined.contains("activate") {
        "Activar cuenta".into()
    } else if combined.contains("confirmar") || combined.contains("confirm") {
        "Confirmar correo".into()
    } else {
        "Verificar correo".into()
    }
}

/// Evaluates an email strictly locally (zero HTTP requests) and returns the highest-scoring
/// verified HTTPS magic link / email verification URL if it clears `MIN_MAGIC_LINK_SCORE`.
pub fn extract_magic_link(
    from: &str,
    subject: &str,
    html_raw: Option<&str>,
    plain_text: &str,
) -> Option<MagicLinkCandidate> {
    let subj_folded = fold_accents_lower(subject);
    let body_folded = fold_accents_lower(plain_text);
    let has_subject_intent = INTENT_PATTERNS.iter().any(|p| subj_folded.contains(p));
    let has_body_intent = INTENT_PATTERNS.iter().any(|p| body_folded.contains(p));
    if !has_subject_intent && !has_body_intent {
        return None;
    }

    let (sender_name, sender_reg_domain) = extract_sender_info(from);
    let full_ctx = format!("{subj_folded} {body_folded}");
    let promo_penalty = if PROMO_WORDS.iter().any(|w| full_ctx.contains(w)) {
        40
    } else {
        0
    };
    let base_intent_score =
        (if has_subject_intent { 25 } else { 0 }) + (if has_body_intent { 15 } else { 0 });

    let html_anchors = html_raw.map(extract_html_anchors).unwrap_or_default();
    let candidates = if !html_anchors.is_empty() {
        html_anchors
    } else {
        extract_plain_urls(plain_text)
    };

    let mut best: Option<MagicLinkCandidate> = None;
    for anchor in candidates {
        let Some(host) = validate_https_magic_url(&anchor.href) else {
            continue;
        };
        let (path, query) = split_path_and_query(&anchor.href);
        if has_asset_extension(path) || is_social_domain(&host) {
            continue;
        }
        let text_folded = fold_accents_lower(&anchor.text);
        let url_low = format!("{path}?{query}").to_ascii_lowercase();
        let is_noise = NOISE_WORDS
            .iter()
            .any(|w| text_folded.contains(w) || url_low.contains(w));
        if is_noise {
            continue;
        }

        let mut score = base_intent_score - promo_penalty;
        if CTA_PATTERNS.iter().any(|p| text_folded.contains(p)) {
            score += if anchor.from_html { 35 } else { 25 };
        }
        let mut url_sig = 0i32;
        if PATH_SIGNALS.iter().any(|p| url_low.contains(p)) {
            url_sig += 25;
        }
        if QUERY_SIGNALS.iter().any(|q| url_low.contains(q)) {
            url_sig += 25;
        }
        score += url_sig.min(40);
        if anchor.is_button_like {
            score += 15;
        }
        if let Some(ref sdom) = sender_reg_domain {
            if registrable_domain(&host) == *sdom {
                score += 20;
            }
        }

        if score >= MIN_MAGIC_LINK_SCORE
            && best.as_ref().is_none_or(|b| score > b.score)
        {
            best = Some(MagicLinkCandidate {
                url: anchor.href,
                domain: host,
                action_title: choose_action_title(&subj_folded, &text_folded),
                sender_name: sender_name.clone(),
                score,
            });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imap::mime_decode::decode_quoted_printable;

    #[test]
    fn html_qp_email_selects_cta_over_logo_social_and_unsubscribe() {
        let qp_html = concat!(
            "<html><body>",
            "<a href=3D\"https://cdn.bitwarden.com/logo.png\"><img src=3D\"logo.png\"></a>",
            "<a href=3D\"https://x.com/bitwarden\">Twitter</a>",
            "<a href=3D\"https://vault.bitwarden.com/unsubscribe?id=3D1\">Darse de baja</a>",
            "<a href=3D\"https://vault.bitwarden.com/privacy\">Privacidad</a>",
            "<a role=3D\"button\" style=3D\"background-color:#175DDC;padding:12px\" ",
            "href=3D\"https://vault.bitwarden.com/#/verify-email?userId=3Dabc&amp;to=\r\nken=3Dxyz123\">Continuar</a>",
            "</body></html>"
        );
        let decoded = String::from_utf8(decode_quoted_printable(qp_html, false)).unwrap();
        let cand = extract_magic_link(
            "Bitwarden <no-reply@bitwarden.com>",
            "Verifica tu correo para continuar creando tu cuenta",
            Some(&decoded),
            "Verifica tu correo para continuar creando tu cuenta",
        )
        .expect("should select verification button");
        assert_eq!(
            cand.url,
            "https://vault.bitwarden.com/#/verify-email?userId=abc&token=xyz123"
        );
        assert_eq!(cand.domain, "vault.bitwarden.com");
        assert_eq!(cand.sender_name, "Bitwarden");
        assert!(cand.score >= MIN_MAGIC_LINK_SCORE);
    }

    #[test]
    fn plain_text_fallback_extracts_magic_link() {
        let body = "Sigue el enlace para iniciar sesión:\nhttps://auth.example.com/magic?token=abc123&sig=999.";
        let cand = extract_magic_link(
            "Example <login@example.com>",
            "Tu enlace mágico de inicio de sesión",
            None,
            body,
        )
        .expect("plain fallback should match");
        assert_eq!(cand.url, "https://auth.example.com/magic?token=abc123&sig=999");
        assert_eq!(cand.domain, "auth.example.com");
        assert_eq!(cand.action_title, "Iniciar sesión");
    }

    #[test]
    fn newsletter_promo_stays_below_threshold() {
        let html = r#"<html><body><a href="https://store.example.com/deals?utm=1">50% OFF oferta</a>
            <a href="https://store.example.com/unsubscribe">Unsubscribe</a></body></html>"#;
        let cand = extract_magic_link(
            "Store <news@store.example.com>",
            "Newsletter semanal: 50% OFF descuento Black Friday",
            Some(html),
            "Newsletter semanal 50% OFF descuento",
        );
        assert!(cand.is_none());
    }

    #[test]
    fn rejects_unsafe_urls() {
        for bad in [
            "http://vault.bitwarden.com/verify?token=1",
            "javascript:alert(1)",
            "file:///C:/Windows/system32/cmd.exe",
            "mailto:user@example.com",
            "data:text/html,<script>alert(1)</script>",
            "https://user:pass@vault.bitwarden.com/verify?token=1",
            "https://vault.bitwarden.com/verify\r\n?token=1",
            "https://vault.bitwarden.com/verify token=1",
            "\\\\server\\share\\file",
            "https://localhost/verify?token=1",
        ] {
            assert!(
                validate_https_magic_url(bad).is_none(),
                "must reject unsafe URL: {bad}"
            );
        }
        assert_eq!(
            validate_https_magic_url("https://Vault.Bitwarden.com/verify?token=abc&sig=1"),
            Some("vault.bitwarden.com".into())
        );
    }

    #[test]
    fn debug_redacts_full_url_and_token() {
        let cand = MagicLinkCandidate {
            url: "https://vault.bitwarden.com/verify?token=SUPER_SECRET_TOKEN_999".into(),
            domain: "vault.bitwarden.com".into(),
            action_title: "Verificar correo".into(),
            sender_name: "Bitwarden".into(),
            score: 100,
        };
        let dbg = format!("{cand:?}");
        assert!(!dbg.contains("SUPER_SECRET_TOKEN_999"));
        assert!(!dbg.contains("verify?token"));
        assert!(dbg.contains("vault.bitwarden.com"));
        assert!(dbg.contains("<redacted>"));
    }
}
