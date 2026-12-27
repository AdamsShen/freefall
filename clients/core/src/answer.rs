use crate::lines::MAX_TYPE_CHARS;

fn is_format_control(character: char) -> bool {
    matches!(
        character as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// Text safe to type into a focused field: one line, with control and Unicode
/// format characters removed, whitespace collapsed, and the wire limit applied.
pub fn for_insert(text: &str) -> Option<String> {
    let clean = text
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|character| !character.is_control() && !is_format_control(*character))
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let bounded = clean.chars().take(MAX_TYPE_CHARS).collect::<String>();
    (!bounded.is_empty()).then_some(bounded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_text_is_one_safe_line() {
        assert_eq!(
            for_insert("The meeting is at 3 pm.\nBring the slides."),
            Some("The meeting is at 3 pm. Bring the slides.".into())
        );
        assert_eq!(
            for_insert("pay\u{202e}moc.evil \u{200b}now\u{1b}[2J\n\tok"),
            Some("paymoc.evil now[2J ok".into())
        );
        assert_eq!(for_insert("\u{200b}\u{202e}\u{0}"), None);
    }

    #[test]
    fn insert_text_matches_the_wire_limit() {
        let long = "x".repeat(MAX_TYPE_CHARS + 100);
        assert_eq!(
            for_insert(&long).map(|text| text.chars().count()),
            Some(MAX_TYPE_CHARS)
        );
    }
}
