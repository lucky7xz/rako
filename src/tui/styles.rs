//! Styling lives in one place so colours and layout tweaks are easy to reason
//! about.

use std::path::Path;

use super::paint::{Block, Border, Colour, Line, Paint, block, boxed};
use crate::lair;
use crate::settings::{self, Config};

/// The margin around every screen: one row above and below, two columns
/// either side. Static chrome, not theme-derived.
pub const MARGIN_H: usize = 4;
pub const MARGIN_V: usize = 2;

/// The built-in default header template, used when a profile sets no custom
/// header_art.
const HEADER_ART: &str = "
╭───────────────────────────────╮
│   //┏━ ┓z       ┏━ ┓\\\\:...    │
│  ┏━━┫  ┣━━━┳━━━━┫  ┣━┓━━━━━┓  │
│  ┃  ✘  ┃ ┏━┫ ━━ ┃   ◄┃  %s  ┃  │
│  ┗━━━━━┻━┛ ┗━╱╲━┻━━┻━┻━━━━━┛  │
◄═══════════════════════════════►
     ◄═════[  啸龙志  ]═════►
╰───────────────────────────────╯
";

/// rako's caution colour: not themed, because the two places that use it must
/// stay recognisable whatever theme is loaded: the session lock's border, and
/// the spec picker's "this will skip a deck" line. A caution is not a
/// rejection, which is what the themed negative red is for.
pub const WARN_AMBER: Colour = Colour::Rgb(0xff, 0xa5, 0x00);

/// Every theme-derived paint plus the resolved header art. Built once per
/// config by build_styles and carried on the Model, so rendering reads a
/// value it was handed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Styles {
    pub header: Paint,
    pub help: Paint,
    pub online: Paint,
    pub offline: Paint,

    /// A grid cell's text, and its border.
    pub cell: Paint,
    pub cell_border: Paint,
    pub selected_cell: Paint,
    pub selected_cell_border: Paint,
    /// Locked variants tint only the text, so the border keeps showing which
    /// cell the cursor is on.
    pub locked_cell: Paint,
    /// Lights the column letter or row number a quicknav digit picked.
    pub picked_label: Paint,

    pub path: Paint,
    pub selected_path: Paint,
    pub path_separator: Paint,
    pub child_dir: Paint,
    pub selected_child_dir: Paint,

    pub lock_badge: Paint,
    pub status_positive: Paint,
    pub status_negative: Paint,
    pub title: Paint,
    pub inventory_title_border: Paint,
    pub list_header: Paint,
    pub item: Paint,
    pub selected_item: Paint,
    pub selected_cursor: Paint,

    pub button: Paint,
    pub selected_button: Paint,
    pub rescue_button: Paint,
    pub selected_rescue_button: Paint,

    pub error_title: Paint,
    pub error_text: Paint,
    pub theme_name: Paint,
    /// The logo's marks and spinner: bold, no colour.
    pub mark: Paint,
    pub footer: Paint,

    /// A popup's border, and the background everything inside it is drawn on.
    pub popup_border: Paint,
    pub popup_bg: Option<Colour>,

    /// The resolved header template: the profile's custom art, or the
    /// built-in default when none is set.
    pub header_art: String,
}

/// The cells a popup's frame takes: its border and padding.
pub const POPUP_FRAME_H: usize = 6;
pub const POPUP_FRAME_V: usize = 4;

