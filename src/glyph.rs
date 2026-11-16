//! rako's rules for text it puts on the screen that someone else wrote: deck
//! labels, and file and folder names. Such text is data. It may not steer the
//! terminal (check), and rako draws it only in a form every terminal gives
//! the same width (clean).

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

use crate::text::code_point;

/// Reports the first character in s that would steer the terminal: a control
/// character other than line break and tab (ESC starts the terminal's own
/// commands), or a mark that reverses the direction of the text around it.
pub fn check(s: &str) -> Result<(), String> {
    match s.chars().find(|&c| steers(c)) {
        Some(c) => Err(format!("contains {}, a character that steers the terminal", code_point(c))),
        None => Ok(()),
    }
}

/// Reports why name cannot be a name rako draws and you type, such as a
/// deck's file name: it steers the terminal (check), or it holds an invisible
/// character rako would leave out when drawing it, so what you see is not
/// what you would have to type.
pub fn check_name(name: &str) -> Result<(), String> {
    check(name)?;
    match name.chars().find(|&c| invisible(c)) {
        Some(c) => Err(format!("contains {}, which rako does not draw as written", code_point(c))),
        None => Ok(()),
    }
}

/// s as rako draws it. A character that would steer the terminal becomes
/// U+FFFD. The invisible characters terminals disagree about are dropped:
/// joiners, variation selectors and other format characters. A joined emoji
/// (woman, joiner, school) comes out as its two parts, which every terminal
/// draws at the same width.
pub fn clean(s: &str) -> String {
    if !s.chars().any(|c| steers(c) || invisible(c)) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if steers(c) {
            out.push(char::REPLACEMENT_CHARACTER);
        } else if !invisible(c) {
            out.push(c);
        }
    }
    out
}

/// s as rako draws it on one line: clean, with every line break and tab drawn
/// as a space. A cell name or a folder name is one label on one row; a line
/// break in it would draw a second row that is not a second thing.
pub fn label(s: &str) -> String {
    clean(s).chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect()
}

/// How many terminal cells s takes on one line.
pub fn width(s: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(s)
}

/// s cut to at most max cells, ending in tail when anything was cut.
pub fn truncate(s: &str, max: usize, tail: &str) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let Some(room) = max.checked_sub(width(tail)) else {
        return String::new();
    };
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        out.push(c);
    }
    out + tail
}

fn steers(c: char) -> bool {
    if c == '\n' || c == '\t' {
        return false;
    }
    c.is_control() || bidi_control(c)
}

fn bidi_control(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn invisible(c: char) -> bool {
    c.general_category() == GeneralCategory::Format || variation_selector(c)
}

fn variation_selector(c: char) -> bool {
    matches!(c, '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

#[cfg(test)]
mod tests {
    use super::*;

    // Escapes only: this file must not itself hold the characters it is about.

    #[test]
    fn check_accepts_text_and_names_what_steers() {
        for s in [
            "",
            "Health Check",
            "\u{1fa7a} Health",
            "\u{5578}\u{9f99}\u{5fd7}",
            "\u{250f}\u{2501}\u{252b} \u{2718}",
            "two\nlines\tand a tab",
            "\u{26a0}\u{fe0f} \u{1f469}\u{200d}\u{1f3eb}",
        ] {
            assert_eq!(check(s), Ok(()), "check({s:?})");
        }
        for (s, want) in [
            ("ls\x1b[2J", "U+001B"),
            ("over\rwrite", "U+000D"),
            ("del\x7f", "U+007F"),
            ("c1\u{9b}", "U+009B"),
            ("rm \u{202e}-rf", "U+202E"),
            ("isolate\u{2066}x", "U+2066"),
            ("left mark\u{200e}", "U+200E"),
        ] {
            let err = check(s).expect_err(s);
            assert!(err.contains(want), "check({s:?}) = {err}, want an error naming {want}");
        }
    }

    #[test]
    fn clean_drops_and_replaces() {
        for (input, want) in [
            ("Health Check", "Health Check"),
            ("\u{1f469}\u{200d}\u{1f3eb} Grown-ups", "\u{1f469}\u{1f3eb} Grown-ups"),
            ("\u{26a0}\u{fe0f} careful", "\u{26a0} careful"),
            ("zero\u{200b}width", "zerowidth"),
            ("soft\u{ad}hyphen", "softhyphen"),
            ("ls\x1b[2J", "ls\u{fffd}[2J"),
            ("rm \u{202e}-rf", "rm \u{fffd}-rf"),
            ("two\nlines\tkept", "two\nlines\tkept"),
            (
                "\u{5578} \u{250f}\u{2501} \u{2718} \u{1f1eb}\u{1f1f7} \u{22ee}",
                "\u{5578} \u{250f}\u{2501} \u{2718} \u{1f1eb}\u{1f1f7} \u{22ee}",
            ),
        ] {
            assert_eq!(clean(input), want, "clean({input:?})");
        }
    }

    // What clean gives back, check accepts: drawing never reintroduces a
    // character that steers the terminal.
    #[test]
    fn clean_passes_check() {
        for s in ["\x1b]52;c;ZWNobw==\x07", "\u{202e}\u{2066}\x00\x1b", "a\u{200d}\u{fe0f}b"] {
            assert_eq!(check(&clean(s)), Ok(()), "{s:?}");
        }
    }

    #[test]
    fn check_name_refuses_what_is_not_drawn_as_written() {
        for ok in ["work.profile.toml", "\u{1f409} dragon.profile.toml", "\u{5578}\u{9f99}.profile.toml"] {
            assert_eq!(check_name(ok), Ok(()));
        }
        for (name, want) in [
            ("ops\u{26a0}\u{fe0f}.profile.toml", "U+FE0F, which rako does not draw as written"),
            ("team\u{1f469}\u{200d}\u{1f4bb}.profile.toml", "U+200D, which rako does not draw as written"),
            ("x\x1b]52;c;eA==.profile.toml", "U+001B, a character that steers the terminal"),
        ] {
            let err = check_name(name).expect_err(name);
            assert!(err.contains(want), "check_name({name:?}) = {err}, want {want}");
        }
    }

    #[test]
    fn width_and_truncate_count_cells() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("\u{5578}\u{9f99}"), 4);
        assert_eq!(truncate("hello", 5, "\u{2026}"), "hello");
        assert_eq!(truncate("hello world", 5, "\u{2026}"), "hell\u{2026}");
        assert_eq!(truncate("\u{5578}\u{9f99}\u{5fd7}", 5, "\u{2026}"), "\u{5578}\u{9f99}\u{2026}");
        assert_eq!(truncate("hello", 0, "\u{2026}"), "");
        assert_eq!(truncate("hello", 3, ""), "hel");
    }

    // A label is one line: line breaks and tabs are drawn as spaces.
    #[test]
    fn label_is_one_line() {
        for (input, want) in
            [("plain", "plain"), ("two\nlines", "two lines"), ("tab\there", "tab here"), ("a\u{200d}b\nc", "ab c")]
        {
            assert_eq!(label(input), want);
            assert!(!label(input).contains(['\n', '\t']));
        }
    }
}
