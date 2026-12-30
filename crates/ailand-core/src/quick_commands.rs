//! Quick Ask v2 pure logic: system quick commands, express timers (`10m café`),
//! `@clip` / `@ocr` context tags, and real ordered fuzzy matching.

/// Instant local system action triggered directly from Quick Ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickCommand {
    Hdr,
    Tv,
    Monitor,
    Mute,
    Color,
    Pin,
    Clip,
    Sleep,
    ClearChat,
    CancelTimer,
}

impl QuickCommand {
    pub const fn headline(self) -> &'static str {
        match self {
            QuickCommand::Hdr => "Alternar HDR",
            QuickCommand::Tv => "Cambiar a perfil TV",
            QuickCommand::Monitor => "Cambiar a perfil Monitor",
            QuickCommand::Mute => "Silenciar / Activar micrófono",
            QuickCommand::Color => "Selector de color",
            QuickCommand::Pin => "Capturar y fijar en pantalla",
            QuickCommand::Clip => "Abrir historial del portapapeles",
            QuickCommand::Sleep => "Suspender equipo",
            QuickCommand::ClearChat => "Limpiar historial de chat",
            QuickCommand::CancelTimer => "Cancelar temporizador",
        }
    }

    pub const fn detail(self) -> &'static str {
        match self {
            QuickCommand::Hdr => "Comando rápido · Enter para alternar HDR",
            QuickCommand::Tv => "Comando rápido · Enter para aplicar perfil TV",
            QuickCommand::Monitor => "Comando rápido · Enter para volver al monitor",
            QuickCommand::Mute => "Comando rápido · Enter para mute de micrófono",
            QuickCommand::Color => "Comando rápido · Enter para cuentagotas #hex",
            QuickCommand::Pin => "Comando rápido · Enter para captura y pin",
            QuickCommand::Clip => "Comando rápido · Enter para abrir Portapapeles",
            QuickCommand::Sleep => "Comando rápido · Enter para suspender Windows",
            QuickCommand::ClearChat => "Comando rápido · Borra turnos efímeros de Gemini",
            QuickCommand::CancelTimer => "Comando rápido · Detiene la cuenta regresiva",
        }
    }
}

/// Parses quick system commands typed in Quick Ask.
pub fn parse_quick_command(raw: &str) -> Option<QuickCommand> {
    let norm = raw.trim().to_ascii_lowercase();
    let cmd = norm.strip_prefix('/').unwrap_or(&norm);
    match cmd {
        "hdr" | "toggle hdr" => Some(QuickCommand::Hdr),
        "tv" | "modo tv" => Some(QuickCommand::Tv),
        "monitor" | "pc" | "escritorio" | "desktop" => Some(QuickCommand::Monitor),
        "mute" | "silenciar" | "mic" | "micro" | "micrófono" | "microfono" => {
            Some(QuickCommand::Mute)
        }
        "color" | "eyedropper" | "cuentagotas" | "hex" => Some(QuickCommand::Color),
        "pin" | "fijar" => Some(QuickCommand::Pin),
        "clip" | "portapapeles" | "clipboard" => Some(QuickCommand::Clip),
        "sleep" | "suspender" | "dormir" => Some(QuickCommand::Sleep),
        "clear" | "limpiar" | "reset" => Some(QuickCommand::ClearChat),
        "stop timer" | "cancel timer" | "cancelar timer" | "cancelar temporizador" => {
            Some(QuickCommand::CancelTimer)
        }
        _ => None,
    }
}

/// Parsed express countdown timer request (e.g. `10m café`, `1h30m reunión`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpressTimerSpec {
    pub total_secs: u32,
    pub label: String,
}