/// Resolves a config into a concrete Styles value. The palette comes from
/// lair::theme, which reads the themes.toml in config_dir (None for the
/// built-in themes only).
pub fn build_styles(cfg: &Config, config_dir: Option<&Path>) -> Styles {
    let theme = lair::theme(config_dir, &cfg.theme);
    let ui = settings::map_theme_to_ui(&theme);
    let c = |hex: &str| Colour::hex(hex);

    let header_art = match cfg.header_art.as_deref().filter(|art| !art.trim().is_empty()) {
        Some(art) => art.to_string(),
        None => HEADER_ART.to_string(),
    };

    Styles {
        header: Paint::fg(c(&ui.header_fg)).bold(),
        help: Paint::fg(c(&ui.help_fg)),
        online: Paint::fg(c(&ui.status_positive)),
        offline: Paint::fg(c(&ui.status_negative)),

        cell: Paint::default().bold(),
        cell_border: Paint::fg(c(&ui.grid_border)),
        // The cell under the cursor is a closed box: the cursor is then a
        // shape as well as a colour, so it shows without colour and in a
        // theme whose accent is close to its text.
        selected_cell: Paint::fg(c(&ui.grid_sel_text)).bold(),
        selected_cell_border: Paint::fg(c(&ui.grid_sel_border)),
        // A darkened shade of the accent, so a locked cell always reads as a
        // dimmed cursor colour instead of risking a clash with it.
        locked_cell: Paint::fg(c(&ui.locked_fg)).bold(),
        picked_label: Paint::fg(c(&ui.grid_sel_text)).bold(),

        path: Paint::fg(c(&ui.path)),
        selected_path: Paint::fg(c(&ui.path_selected)).underline(),
        path_separator: Paint::fg(c(&ui.path_separator)),
        child_dir: Paint::fg(c(&ui.help_fg)),
        selected_child_dir: Paint::fg(c(&ui.grid_sel_text)).bold(),

        lock_badge: Paint::fg(c(&theme.background)).on(c(&theme.primary)).bold(),
        status_positive: Paint::fg(c(&ui.status_positive)),
        status_negative: Paint::fg(c(&ui.status_negative)),
        title: Paint::fg(c(&ui.title_fg)).bold(),
        inventory_title_border: Paint::fg(c(&ui.grid_border)),
        list_header: Paint::fg(c(&ui.list_header_fg)).underline(),
        item: Paint::default(),
        selected_item: Paint::fg(c(&ui.title_fg)),
        selected_cursor: Paint::fg(c(&ui.cursor_fg)),

        button: Paint::fg(c(&ui.button_fg)).on(c(&ui.button_bg)),
        selected_button: Paint::fg(c(&ui.button_sel_fg)).on(c(&ui.button_sel_bg)),
        rescue_button: Paint::fg(c(&ui.status_negative)).on(c(&ui.button_bg)),
        selected_rescue_button: Paint::fg(c("#FFFFFF")).on(c(&ui.status_negative)).bold(),

        error_title: Paint::fg(c(&ui.status_negative)).bold(),
        error_text: Paint::fg(c(&ui.warning)),
        theme_name: Paint::fg(c(&ui.title_fg)).bold(),
        // No colour: the terminal's own text colour, so the logo's marks show
        // on a dark and on a light terminal alike.
        mark: Paint::default().bold(),
        footer: Paint::fg(c(&ui.footer_fg)),

        popup_border: Paint::fg(c(&ui.dropdown_border)),
        popup_bg: c(&ui.dropdown_bg),

        header_art,
    }
}

/// The header-art glyphs drawn in the terminal's own text colour instead of
/// the theme's primary colour, longest pattern first so a multi-character
/// match (e.g. "╱╲") is tried before any of its characters could match alone.
const LOGO_MARKS: &[&str] = &["啸龙志", "╱╲", "✘", "◄", "►", "/", "\\", "z", ":", " ━━ ", "."];

impl Styles {
    /// A grid cell around content: text padded one column either side,
    /// inside the open box, or the closed one when selected.
    pub fn cell_box(&self, content: Line, selected: bool) -> Block {
        let (border, edge) = if selected {
            (Border::CURSOR, self.selected_cell_border)
        } else {
            (Border::RETRO, self.cell_border)
        };
        boxed(&[content], border, edge, 1, 0, Paint::default())
    }

    /// The paint of a cell's text.
    pub fn cell_text(&self, selected: bool) -> Paint {
        if selected { self.selected_cell } else { self.cell }
    }

    /// How many rows a grid cell takes.
    pub const CELL_HEIGHT: usize = 3;

    /// A popup: lines padded into a solid block as wide as the widest one, on
    /// the popup's background, inside its frame.
    pub fn frame_popup(&self, lines: &[Line]) -> Block {
        let fill = Paint::default().on(self.popup_bg);
        let width = super::paint::block_width(lines).max(1);
        let solid: Block = lines.iter().map(|l| l.clone().pad_to(width, fill)).collect();
        boxed(&solid, Border::THICK, self.popup_border, 2, 1, fill)
    }

    /// The header: the art in the primary colour, its marks (LOGO_MARKS) and
    /// the spinner in the terminal's own text colour, a blank row under it.
    pub fn render_header_art(&self, spinner: &str) -> Block {
        const PLACEHOLDER: &str = "\u{0}";
        // Only inject the spinner if the template asks for it.
        let art = self.header_art.replacen("%s", PLACEHOLDER, 1);
        let mut out: Block = art
            .split('\n')
            .map(|line| {
                let mut styled = Line::new();
                for (i, part) in line.split(PLACEHOLDER).enumerate() {
                    if i > 0 {
                        styled.push(spinner, self.mark); // the spinner is a mark too
                    }
                    styled = styled.then(self.style_line_segment(part));
                }
                styled
            })
            .collect();
        // lipgloss's Render pads every row to the widest, so the art centres
        // as one rectangle and its rows keep their places against each other.
        let width = super::paint::block_width(&out);
        let none = Paint::default();
        out = out.into_iter().map(|line| line.pad_to(width, none)).collect();
        out.push(Line::new());
        out
    }

