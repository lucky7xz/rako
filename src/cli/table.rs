use std::io::Write;

use crate::glyph;

/// Shows control characters as visible escapes (\x1b), so text from a deck
/// can't drive the terminal, and leaves out what terminals draw at different
/// widths (glyph::clean), so the borders line up. Newlines and tabs pass
/// through.
pub(super) fn safe_text(s: &str) -> String {
    let unsafe_char = |c: char| c.is_control() && c != '\n' && c != '\t';
    if !s.contains(unsafe_char) {
        return glyph::clean(s);
    }
    let escaped: String =
        s.chars().map(|c| if unsafe_char(c) { format!("\\x{:02x}", c as u32) } else { c.to_string() }).collect();
    glyph::clean(&escaped)
}

/// Writes headers and rows as a box-drawing grid to out. Columns are
/// left-aligned and sized to the widest cell, measured in terminal cells
/// rather than characters or bytes, so emoji and CJK content align: the same
/// width opinion the TUI uses. Rows shorter than the header are padded with
/// blanks; cells beyond the header count are ignored.
pub(super) fn table(out: &mut dyn Write, headers: &[&str], rows: &[Vec<String>]) {
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| safe_text(c)).collect()).collect();

    // Column widths: start from the headers, then grow to the widest cell.
    let mut widths: Vec<usize> = headers.iter().map(|h| glyph::width(h)).collect();
    for r in &rows {
        for (w, cell) in widths.iter_mut().zip(r) {
            *w = (*w).max(glyph::width(cell));
        }
    }

    // A horizontal rule with the given corner/junction pieces.
    let bar = |left: &str, mid: &str, right: &str| {
        let parts: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        format!("{left}{}{right}\n", parts.join(mid))
    };
    // One content line, padded to the column count.
    let line = |cells: &mut dyn Iterator<Item = &str>| {
        let mut b = String::from("│");
        for w in &widths {
            let cell = cells.next().unwrap_or("");
            b.push_str(&format!(" {cell}{} │", " ".repeat(w.saturating_sub(glyph::width(cell)))));
        }
        b + "\n"
    };

    let mut text = bar("┌", "┬", "┐");
    text.push_str(&line(&mut headers.iter().copied()));
    text.push_str(&bar("├", "┼", "┤"));
    for r in &rows {
        text.push_str(&line(&mut r.iter().map(String::as_str)));
    }
    text.push_str(&bar("└", "┴", "┘"));
    let _ = out.write_all(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(headers: &[&str], rows: &[&[&str]]) -> String {
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect();
        let mut out = Vec::new();
        table(&mut out, headers, &rows);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn box_drawing() {
        let got = render(&["A", "Name"], &[&["1", "x"], &["22"], &["3", "yy", "ignored"]]);
        assert_eq!(
            got,
            "┌────┬──────┐\n│ A  │ Name │\n├────┼──────┤\n│ 1  │ x    │\n│ 22 │      │\n│ 3  │ yy   │\n└────┴──────┘\n"
        );
    }

    // Columns are measured in cells, so wide characters keep the borders in line.
    #[test]
    fn wide_characters_align() {
        let got = render(&["N"], &[&["啸龙"], &["ab"]]);
        let widths: Vec<usize> = got.lines().map(glyph::width).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{got}");
    }

    // Text from a deck cannot drive the terminal from a table.
    #[test]
    fn safe_text_shows_controls() {
        assert_eq!(safe_text("ls\x1b[2J"), "ls\\x1b[2J");
        assert_eq!(safe_text("a\rb"), "a\\x0db");
        assert_eq!(safe_text("two\nlines\tok"), "two\nlines\tok");
        assert_eq!(safe_text("\u{26a0}\u{fe0f}"), "\u{26a0}");
        assert!(!render(&["H"], &[&["x\x1b[31m"]]).contains('\x1b'));
    }
}