fn parse_duration_token(tok: &str) -> Option<(u32, usize)> {
    let b = tok.as_bytes();
    let mut i = 0usize;
    let mut total: u64 = 0;
    let mut matched = false;
    while i < b.len() {
        let num_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == num_start || i >= b.len() {
            break;
        }
        let val: u64 = tok[num_start..i].parse().ok()?;
        let unit_start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = &tok[unit_start..i];
        let mult: u64 = match unit.to_ascii_lowercase().as_str() {
            "h" | "hr" | "hrs" | "hora" | "horas" => 3600,
            "m" | "min" | "mins" | "minuto" | "minutos" => 60,
            "s" | "seg" | "segs" | "sec" | "secs" | "segundo" | "segundos" => 1,
            _ => return None,
        };
        total = total.saturating_add(val.saturating_mul(mult));
        matched = true;
    }
    if matched && i == b.len() && (1..=86_400).contains(&total) {
        Some((total as u32, i))
    } else {
        None
    }
}

/// Parses an express timer such as `10m café`, `45s té`, `1h 30m pausa`, or `timer 5m`.
/// Rejects unit conversions like `10m a ft` / `10m to cm`.
pub fn parse_express_timer(raw: &str) -> Option<ExpressTimerSpec> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    let first_low = tokens[0].to_ascii_lowercase();
    if matches!(first_low.as_str(), "timer" | "temporizador" | "alarma" | "countdown") {
        idx = 1;
        if idx >= tokens.len() {
            return None;
        }
    }

    let mut total: u32 = 0;
    let mut found_any = false;
    while idx < tokens.len() {
        if let Some((secs, _)) = parse_duration_token(tokens[idx]) {
            total = total.saturating_add(secs);
            found_any = true;
            idx += 1;
        } else if idx + 1 < tokens.len()
            && tokens[idx].bytes().all(|b| b.is_ascii_digit())
            && matches!(
                tokens[idx + 1].to_ascii_lowercase().as_str(),
                "h" | "hr" | "hrs" | "hora" | "horas" | "m" | "min" | "mins" | "s" | "seg" | "segs" | "sec" | "secs"
            )
        {
            let combined = format!("{}{}", tokens[idx], tokens[idx + 1]);
            if let Some((secs, _)) = parse_duration_token(&combined) {
                total = total.saturating_add(secs);
                found_any = true;
                idx += 2;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if !found_any || !(1..=86_400).contains(&total) {
        return None;
    }
    // Reject unit conversion queries like "10m a ft" or "10m en cm".
    if idx < tokens.len() {
        let next_low = tokens[idx].to_ascii_lowercase();
        if matches!(next_low.as_str(), "a" | "en" | "to" | "in") {
            return None;
        }
    }
    let label = if idx < tokens.len() {
        let joined = tokens[idx..].join(" ");
        joined.chars().take(28).collect()
    } else {
        String::from("Temporizador")
    };
    Some(ExpressTimerSpec { total_secs: total, label })
}

/// Extracted `@clip` / `@ocr` tags from a Quick Ask Gemini prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptContextTags {
    pub use_clip: bool,
    pub use_ocr: bool,
    pub cleaned_prompt: String,
}

/// Parses `@clip` and `@ocr` tokens from a prompt without corrupting emails or unrelated `@` words.
pub fn parse_prompt_context_tags(prompt: &str) -> PromptContextTags {
    let mut use_clip = false;
    let mut use_ocr = false;
    let mut kept = Vec::new();
    for tok in prompt.split_whitespace() {
        let bare = tok.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '!' | '?'));
        if bare.eq_ignore_ascii_case("@clip") {
            use_clip = true;
        } else if bare.eq_ignore_ascii_case("@ocr") {
            use_ocr = true;
        } else {
            kept.push(tok);
        }
    }
    PromptContextTags {
        use_clip,
        use_ocr,
        cleaned_prompt: kept.join(" "),
    }
}

fn is_word_boundary(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || matches!(bytes[idx - 1], b' ' | b'-' | b'_' | b'.' | b'/' | b'\\')
}

