//! How rako writes someone else's text into a message: quoted, with its odd
//! characters escaped, so the message itself cannot steer the terminal. The
//! spelling is the one drako's messages use (Go's %q), so both tools say the
//! same thing about the same deck.

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

/// Reports whether a character draws something: a letter, mark, number,
/// punctuation, symbol, or the plain space.
pub fn is_print(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    matches!(
        c.general_category_group(),
        GeneralCategoryGroup::Letter
            | GeneralCategoryGroup::Mark
            | GeneralCategoryGroup::Number
            | GeneralCategoryGroup::Punctuation
            | GeneralCategoryGroup::Symbol
    )
}

/// s in double quotes; characters that do not draw are escaped.
pub fn quote(s: &str) -> String {
    quote_with(s, false)
}

/// Like quote, with every character outside ASCII escaped too.
pub fn quote_ascii(s: &str) -> String {
    quote_with(s, true)
}

fn quote_with(s: &str, ascii_only: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if is_print(c) && (!ascii_only || c.is_ascii()) => out.push(c),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push('"');
    out
}

/// The U+XXXX spelling of a character.
pub fn code_point(c: char) -> String {
    format!("U+{:04X}", c as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_escapes_what_does_not_draw() {
        assert_eq!(quote("plain"), "\"plain\"");
        assert_eq!(quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(quote("\x1b[2JHi"), "\"\\x1b[2JHi\"");
        assert_eq!(quote("x\u{202e}y\n"), "\"x\\u202ey\\n\"");
        assert_eq!(quote("啸 👩"), "\"啸 👩\"");
        assert_eq!(quote_ascii("é👩"), "\"\\u00e9\\U0001f469\"");
    }
}
