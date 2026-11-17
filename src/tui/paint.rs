//! Text as rako draws it: lines made of spans, each span a string and how it
//! is painted. Layout (joining, padding, boxes, floating one block over
//! another) works on these values, never on strings with terminal codes in
//! them, so a width is always the width of what is seen.

use crate::glyph;

/// A colour a theme or rako names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    Rgb(u8, u8, u8),
    /// One of the terminal's 256 numbered colours.
    Indexed(u8),
}

impl Colour {
    /// A "#RRGGBB" colour; None for anything else, which then draws in the
    /// terminal's own colour.
    pub fn hex(s: &str) -> Option<Colour> {
        crate::settings::hex_rgb(s).map(|[r, g, b]| Colour::Rgb(r, g, b))
    }
}

/// How a span is painted. The default paints nothing: the terminal's own
/// text colour on its own background.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Paint {
    pub fg: Option<Colour>,
    pub bg: Option<Colour>,
    pub bold: bool,
    pub underline: bool,
}

impl Paint {
    pub fn fg(colour: Option<Colour>) -> Paint {
        Paint { fg: colour, ..Paint::default() }
    }

    pub fn with_fg(self, colour: Option<Colour>) -> Paint {
        Paint { fg: colour, ..self }
    }

    pub fn on(self, colour: Option<Colour>) -> Paint {
        Paint { bg: colour, ..self }
    }

    pub fn bold(self) -> Paint {
        Paint { bold: true, ..self }
    }

    pub fn underline(self) -> Paint {
        Paint { underline: true, ..self }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub paint: Paint,
}

/// One row of the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line(pub Vec<Span>);

/// Rows, top to bottom.
pub type Block = Vec<Line>;

fn char_width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)
}

impl Line {
    pub fn new() -> Line {
        Line::default()
    }

    /// Text in the terminal's own colours.
    pub fn plain(text: impl Into<String>) -> Line {
        Line::styled(text, Paint::default())
    }

    pub fn styled(text: impl Into<String>, paint: Paint) -> Line {
        let text = text.into();
        if text.is_empty() { Line::default() } else { Line(vec![Span { text, paint }]) }
    }

    pub fn spaces(n: usize, paint: Paint) -> Line {
        Line::styled(" ".repeat(n), paint)
    }

    /// How many cells the line takes.
    pub fn width(&self) -> usize {
        self.0.iter().map(|s| glyph::width(&s.text)).sum()
    }

    /// The line's characters, without their paint.
    pub fn text(&self) -> String {
        self.0.iter().map(|s| s.text.as_str()).collect()
    }

    pub fn push(&mut self, text: impl Into<String>, paint: Paint) {
        let text = text.into();
        if !text.is_empty() {
            self.0.push(Span { text, paint });
        }
    }

    /// This line followed by other.
    pub fn then(mut self, other: Line) -> Line {
        self.0.extend(other.0);
        self
    }

    /// The line with every span's background set.
    pub fn on(mut self, bg: Option<Colour>) -> Line {
        for span in &mut self.0 {
            span.paint.bg = bg;
        }
        self
    }

    /// The first max cells; when anything was cut, tail takes the place of the
    /// last of them, painted like the text it follows.
    pub fn truncate(&self, max: usize, tail: &str) -> Line {
        if self.width() <= max {
            return self.clone();
        }
        let Some(room) = max.checked_sub(glyph::width(tail)) else {
            return Line::new();
        };
        let (mut out, mut used) = (Line::new(), 0);
        let mut last = Paint::default();
        'spans: for span in &self.0 {
            let mut kept = String::new();
            for c in span.text.chars() {
                if used + char_width(c) > room {
                    out.push(kept, span.paint);
                    last = span.paint;
                    break 'spans;
                }
                used += char_width(c);
                kept.push(c);
            }
            out.push(kept, span.paint);
            last = span.paint;
        }
        out.push(tail, last);
        out
    }

    /// The line without its first cut cells, led by prefix. A wide character
    /// the cut goes through leaves a space, so what follows keeps its column.
    pub fn truncate_left(&self, cut: usize, prefix: &str) -> Line {
        let mut out = Line::plain(prefix);
        let mut skipped = 0;
        for span in &self.0 {
            let mut kept = String::new();
            for c in span.text.chars() {
                if skipped >= cut {
                    kept.push(c);
                    continue;
                }
                skipped += char_width(c);
                if skipped > cut {
                    kept.push_str(&" ".repeat(skipped - cut));
                }
            }
            out.push(kept, span.paint);
        }
        out
    }

    /// The line padded on the right to width cells.
    pub fn pad_to(mut self, width: usize, paint: Paint) -> Line {
        let short = width.saturating_sub(self.width());
        self.push(" ".repeat(short), paint);
        self
    }

    /// The line centred in width cells: the odd cell goes right.
    pub fn centre(self, width: usize, paint: Paint) -> Line {
        let short = width.saturating_sub(self.width());
        Line::spaces(short / 2, paint).then(self).pad_to(width, paint)
    }

    /// Every space of the line replaced by fill: how a centred label becomes
    /// a rule with the label in it.
    pub fn spaces_to(mut self, fill: &str) -> Line {
        for span in &mut self.0 {
            span.text = span.text.replace(' ', fill);
        }
        self
    }
}

