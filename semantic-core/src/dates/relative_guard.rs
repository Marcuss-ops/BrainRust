use super::tokenize;

/// True when an article-led noun phrase follows the relative phrase without
/// its own predicate ("five years after a song"). When the word after the noun
/// is content rather than a function word, the phrase starts a new clause
/// ("tre anni dopo lo stadio chiuse") and the relative keeps its anchor.
pub(super) fn has_nominal_complement_after(source: &str, end: usize, language: &str) -> bool {
    let preceding = source.get(..end).unwrap_or("").to_lowercase();
    if preceding.trim_end().ends_with("to the day after") {
        return false;
    }
    let Some(rest) = source.get(end..) else {
        return false;
    };
    let rest = rest.trim_start();
    if rest
        .chars()
        .next()
        .is_some_and(|character| matches!(character, ',' | ';' | ':' | '—' | '–'))
    {
        return false;
    }
    let articles: &[&str] = if language.starts_with("en") {
        &[
            "a", "an", "the", "this", "that", "his", "her", "their", "its",
        ]
    } else if language.starts_with("it") {
        &[
            "un", "uno", "una", "un'", "il", "lo", "la", "i", "gli", "le", "l'", "del", "dello",
            "della", "dei", "degli", "delle", "di",
        ]
    } else {
        &[
            "a", "an", "the", "un", "une", "el", "la", "los", "las", "les", "del", "de",
        ]
    };
    let words = tokenize(rest);
    let Some(first) = words.first() else {
        return false;
    };
    let token = rest[first.start..first.end].to_lowercase();
    if !articles.contains(&token.as_str()) {
        return false;
    }
    if let Some(following) = words.get(2) {
        let word = rest[following.start..following.end].to_lowercase();
        let function_word =
            crate::language_packs::get(language).is_some_and(|pack| pack.is_function_word(&word));
        if !function_word && !articles.contains(&word.as_str()) {
            return false;
        }
    }
    true
}
