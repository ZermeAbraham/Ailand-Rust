//! Zero-latency, 100% offline heuristic detector for non-Spanish clipboard text.
//! Flags common foreign scripts (Japanese, Chinese, Korean, Cyrillic, Arabic, Greek, Hebrew)
//! and Latin-script prose (English, French, German, Portuguese, Italian) while avoiding
//! false positives on Spanish text, code snippets, logs, URLs, and file paths.

use crate::theme::ColorRgba;

use super::{SmartClipAction, SmartClipSuggestion};

const SPANISH_STOPWORDS: &[&str] = &[
    "el", "la", "los", "las", "un", "una", "unos", "unas", "de", "del", "al", "que", "por",
    "para", "con", "sin", "como", "pero", "más", "mas", "muy", "también", "tambien", "está",
    "esta", "están", "este", "esto", "estos", "estas", "ese", "esa", "eso", "son", "ser", "estar",
    "hacer", "puede", "pueden", "tiene", "tienen", "cuando", "donde", "porque", "todos", "todas",
    "sobre", "entre", "hacia", "desde", "aquí", "aqui", "ahora", "hola", "gracias", "buenos",
    "buenas", "archivo", "ventana", "sistema", "nos", "sus", "ese", "esos", "esas", "nuestro",
    "nuestra", "otro", "otra", "después", "antes", "hasta", "mientras", "todo", "toda", "si",
    "solo", "sólo", "ya", "fue", "hay", "era",
];

const ENGLISH_STOPWORDS: &[&str] = &[
    "the", "and", "with", "that", "this", "these", "those", "from", "have", "has", "had", "are",
    "was", "were", "been", "will", "would", "could", "should", "what", "when", "where", "which",
    "while", "there", "their", "they", "them", "about", "into", "your", "you", "our", "not",
    "but", "for", "can", "how", "why", "who", "please", "thank", "thanks", "hello", "welcome",
    "settings", "download", "update", "error", "warning", "don't", "doesn't", "didn't", "can't",
    "won't", "isn't", "aren't", "it's", "i'm", "you're", "we're", "they're", "i've", "we've",
    "you've", "shouldn't", "couldn't", "wouldn't", "just", "very", "more", "some", "also", "only",
    "because", "before", "after", "between", "through", "during", "without", "again", "always",
    "never", "does", "did", "doing", "get", "got", "need", "needs", "make", "know", "think",
    "want", "time", "work", "first", "new", "good", "great", "right", "now", "here", "out",
];

const ENGLISH_STRONG_SINGLE: &[&str] = &[
    "the", "please", "thank", "thanks", "hello", "welcome", "don't", "doesn't", "didn't",
    "can't", "won't", "isn't", "aren't", "it's", "i'm", "you're", "we're", "they're", "what",
    "how", "why", "where", "which", "would", "should", "could", "your", "their",
];

const FRENCH_STOPWORDS: &[&str] = &[
    "les", "des", "une", "dans", "avec", "pour", "est", "sont", "mais", "nous", "vous", "cette",
    "bonjour", "merci", "pas", "sur", "tout", "tous", "plus", "bien", "très", "être", "avoir",
    "comme", "chez", "sans", "aussi", "après", "avant", "mon", "ton", "son",
];

const FRENCH_STRONG_SINGLE: &[&str] = &["bonjour", "merci", "avec", "pour", "nous", "vous", "dans", "cette"];

const GERMAN_STOPWORDS: &[&str] = &[
    "der", "die", "das", "und", "nicht", "ist", "mit", "für", "auf", "ein", "eine", "danke",
    "bitte", "ich", "sie", "wir", "ihr", "aber", "oder", "auch", "noch", "sind", "war", "haben",
    "werden", "kann", "wie", "was", "wenn", "nach", "bei", "aus", "von", "dem", "den", "des",
];

const GERMAN_STRONG_SINGLE: &[&str] = &["danke", "bitte", "nicht", "und", "aber", "oder", "ich", "für"];

const PORTUGUESE_STOPWORDS: &[&str] = &[
    "não", "você", "vocês", "está", "são", "isso", "muito", "também", "obrigado", "obrigada",
    "com", "uma", "para", "por", "mais", "como", "mas", "dos", "das", "nos", "nas", "aqui",
    "agora", "fazer", "pode", "tudo", "bom", "boa", "olá", "seu", "sua", "esse", "essa",
];

const PORTUGUESE_STRONG_SINGLE: &[&str] = &["não", "você", "vocês", "são", "obrigado", "obrigada", "muito"];

const ITALIAN_STOPWORDS: &[&str] = &[
    "non", "per", "sono", "della", "dello", "degli", "delle", "questo", "questa", "anche",
    "grazie", "ciao", "che", "con", "una", "molto", "tutto", "tutti", "come", "dove", "quando",
    "perché", "bene", "essere", "avere", "può", "siamo", "gli",
];

