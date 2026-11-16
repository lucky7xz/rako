//! Shell colouring for the explain popup's command.

use super::paint::{Colour, Line, Paint};

// A fixed dracula-like palette. Only foreground colours are set; the popup
// background is the caller's.
pub const HL_COMMENT: Colour = Colour::Rgb(0x62, 0x72, 0xa4);
const HL_STRING: Colour = Colour::Rgb(0x50, 0xfa, 0x7b);
const HL_KEYWORD: Colour = Colour::Rgb(0xff, 0x79, 0xc6);
const HL_VARIABLE: Colour = Colour::Rgb(0x8b, 0xe9, 0xfd);
const HL_NUMBER: Colour = Colour::Rgb(0xff, 0xb8, 0x6c);

/// The shell control-flow words that are coloured. Builtins are left alone on
/// purpose, to keep the colouring quiet.
const SHELL_KEYWORDS: &[&str] =
    &["if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "select"];

/// One already-wrapped script line with shell syntax colouring, a background
/// space either side: the same width as an item drawn with its padding, which
/// the scrollbar's place relies on. Every input character is drawn exactly
/// once.
pub fn highlight_shell(line: &str, bg: Option<Colour>) -> Line {
    let base = Paint::default().on(bg);
    let mut out = Line::styled(" ", base);
    let mut emit = |s: String, colour: Option<Colour>| out.push(s, base.with_fg(colour));

    let r: Vec<char> = line.chars().collect();
    let n = r.len();
    let text = |from: usize, to: usize| r[from..to].iter().collect::<String>();
    let mut i = 0;
    while i < n {
        let c = r[i];
        let j = match c {
            // Comment: '#' at line start or after whitespace runs to end of line.
            '#' if i == 0 || is_space(r[i - 1]) => {
                emit(text(i, n), Some(HL_COMMENT));
                n
            }
            // Single-quoted string: no escapes inside single quotes.
            '\'' => {
                let mut j = i + 1;
                while j < n && r[j] != '\'' {
                    j += 1;
                }
                let j = (j + 1).min(n); // include the closing quote
                emit(text(i, j), Some(HL_STRING));
                j
            }
            // Double-quoted string: honour \" escapes; the whole run is one span.
            '"' => {
                let mut j = i + 1;
                while j < n {
                    if r[j] == '\\' && j + 1 < n {
                        j += 2;
                    } else if r[j] == '"' {
                        j += 1;
                        break;
                    } else {
                        j += 1;
                    }
                }
                emit(text(i, j), Some(HL_STRING));
                j
            }
            // Variable / command substitution.
            '$' if i + 1 < n => {
                let nx = r[i + 1];
                let j = if nx == '{' {
                    let mut j = i + 2;
                    while j < n && r[j] != '}' {
                        j += 1;
                    }
                    (j + 1).min(n) // include '}'
                } else if nx == '(' {
                    let (mut j, mut depth) = (i + 1, 0);
                    while j < n {
                        if r[j] == '(' {
                            depth += 1;
                        } else if r[j] == ')' {
                            depth -= 1;
                            if depth == 0 {
                                j += 1;
                                break;
                            }
                        }
                        j += 1;
                    }
                    j
                } else if is_special_var(nx) {
                    i + 2
                } else if nx.is_alphabetic() || nx == '_' {
                    let mut j = i + 1;
                    while j < n && is_word_char(r[j]) {
                        j += 1;
                    }
                    j
                } else {
                    i
                };
                if j == i {
                    emit(c.to_string(), None);
                    i + 1
                } else {
                    emit(text(i, j), Some(HL_VARIABLE));
                    j
                }
            }
            // Word: letters/underscore, extending over digits. Keyword or default.
            c if c.is_alphabetic() || c == '_' => {
                let mut j = i;
                while j < n && is_word_char(r[j]) {
                    j += 1;
                }
                let w = text(i, j);
                let colour = SHELL_KEYWORDS.contains(&w.as_str()).then_some(HL_KEYWORD);
                emit(w, colour);
                j
            }
            // Standalone number.
            c if c.is_numeric() => {
                let mut j = i;
                while j < n && (r[j].is_numeric() || r[j] == '.') {
                    j += 1;
                }
                emit(text(i, j), Some(HL_NUMBER));
                j
            }
            c => {
                emit(c.to_string(), None);
                i + 1
            }
        };
        i = j;
    }
    out.push(" ", base);
    out
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Reports whether c is a one-character special shell parameter ($?, $#, $@,
/// $*, $$, $!, $0-$9).
fn is_special_var(c: char) -> bool {
    matches!(c, '?' | '#' | '@' | '*' | '$' | '!') || c.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyph;

    fn coloured(line: &str, colour: Colour) -> Vec<String> {
        highlight_shell(line, None).0.into_iter().filter(|s| s.paint.fg == Some(colour)).map(|s| s.text).collect()
    }

    #[test]
    fn every_character_is_drawn_once_between_two_spaces() {
        for line in ["", "echo \"a $b\" 'c' # d", "for i in 1 2; do x=${y}; done", "weird $ \" unterminated", "$(a (b) c) $1 $? 10.5"] {
            let got = highlight_shell(line, None);
            assert_eq!(got.text(), format!(" {line} "));
            assert_eq!(got.width(), glyph::width(line) + 2);
        }
    }

    #[test]
    fn colours_what_it_recognises() {
        assert_eq!(coloured("echo hi # note", HL_COMMENT), ["# note"]);
        assert_eq!(coloured("a#b", HL_COMMENT), Vec::<String>::new(), "a # inside a word is not a comment");
        assert_eq!(coloured("echo 'it' \"a \\\" b\"", HL_STRING), ["'it'", "\"a \\\" b\""]);
        assert_eq!(coloured("if x; then y; fi; echo done_ok", HL_KEYWORD), ["if", "then", "fi"]);
        assert_eq!(coloured("$HOME ${x:-1} $(ls (a)) $? $1 $", HL_VARIABLE), ["$HOME", "${x:-1}", "$(ls (a))", "$?", "$1"]);
        assert_eq!(coloured("sleep 10 0.5 a1", HL_NUMBER), ["10", "0.5"]);
    }

    #[test]
    fn everything_carries_the_background() {
        let bg = Colour::hex("#1a1a1a");
        assert!(highlight_shell("echo $x", bg).0.iter().all(|s| s.paint.bg == bg));
    }
}
