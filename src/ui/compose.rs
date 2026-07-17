//! Block composition helpers: the lipgloss-style joins drako's views are
//! built from, on top of ratatui's Line/Span. A Block is a list of styled
//! lines; joins pad with plain spaces so relative alignment is preserved.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub type Block = Vec<Line<'static>>;

/// Display width of one line (sum of span widths).
pub fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|s| s.content.as_ref().width()).sum()
}

/// Widest line of a block.
pub fn block_width(block: &[Line]) -> usize {
    block.iter().map(line_width).max().unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq)]
pub enum HAlign {
    Left,
    Center,
}

/// A single-span line.
pub fn styled(text: impl Into<String>, style: Style) -> Line<'static> {
    Line::from(Span::styled(text.into(), style))
}

pub fn plain(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::raw(text.into()))
}

/// Append spans of `b` to `a`.
pub fn concat_lines(mut a: Line<'static>, b: Line<'static>) -> Line<'static> {
    a.spans.extend(b.spans);
    a
}

/// Pad a line with spaces to `width` under the given alignment. `fill`
/// styles the padding (popups fill with their background color).
pub fn pad_line(mut line: Line<'static>, width: usize, align: HAlign, fill: Style) -> Line<'static> {
    let w = line_width(&line);
    if w >= width {
        return line;
    }
    let missing = width - w;
    match align {
        HAlign::Left => line.spans.push(Span::styled(" ".repeat(missing), fill)),
        HAlign::Center => {
            let left = missing / 2;
            let right = missing - left;
            line.spans.insert(0, Span::styled(" ".repeat(left), fill));
            line.spans.push(Span::styled(" ".repeat(right), fill));
        }
    }
    line
}

/// Join blocks horizontally, top-aligned (lipgloss.JoinHorizontal(Top)):
/// shorter blocks are padded with blank lines below; every block keeps its
/// own width.
pub fn join_horizontal_top(blocks: Vec<Block>) -> Block {
    let height = blocks.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = blocks.iter().map(|b| block_width(b)).collect();
    let mut out: Block = Vec::with_capacity(height);
    for row in 0..height {
        let mut line = Line::default();
        for (b, w) in blocks.iter().zip(&widths) {
            let piece = b.get(row).cloned().unwrap_or_default();
            let piece = pad_line(piece, *w, HAlign::Left, Style::default());
            line = concat_lines(line, piece);
        }
        out.push(line);
    }
    out
}

/// Join blocks vertically (lipgloss.JoinVertical): lines of narrower blocks
/// are aligned within the joined width.
pub fn join_vertical(align: HAlign, blocks: Vec<Block>) -> Block {
    let width = blocks.iter().map(|b| block_width(b)).max().unwrap_or(0);
    let mut out = Vec::new();
    for b in blocks {
        for line in b {
            out.push(pad_line(line, width, align, Style::default()));
        }
    }
    out
}

/// Render a block to a plain string (tests and debugging).
pub fn to_string(block: &[Line]) -> String {
    block
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Truncate to a max display width, appending `tail` when clipped.
pub fn truncate_text(s: &str, max_width: usize, tail: &str) -> String {
    crate::cli::truncate_width(s, max_width, tail)
}

/// Word-wrap text to `width` display columns, preserving explicit newlines.
/// Long words are hard-broken.
pub fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut current = String::new();
        let mut current_w = 0;
        for word in para.split(' ') {
            let mut word = word.to_string();
            // Hard-break words longer than the width.
            while word.as_str().width() > width {
                if current_w > 0 {
                    out.push(std::mem::take(&mut current));
                    current_w = 0;
                }
                let mut taken = String::new();
                let mut w = 0;
                for c in word.chars() {
                    let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
                    if w + cw > width {
                        break;
                    }
                    taken.push(c);
                    w += cw;
                }
                out.push(taken.clone());
                word = word[taken.len()..].to_string();
            }
            let need = word.as_str().width() + usize::from(current_w > 0);
            if current_w + need > width && current_w > 0 {
                out.push(std::mem::take(&mut current));
                current_w = 0;
            }
            if current_w > 0 {
                current.push(' ');
                current_w += 1;
            }
            current.push_str(&word);
            current_w += word.as_str().width();
        }
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(lines: &[&str]) -> Block {
        lines.iter().map(|l| plain(*l)).collect()
    }

    #[test]
    fn horizontal_join_pads_widths_and_heights() {
        let joined = join_horizontal_top(vec![block(&["aa", "b"]), block(&["XYZ"])]);
        assert_eq!(to_string(&joined), "aaXYZ\nb    ");
    }

    #[test]
    fn vertical_join_centers() {
        let joined = join_vertical(HAlign::Center, vec![block(&["wide line"]), block(&["x"])]);
        assert_eq!(to_string(&joined), "wide line\n    x    ");
    }

    #[test]
    fn wrapping_preserves_newlines_and_breaks_words() {
        assert_eq!(wrap_text("a b c", 3), vec!["a b", "c"]);
        assert_eq!(wrap_text("one\ntwo", 10), vec!["one", "two"]);
        assert_eq!(wrap_text("abcdef", 4), vec!["abcd", "ef"]);
    }
}