/// Lines of text painted alike, one Line per line break.
pub fn block(text: &str, paint: Paint) -> Block {
    text.split('\n').map(|l| Line::styled(l, paint)).collect()
}

/// The width of a block's widest line.
pub fn block_width(b: &[Line]) -> usize {
    b.iter().map(Line::width).max().unwrap_or(0)
}

/// The block's characters, a line break between rows.
pub fn block_text(b: &[Line]) -> String {
    b.iter().map(Line::text).collect::<Vec<_>>().join("\n")
}

/// Where the shorter rows of a join stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Centre,
}

/// Blocks stacked, every row padded to the widest: at the left or centred
/// (an odd spare cell goes left, as lipgloss's JoinVertical does).
pub fn join_vertical(align: Align, blocks: &[Block]) -> Block {
    let width = blocks.iter().map(|b| block_width(b)).max().unwrap_or(0);
    let none = Paint::default();
    blocks
        .iter()
        .flatten()
        .map(|line| {
            match align {
                Align::Start => line.clone().pad_to(width, none),
                // lipgloss rounds the half up here: the odd cell goes left.
                Align::Centre => {
                    let short = width.saturating_sub(line.width());
                    Line::spaces(short.div_ceil(2), none).then(line.clone()).pad_to(width, none)
                }
            }
        })
        .collect()
}

/// Blocks side by side, each as wide as its widest row; shorter blocks get
/// blank rows below (Start) or around (Centre, an odd spare row above, as
/// lipgloss's JoinHorizontal does).
pub fn join_horizontal(align: Align, blocks: &[Block]) -> Block {
    let height = blocks.iter().map(Vec::len).max().unwrap_or(0);
    let none = Paint::default();
    let mut out = vec![Line::new(); height];
    for b in blocks {
        let width = block_width(b);
        let short = height - b.len();
        let above = match align {
            Align::Start => 0,
            // lipgloss rounds the half up here: the odd row goes above.
            Align::Centre => short.div_ceil(2),
        };
        for (row, line) in out.iter_mut().enumerate() {
            let piece = row.checked_sub(above).and_then(|i| b.get(i)).cloned().unwrap_or_default();
            *line = std::mem::take(line).then(piece.pad_to(width, none));
        }
    }
    out
}

/// The block centred in a field of width by height cells, each row on its
/// own. A block larger than the field keeps its size.
pub fn place(width: usize, height: usize, b: &[Line]) -> Block {
    let none = Paint::default();
    let mut out: Block = vec![Line::spaces(width, none); height.saturating_sub(b.len()) / 2];
    out.extend(b.iter().map(|line| line.clone().centre(width, none)));
    while out.len() < height {
        out.push(Line::spaces(width, none));
    }
    out
}

/// The characters a box is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Border {
    pub top: &'static str,
    pub bottom: &'static str,
    pub left: &'static str,
    pub right: &'static str,
    pub top_left: &'static str,
    pub top_right: &'static str,
    pub bottom_left: &'static str,
    pub bottom_right: &'static str,
}

