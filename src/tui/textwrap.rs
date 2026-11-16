use crate::glyph::width;

/// Splits a word into chunks that fit within the given width.
pub fn wrap_word(word: &str, max: usize) -> Vec<String> {
    if max == 0 {
        return vec![word.to_string()];
    }
    let mut out = Vec::new();
    let (mut chunk, mut used) = (String::new(), 0);
    for c in word.chars() {
        let w = width(c.encode_utf8(&mut [0; 4]));
        if used + w > max && !chunk.is_empty() {
            out.push(std::mem::take(&mut chunk));
            used = 0;
        }
        chunk.push(c);
        used += w;
    }
    if !chunk.is_empty() {
        out.push(chunk);
    }
    out
}

/// Wraps a single line of text to the specified width, preserving words
/// where possible.
pub fn wrap_line(s: &str, max: usize) -> Vec<String> {
    if max == 0 {
        return vec![s.to_string()];
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in s.split_whitespace() {
        if !line.is_empty() && width(&line) + 1 + width(word) <= max {
            line.push(' ');
            line.push_str(word);
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if width(word) <= max {
            line = word.to_string();
        } else {
            lines.extend(wrap_word(word, max));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Wraps a multi-line string to the specified width. Existing line breaks
/// stay: each paragraph is wrapped on its own.
pub fn wrap_text(text: &str, max: usize) -> Vec<String> {
    let mut result = Vec::new();
    for para in text.split('\n') {
        let para = para.trim();
        if para.is_empty() {
            result.push(String::new()); // preserve empty lines
        } else {
            result.extend(wrap_line(para, max));
        }
    }
    result
}

/// Wraps a command for display without reflowing it: indentation and inner
/// spacing survive, and only the space a line breaks at is dropped.
pub fn wrap_script(text: &str, max: usize) -> Vec<String> {
    text.split('\n').flat_map(|line| wrap_script_line(line, max)).collect()
}

fn wrap_script_line(line: &str, max: usize) -> Vec<String> {
    if max == 0 || width(line) <= max {
        return vec![line.to_string()];
    }
    let mut lines = Vec::new();
    let mut cur = String::new();
    for tok in split_space_runs(line) {
        if width(&cur) + width(tok) <= max {
            cur.push_str(tok);
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        if tok.trim().is_empty() {
            continue;
        }
        let mut chunks = wrap_word(tok, max);
        cur = chunks.pop().unwrap_or_default();
        lines.extend(chunks);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Cuts s into alternating runs of spaces and non-spaces.
fn split_space_runs(s: &str) -> Vec<&str> {
    let mut toks = Vec::new();
    let mut start = 0;
    let bytes = s.as_bytes();
    for i in 1..=bytes.len() {
        if i == bytes.len() || (bytes[i] == b' ') != (bytes[i - 1] == b' ') {
            toks.push(&s[start..i]);
            start = i;
        }
    }
    toks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_text_keeps_paragraphs_and_words() {
        assert_eq!(wrap_text("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap_text("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(wrap_text("  spaced   out  ", 20), ["spaced out"]);
        assert_eq!(wrap_text("abcdefghij", 4), ["abcd", "efgh", "ij"], "a word wider than the line is cut");
        assert_eq!(wrap_text("ab abcdefgh", 4), ["ab", "abcd", "efgh"]);
        assert_eq!(wrap_text("", 5), [""]);
        assert_eq!(wrap_text("啸龙志啸", 4), ["啸龙", "志啸"], "wide characters count two cells");
        assert_eq!(wrap_line("x y", 0), ["x y"]);
    }

    #[test]
    fn wrap_script_does_not_reflow() {
        assert_eq!(wrap_script("  if x; then\n    echo  two", 40), ["  if x; then", "    echo  two"]);
        assert_eq!(wrap_script("echo one two three", 8), ["echo one", "two ", "three"], "the space a line breaks at is dropped");
        assert_eq!(wrap_script("    indented words here", 12), ["    indented", "words here"]);
        assert_eq!(wrap_script("aaaaaaaaaa", 4), ["aaaa", "aaaa", "aa"]);
        assert_eq!(split_space_runs("a  b c"), ["a", "  ", "b", " ", "c"]);
        for line in wrap_script("x=1;   y=\"long long string here\"; echo $x $y", 10) {
            assert!(width(&line) <= 10, "{line:?}");
        }
    }
}