const ITALIAN_STRONG_SINGLE: &[&str] = &["grazie", "ciao", "della", "questo", "questa", "anche", "perché"];

fn looks_like_code(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    for prefix in [
        "http://", "https://", "ftp://", "mailto:", "file://", "fn ", "pub ", "let ", "const ",
        "var ", "struct ", "impl ", "enum ", "trait ", "import ", "export ", "from ", "function ",
        "class ", "def ", "return ", "select ", "insert ", "update ", "delete ", "#include",
        "#!/", "cargo ", "git ", "npm ", "pnpm ", "python ", "powershell ", "c:\\", "d:\\",
        "e:\\", "\\\\",
    ] {
        if low.starts_with(prefix) {
            return true;
        }
    }
    let total = trimmed.chars().count().max(1);
    let mut code_syms = 0usize;
    let mut has_code_pair = false;
    for tok in ["=>", "->", "::", "==", "!=", "<=", ">=", "&&", "||", "/*", "*/", "//", "();", "{}", "[]"] {
        if trimmed.contains(tok) {
            has_code_pair = true;
            break;
        }
    }
    if has_code_pair {
        return true;
    }
    for ch in trimmed.chars() {
        if matches!(ch, '{' | '}' | ';' | '[' | ']' | '<' | '>' | '=' | '_' | '\\' | '|' | '`' | '~' | '$') {
            code_syms += 1;
        }
    }
    // Reject text with heavy code punctuation or many slashes/equals relative to length.
    if code_syms >= 3 || (code_syms * 100 / total >= 7) {
        return true;
    }
    // Also reject snake_case / camelCase identifier-heavy tokens or key:value JSON-like lines.
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2 {
        let code_like_words = words
            .iter()
            .filter(|w| {
                w.contains('_')
                    || w.contains("::")
                    || w.contains("()")
                    || (w.contains('/') && !w.ends_with('.'))
            })
            .count();
        if code_like_words * 2 >= words.len() {
            return true;
        }
    }
    false
}

fn detect_non_latin_script(s: &str) -> Option<&'static str> {
    let (mut kana, mut han, mut hangul, mut cyrillic, mut arabic, mut greek, mut hebrew) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for ch in s.chars() {
        let cp = ch as u32;
        match cp {
            0x3040..=0x30FF | 0x31F0..=0x31FF => kana += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => hangul += 1,
            0x0400..=0x04FF => cyrillic += 1,
            0x0600..=0x06FF | 0x0750..=0x077F => arabic += 1,
            0x0370..=0x03FF => greek += 1,
            0x0590..=0x05FF => hebrew += 1,
            _ => {}
        }
    }
    let total_non_latin = kana + han + hangul + cyrillic + arabic + greek + hebrew;
    if total_non_latin < 3 {
        return None;
    }
    if kana >= 1 && (kana + han) >= 3 {
        Some("japonés")
    } else if hangul >= 3 {
        Some("coreano")
    } else if han >= 3 {
        Some("chino")
    } else if cyrillic >= 3 {
        Some("ruso")
    } else if arabic >= 3 {
        Some("árabe")
    } else if hebrew >= 3 {
        Some("hebreo")
    } else if greek >= 3 {
        Some("griego")
    } else {
        None
    }
}

fn tokenize_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_alphabetic() || (matches!(ch, '\'' | '\u{2019}') && !cur.is_empty()) {
            let mapped = if ch == '\u{2019}' { '\'' } else { ch };
            for lc in mapped.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            let trimmed = cur.trim_matches('\'');
            if !trimmed.is_empty() {
                words.push(trimmed.to_string());
            }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        let trimmed = cur.trim_matches('\'');
        if !trimmed.is_empty() {
            words.push(trimmed.to_string());
        }
    }
    words
}

fn count_hits(words: &[String], set: &[&str]) -> usize {
    words.iter().filter(|w| set.contains(&w.as_str())).count()
}

fn has_any(words: &[String], set: &[&str]) -> bool {
    words.iter().any(|w| set.contains(&w.as_str()))
}

fn make_translation_suggestion(lang_name: &str, original: &str) -> SmartClipSuggestion {
    let single_line: String = original.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview: String = single_line.chars().take(42).collect();
    if single_line.chars().count() > 42 {
        preview.push('…');
    }
    SmartClipSuggestion {
        title: format!("Texto en {lang_name}"),
        subtitle: preview,
        action_label: String::from("Traducir"),
        action: SmartClipAction::TranslateToSpanish(original.to_string()),
        accent: ColorRgba::from_hex(0x38BDF8, 1.0),
        swatch: None,
    }
}