impl Border {
    const fn of(parts: [&'static str; 8]) -> Border {
        let [top, bottom, left, right, top_left, top_right, bottom_left, bottom_right] = parts;
        Border { top, bottom, left, right, top_left, top_right, bottom_left, bottom_right }
    }

    /// The grid's cell: open at the sides.
    pub const RETRO: Border = Border::of(["━", "━", " ", " ", "┍", "┑", "┕", "┙"]);
    /// The cell under the cursor: a closed box, the same size as RETRO.
    pub const CURSOR: Border = Border::of(["━", "━", "┃", "┃", "┏", "┓", "┗", "┛"]);
    pub const THICK: Border = Border::of(["━", "━", "┃", "┃", "┏", "┓", "┗", "┛"]);
    pub const ROUNDED: Border = Border::of(["─", "─", "│", "│", "╭", "╮", "╰", "╯"]);
    pub const DOUBLE: Border = Border::of(["═", "═", "║", "║", "╔", "╗", "╚", "╝"]);
}

/// The block in a box: pad_h blank cells and pad_v blank rows inside the
/// border on every side, painted fill, every row as wide as the widest.
pub fn boxed(b: &[Line], border: Border, edge: Paint, pad_h: usize, pad_v: usize, fill: Paint) -> Block {
    let inner = block_width(b) + 2 * pad_h;
    let rule = |left: &str, mid: &str, right: &str| Line::styled(format!("{left}{}{right}", mid.repeat(inner)), edge);
    let row = |content: Line| {
        Line::styled(border.left, edge).then(content.pad_to(inner, fill)).then(Line::styled(border.right, edge))
    };
    let mut out = vec![rule(border.top_left, border.top, border.top_right)];
    out.extend((0..pad_v).map(|_| row(Line::new())));
    for line in b {
        out.push(row(Line::spaces(pad_h, fill).then(line.clone())));
    }
    out.extend((0..pad_v).map(|_| row(Line::new())));
    out.push(rule(border.bottom_left, border.bottom, border.bottom_right));
    out
}

/// Draws popup centred over base, a finished w by h frame, leaving the rest
/// of base visible around it. A popup taller than h keeps its last h rows,
/// so its way out (the hint and the border) stays on screen.
pub fn overlay(base: &[Line], popup: &[Line], w: usize, h: usize) -> Block {
    let mut lines: Block = base[base.len().saturating_sub(h)..].to_vec();
    let pop = &popup[popup.len().saturating_sub(h)..];
    let pop_w = block_width(popup);
    let top = h.saturating_sub(pop.len()) / 2;
    let left = w.saturating_sub(pop_w) / 2;
    for (i, pl) in pop.iter().enumerate() {
        let Some(under) = lines.get_mut(top + i) else { break };
        let before = under.truncate(left, "").pad_to(left, Paint::default());
        let after = under.truncate_left(left + pop_w, "");
        *under = before.then(pl.clone().pad_to(pop_w, Paint::default())).then(after);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(b: &[Line]) -> Vec<String> {
        b.iter().map(Line::text).collect()
    }

    #[test]
    fn widths_count_cells() {
        assert_eq!(Line::plain("abc").width(), 3);
        assert_eq!(Line::plain("啸龙").then(Line::plain("x")).width(), 5);
        assert_eq!(block_width(&block("a\nbbb\ncc", Paint::default())), 3);
    }

    #[test]
    fn truncate_keeps_the_paint_and_ends_in_the_tail() {
        let red = Paint::fg(Colour::hex("#ff0000"));
        let line = Line::plain("ab").then(Line::styled("cdefgh", red));
        let cut = line.truncate(6, "...");
        assert_eq!(cut.text(), "abc...");
        assert_eq!(cut.0.last().unwrap().paint, red, "the tail is painted like the text it follows");
        assert_eq!(line.truncate(8, "...").text(), "abcdefgh", "a line that fits is left alone");
        assert_eq!(Line::plain("啸龙志").truncate(5, "…").text(), "啸龙…");
        assert_eq!(line.truncate(2, "...").text(), "");
    }

    #[test]
    fn truncate_left_keeps_the_end() {
        let line = Line::plain("/home/lucky/code");
        assert_eq!(line.truncate_left(6, "…").text(), "…lucky/code");
        assert_eq!(Line::plain("a啸b").truncate_left(2, "").text(), " b", "a cut wide character leaves a space");
    }

    #[test]
    fn joins_pad_to_the_widest() {
        let b = |s: &str| block(s, Paint::default());
        assert_eq!(texts(&join_vertical(Align::Start, &[b("a"), b("bbb")])), ["a  ", "bbb"]);
        // lipgloss's math.Round: the odd spare cell goes left, the odd row above.
        assert_eq!(texts(&join_vertical(Align::Centre, &[b("a"), b("bbbb")])), ["  a ", "bbbb"]);
        assert_eq!(texts(&join_vertical(Align::Centre, &[b("aa"), b("bbbb")])), [" aa ", "bbbb"]);
        assert_eq!(texts(&join_horizontal(Align::Centre, &[b("a"), b("x\ny")])), [" x", "ay"]);
        assert_eq!(texts(&join_horizontal(Align::Start, &[b("a\nb"), b("xx")])), ["axx", "b  "]);
    }

    #[test]
    fn place_centres() {
        let got = place(5, 3, &block("ab", Paint::default()));
        assert_eq!(texts(&got), ["     ", " ab  ", "     "]);
        let ragged = place(6, 2, &block("ab\nabcd", Paint::default()));
        assert_eq!(texts(&ragged), ["  ab  ", " abcd "], "each row is centred on its own");
    }

    #[test]
    fn boxes() {
        let got = boxed(&block("ab\nc", Paint::default()), Border::RETRO, Paint::default(), 1, 0, Paint::default());
        assert_eq!(texts(&got), ["┍━━━━┑", "  ab  ", "  c   ", "┕━━━━┙"]);
        let got = boxed(&block("x", Paint::default()), Border::ROUNDED, Paint::default(), 2, 1, Paint::default());
        assert_eq!(texts(&got), ["╭─────╮", "│     │", "│  x  │", "│     │", "╰─────╯"]);
    }

    #[test]
    fn overlay_floats_a_popup_over_a_frame() {
        let base = block("aaaaaaa\nbbbbbbb\nccccccc", Paint::default());
        let popup = block("XXX", Paint::default());
        assert_eq!(texts(&overlay(&base, &popup, 7, 3)), ["aaaaaaa", "bbXXXbb", "ccccccc"]);
        // Over wide characters the cut keeps every column where it was.
        let wide = block("啸啸啸啸", Paint::default());
        let got = overlay(&wide, &block("XXX", Paint::default()), 8, 1);
        assert_eq!(got[0].width(), 8);
        // A popup taller than the frame keeps its last rows.
        let tall = block("1\n2\n3\n4", Paint::default());
        assert_eq!(texts(&overlay(&block("a\nb", Paint::default()), &tall, 1, 2)), ["3", "4"]);
    }
}