    /// segment with LOGO_MARKS as marks and everything else in the primary
    /// colour.
    fn style_line_segment(&self, segment: &str) -> Line {
        let mut out = Line::new();
        let mut rest = segment;
        while let Some(c) = rest.chars().next() {
            match LOGO_MARKS.iter().find(|pat| rest.starts_with(**pat)) {
                Some(pat) => {
                    out.push(*pat, self.mark);
                    rest = &rest[pat.len()..];
                }
                None => {
                    out.push(c, self.header);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        // Neighbouring characters painted alike are one span.
        let mut merged = Line::new();
        for span in out.0 {
            match merged.0.last_mut() {
                Some(last) if last.paint == span.paint => last.text.push_str(&span.text),
                _ => merged.0.push(span),
            }
        }
        merged
    }
}

/// text painted p, one blank column either side: how titles, items and
/// headers stand in a row.
pub fn padded(text: &str, p: Paint) -> Line {
    Line::plain(" ").then(Line::styled(text, p)).then(Line::plain(" "))
}

/// text as lines painted p.
pub fn lines(text: &str, p: Paint) -> Block {
    block(text, p)
}

#[cfg(test)]
mod tests {
    use super::super::paint::block_text;
    use super::*;

    fn styles() -> Styles {
        build_styles(&settings::defaults(), None)
    }

    #[test]
    fn the_theme_decides_the_colours() {
        let s = styles();
        assert_eq!(s.header.fg, Colour::hex("#ff2e63"));
        assert_eq!(s.popup_bg, Colour::hex("#1a1a1a"));
        assert_eq!(s.mark, Paint::default().bold(), "marks carry no colour");
        let mut cfg = settings::defaults();
        cfg.theme = "no-such-theme".into();
        assert_eq!(build_styles(&cfg, None), s, "an unknown theme draws as dracula");
    }

    // The cursor is a shape as well as a colour: the selected cell is a
    // closed box of the same size.
    #[test]
    fn cells_keep_their_size_under_the_cursor() {
        let s = styles();
        let open = s.cell_box(Line::plain("ab"), false);
        let closed = s.cell_box(Line::plain("ab"), true);
        assert_eq!(block_text(&open), "┍━━━━┑\n  ab  \n┕━━━━┙");
        assert_eq!(block_text(&closed), "┏━━━━┓\n┃ ab ┃\n┗━━━━┛");
        assert_eq!(open.len(), Styles::CELL_HEIGHT);
    }

    #[test]
    fn header_art_takes_the_spinner_and_marks_keep_the_terminals_colour() {
        let s = styles();
        let art = s.render_header_art("|");
        let text = block_text(&art);
        assert!(text.contains("┃  |  ┃") && !text.contains("%s"), "{text}");
        assert_eq!(art.len(), 11, "a blank row above, the art, a blank row below, and the padding row");
        let marks: String = art.iter().flat_map(|l| &l.0).filter(|sp| sp.paint == s.mark).map(|sp| sp.text.as_str()).collect();
        assert!(marks.contains("啸龙志") && marks.contains("✘") && marks.contains('|'), "{marks}");

        let mut cfg = settings::defaults();
        cfg.header_art = Some("MY ART".into());
        let custom = build_styles(&cfg, None);
        assert_eq!(block_text(&custom.render_header_art("|")), "MY ART\n");
    }

    #[test]
    fn popups_are_solid_blocks() {
        let s = styles();
        let popup = s.frame_popup(&[Line::plain("ab"), Line::plain("c")]);
        assert_eq!(block_text(&popup), "┏━━━━━━┓\n┃      ┃\n┃  ab  ┃\n┃  c   ┃\n┃      ┃\n┗━━━━━━┛");
        assert_eq!(popup[0].width(), 2 + POPUP_FRAME_H);
        assert_eq!(popup.len(), 2 + POPUP_FRAME_V);
        let pad = &popup[3].0;
        assert!(pad.iter().filter(|sp| sp.text.trim().is_empty()).all(|sp| sp.paint.bg == s.popup_bg));
    }
}
