use std::collections::HashMap;

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '\'' | '’' | '\u{301}')
}

pub(crate) fn parse(text: &str) -> Result<HashMap<String, &str>, &'static str> {
    let bad = "Invalid pronunciation list";
    if text.chars().count() > 4096 {
        return Err(bad);
    }
    let mut entries = HashMap::new();
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let (key, value) = line.split_once('=').ok_or(bad)?;
        let key = key.trim().to_lowercase();
        let value = value.trim();
        if key.is_empty()
            || !key.chars().all(word)
            || !key.chars().any(char::is_alphanumeric)
            || value.is_empty()
            || !value.chars().all(|c| word(c) || c == ' ')
            || value.chars().count() > 80
            || entries.insert(key, value).is_some()
        {
            return Err(bad);
        }
    }
    Ok(entries)
}

pub(super) fn speak(text: String, lexicon: &str) -> Option<String> {
    if text.chars().count() > 1500 {
        return None;
    }
    let words = parse(lexicon).unwrap_or_default();
    if words.is_empty() {
        return Some(text);
    }
    let mut result = String::with_capacity(text.len());
    let mut start = 0;
    for (i, boundary) in text
        .match_indices(|c| !word(c))
        .chain(std::iter::once((text.len(), "")))
    {
        let token = &text[start..i];
        result.push_str(words.get(&token.to_lowercase()).copied().unwrap_or(token));
        result.push_str(boundary);
        start = i + boundary.len();
    }
    (result.chars().count() <= 1500).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_names_match_whole_words_only_and_do_not_cascade() {
        let text = "«Aryn!» Арин, аринка. Сэр-Рой.";
        let words = "aryn = Арин\nАрин = Арэн\nсэр-рой = Сэр Рой";
        assert_eq!(
            speak(text.into(), words).unwrap(),
            "«Арин!» Арэн, аринка. Сэр Рой."
        );
    }

    #[test]
    fn malformed_or_unsafe_rules_are_rejected() {
        for rules in ["A", "A=", "A=B\na=C", "A=[sigh]", "A=<|text_end|>"] {
            assert!(parse(rules).is_err());
        }
    }
}