/// Ordered fuzzy match score (higher is better). Returns `None` if `query` does not match.
pub fn fuzzy_match_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    let c = candidate.trim().to_ascii_lowercase();
    if q.is_empty() || c.is_empty() {
        return None;
    }
    if c == q {
        return Some(1000);
    }
    if c.starts_with(&q) {
        let diff = c.len().saturating_sub(q.len()).min(200) as i32;
        return Some(800 - diff);
    }
    if let Some(pos) = c.find(&q) {
        let cb = c.as_bytes();
        let base = if is_word_boundary(cb, pos) { 600 } else { 450 };
        return Some(base - (pos.min(200) as i32));
    }

    let q_chars: Vec<char> = q.chars().collect();
    let c_chars: Vec<char> = c.chars().collect();
    let c_bytes = c.as_bytes();
    let mut qi = 0usize;
    let mut score: i32 = 0;
    let mut prev_match: Option<usize> = None;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi >= q_chars.len() {
            break;
        }
        if ch == q_chars[qi] {
            if ci == 0 {
                score += 35;
            } else if ci < c_bytes.len() && is_word_boundary(c_bytes, ci) {
                score += 30;
            }
            if let Some(pm) = prev_match {
                let gap = (ci - pm - 1) as i32;
                if gap == 0 {
                    score += 24;
                } else {
                    score -= gap.min(12) * 3;
                }
            }
            prev_match = Some(ci);
            qi += 1;
        }
    }
    if qi == q_chars.len() && score > 0 {
        Some(score - (c_chars.len().min(60) as i32 / 3))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_commands_and_context_tags() {
        assert_eq!(parse_quick_command("hdr"), Some(QuickCommand::Hdr));
        assert_eq!(parse_quick_command("/tv"), Some(QuickCommand::Tv));
        assert_eq!(parse_quick_command("monitor"), Some(QuickCommand::Monitor));
        assert_eq!(parse_quick_command("mute"), Some(QuickCommand::Mute));
        assert_eq!(parse_quick_command("color"), Some(QuickCommand::Color));
        assert_eq!(parse_quick_command("pin"), Some(QuickCommand::Pin));
        assert_eq!(parse_quick_command("clip"), Some(QuickCommand::Clip));
        assert_eq!(parse_quick_command("sleep"), Some(QuickCommand::Sleep));
        assert_eq!(parse_quick_command("hola"), None);

        let tags = parse_prompt_context_tags("@clip resume esto @OCR");
        assert!(tags.use_clip && tags.use_ocr);
        assert_eq!(tags.cleaned_prompt, "resume esto");
    }

    #[test]
    fn parses_express_timers_and_rejects_unit_conversions() {
        assert_eq!(
            parse_express_timer("10m café"),
            Some(ExpressTimerSpec { total_secs: 600, label: "café".into() })
        );
        assert_eq!(
            parse_express_timer("1h30m reunión"),
            Some(ExpressTimerSpec { total_secs: 5400, label: "reunión".into() })
        );
        assert_eq!(
            parse_express_timer("timer 45s té"),
            Some(ExpressTimerSpec { total_secs: 45, label: "té".into() })
        );
        assert_eq!(parse_express_timer("10m a ft"), None);
        assert_eq!(parse_express_timer("10m to cm"), None);
        assert_eq!(parse_express_timer("0s"), None);
    }

    #[test]
    fn fuzzy_match_ranks_exact_prefix_word_and_subsequence() {
        let exact = fuzzy_match_score("notepad", "Notepad").unwrap();
        let pref = fuzzy_match_score("note", "Notepad").unwrap();
        let sub = fuzzy_match_score("vsc", "Visual Studio Code").unwrap();
        let ntpd = fuzzy_match_score("ntpd", "Notepad").unwrap();
        assert!(exact > pref);
        assert!(sub > 0);
        assert!(ntpd > 0);
        assert_eq!(fuzzy_match_score("zzz", "Notepad"), None);
    }
}