pub(super) fn detect_non_spanish_text(s: &str) -> Option<SmartClipSuggestion> {
    let char_count = s.chars().count();
    if char_count > 1_500 || looks_like_code(s) {
        return None;
    }

    if let Some(script_lang) = detect_non_latin_script(s) {
        if char_count >= 4 {
            return Some(make_translation_suggestion(script_lang, s));
        }
        return None;
    }

    if char_count < 8 {
        return None;
    }
    // Unmistakable Spanish punctuation / letter markers.
    if s.contains(['¿', '¡', 'ñ', 'Ñ']) {
        return None;
    }
    let words = tokenize_words(s);
    if words.len() < 2 {
        return None;
    }

    let es_hits = count_hits(&words, SPANISH_STOPWORDS);
    let has_es_accent = s.contains(['á', 'é', 'í', 'ó', 'ú', 'ü', 'Á', 'É', 'Í', 'Ó', 'Ú', 'Ü']);
    // Avoid Portuguese false rejection when unmistakable PT diacritics exist.
    let has_pt_marker = s.contains(['ã', 'õ', 'ç', 'Ã', 'Õ', 'Ç', 'ê', 'Ê']) || has_any(&words, PORTUGUESE_STRONG_SINGLE);
    if has_es_accent && es_hits >= 1 && !has_pt_marker {
        return None;
    }

    let candidates: [(&str, usize, bool); 5] = [
        ("inglés", count_hits(&words, ENGLISH_STOPWORDS), has_any(&words, ENGLISH_STRONG_SINGLE)),
        ("portugués", count_hits(&words, PORTUGUESE_STOPWORDS), has_any(&words, PORTUGUESE_STRONG_SINGLE)),
        ("francés", count_hits(&words, FRENCH_STOPWORDS), has_any(&words, FRENCH_STRONG_SINGLE)),
        ("alemán", count_hits(&words, GERMAN_STOPWORDS), has_any(&words, GERMAN_STRONG_SINGLE)),
        ("italiano", count_hits(&words, ITALIAN_STOPWORDS), has_any(&words, ITALIAN_STRONG_SINGLE)),
    ];

    let mut best: Option<(&str, usize, bool)> = None;
    for cand in candidates {
        if cand.1 == 0 {
            continue;
        }
        if best.is_none_or(|b| cand.1 > b.1 || (cand.1 == b.1 && cand.2 && !b.2)) {
            best = Some(cand);
        }
    }
    let (lang, hits, has_strong) = best?;

    let enough_hits = hits >= 2 || (words.len() <= 5 && hits >= 1 && has_strong);
    if !enough_hits {
        return None;
    }
    let spanish_ok = if words.len() <= 8 {
        es_hits == 0
    } else {
        hits > es_hits.saturating_mul(2)
    };
    if !spanish_ok {
        return None;
    }
    // Portuguese without distinctive PT markers overlaps heavily with Spanish.
    if lang == "portugués" && !has_pt_marker {
        return None;
    }

    Some(make_translation_suggestion(lang, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_english_other_languages_and_scripts() {
        let en = detect_non_spanish_text("Please make sure your settings are updated before restarting the app.")
            .expect("english sentence");
        assert_eq!(en.title, "Texto en inglés");
        assert_eq!(en.action_label, "Traducir");
        assert!(matches!(en.action, SmartClipAction::TranslateToSpanish(_)));

        let en_short = detect_non_spanish_text("Hello world, thank you").expect("short english");
        assert_eq!(en_short.title, "Texto en inglés");

        let fr = detect_non_spanish_text("Bonjour, merci beaucoup pour votre aide dans cette tâche.")
            .expect("french");
        assert_eq!(fr.title, "Texto en francés");

        let de = detect_non_spanish_text("Danke für die schnelle Antwort und die Hilfe.")
            .expect("german");
        assert_eq!(de.title, "Texto en alemán");

        let pt = detect_non_spanish_text("Não consigo abrir isso agora, você pode verificar?")
            .expect("portuguese");
        assert_eq!(pt.title, "Texto en portugués");

        let jp = detect_non_spanish_text("こんにちは世界").expect("japanese");
        assert_eq!(jp.title, "Texto en japonés");

        let ru = detect_non_spanish_text("Привет, как дела сегодня?").expect("russian");
        assert_eq!(ru.title, "Texto en ruso");
    }

    #[test]
    fn avoids_false_positives_on_spanish_and_code() {
        assert!(detect_non_spanish_text("El borrow checker en Rust funciona excelente.").is_none());
        assert!(detect_non_spanish_text("Hola, ¿cómo estás? Gracias por tu ayuda hoy.").is_none());
        assert!(detect_non_spanish_text("La aplicación se actualizó correctamente.").is_none());
        assert!(detect_non_spanish_text("fn main() { let x = 1; println!(\"{x}\"); }").is_none());
        assert!(detect_non_spanish_text("const result = await fetch('/api/users');").is_none());
        assert!(detect_non_spanish_text("SELECT id, name FROM downloads WHERE state = 0").is_none());
        assert!(detect_non_spanish_text("my_snake_case_var another_var_name").is_none());
    }
}
