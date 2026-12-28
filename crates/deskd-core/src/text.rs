//! Text from other programs, devices and networks.

/// Make text chosen by others safe to show on one line.
pub fn clean(text: &str) -> String {
    // Line separators, and marks that reorder the text around them.
    let unsafe_char = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    text.replace(unsafe_char, " ").trim().to_owned()
}

/// Whether text contains every word of search, ignoring case.
pub fn has_words(text: &str, search: &str) -> bool {
    let text = text.to_lowercase();
    search
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// The part after the last slash.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_control_characters() {
        assert_eq!(clean("a\nb\x1b"), "a b");
        // Can reorder the text around them.
        assert_eq!(clean("a\u{202e}b\u{2028}c"), "a b c");
        assert_eq!(clean(" Köln 東京 "), "Köln 東京");
    }

    #[test]
    fn finds_every_word() {
        assert!(has_words("Mouse & Trackpad", "PAD mouse"));
        assert!(!has_words("Mouse", "mouse x"));
        assert!(has_words("Mouse", ""));
    }
}
