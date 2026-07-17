//! Theme-derived ratatui styles plus the resolved header art.
//! Mirrors drako's ui/styles.go.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::config::themes::{get_theme, map_theme_to_ui};
use crate::config::Config;

use super::compose::Block;

/// The built-in header art template ("%s" is the spinner slot).
pub const HEADER_ART: &str = r#"
╭───────────────────────────────╮
│   //┏━ ┓z       ┏━ ┓\\:...    │
│  ┏━━┫  ╋━━━┳━━━━╋  ┣━┓━━━━━┓  │
│  ┃  ✘  ┃ ┏━┫ ━━ ┃   ◄┃  %s  ┃  │
│  ┗━━━━━┻━┛ ┗━╱╲━┻━━┻━┻━━━━━┛  │
◄═══════════════════════════════►
     ◄═════[  啸龙志  ]═════►
╰───────────────────────────────╯
"#;

/// Every theme-derived style plus the resolved header art, built once per
/// config and carried on the App.
#[derive(Debug, Clone, Default)]
pub struct Styles {
    pub header: Style,
    pub help: Style,
    pub online: Style,
    pub offline: Style,

    pub cell_border: Style,
    pub sel_cell_border: Style,
    pub sel_cell_text: Style,

    pub path: Style,
    pub selected_path: Style,
    pub path_separator: Style,

    pub child_dir: Style,
    pub selected_child_dir: Style,

    pub lock_badge: Style,
    pub status_positive: Style,
    pub status_negative: Style,

    pub title: Style,
    pub list_header: Style,

    pub item: Style,
    pub selected_item: Style,
    pub selected_cursor: Style,

    pub button: Style,
    pub selected_button: Style,
    pub rescue_button: Style,
    pub selected_rescue_button: Style,

    pub error_title: Style,
    pub error_text: Style,
    pub theme_name: Style,
    pub white: Style,
    pub footer: Style,

    pub dropdown_border: Style,
    pub dropdown_text: Style,
    pub dropdown_bg: Style,

    pub header_art: String,
}

pub fn color(hex: &str) -> Color {
    hex.parse().unwrap_or(Color::Reset)
}

/// Resolve a config into concrete styles. Pure: same config in, same styles
/// out.
pub fn build_styles(cfg: &Config) -> Styles {
    let theme = get_theme(&cfg.theme);
    let ui = map_theme_to_ui(&theme);
    let fg = |hex: &str| Style::default().fg(color(hex));

    let header_art = match &cfg.header_art {
        Some(art) if !art.trim().is_empty() => art.clone(),
        _ => HEADER_ART.to_string(),
    };

    Styles {
        header: fg(&ui.header_fg).add_modifier(Modifier::BOLD),
        help: fg(&ui.help_fg),
        online: fg(&ui.status_positive),
        offline: fg(&ui.status_negative),

        cell_border: fg(&ui.grid_border).add_modifier(Modifier::BOLD),
        sel_cell_border: fg(&ui.grid_sel_border).add_modifier(Modifier::BOLD),
        sel_cell_text: fg(&ui.grid_sel_text).add_modifier(Modifier::BOLD),

        path: fg(&ui.path),
        selected_path: fg(&ui.path_selected).add_modifier(Modifier::UNDERLINED),
        path_separator: fg(&ui.path_separator),

        child_dir: fg(&ui.help_fg),
        selected_child_dir: fg(&ui.grid_sel_text).add_modifier(Modifier::BOLD),

        lock_badge: Style::default()
            .fg(color(&theme.background))
            .bg(color(&theme.primary))
            .add_modifier(Modifier::BOLD),
        status_positive: fg(&ui.status_positive),
        status_negative: fg(&ui.status_negative),

        title: fg(&ui.title_fg).add_modifier(Modifier::BOLD),
        list_header: fg(&ui.list_header_fg).add_modifier(Modifier::UNDERLINED),

        item: Style::default(),
        selected_item: fg(&ui.title_fg),
        selected_cursor: fg(&ui.cursor_fg),

        button: Style::default().fg(color(&ui.button_fg)).bg(color(&ui.button_bg)),
        selected_button: Style::default().fg(color(&ui.button_sel_fg)).bg(color(&ui.button_sel_bg)),
        rescue_button: Style::default().fg(color(&ui.status_negative)).bg(color(&ui.button_bg)),
        selected_rescue_button: Style::default()
            .fg(color("#FFFFFF"))
            .bg(color(&ui.status_negative))
            .add_modifier(Modifier::BOLD),

        error_title: fg(&ui.status_negative).add_modifier(Modifier::BOLD),
        error_text: fg(&ui.warning),
        theme_name: fg(&ui.title_fg).add_modifier(Modifier::BOLD),
        white: fg("#FFFFFF").add_modifier(Modifier::BOLD),
        footer: fg(&ui.footer_fg),

        dropdown_border: Style::default().fg(color(&ui.dropdown_border)).bg(color(&ui.dropdown_bg)),
        dropdown_text: Style::default()
            .fg(color(&ui.dropdown_fg))
            .bg(color(&ui.dropdown_bg))
            .add_modifier(Modifier::BOLD),
        dropdown_bg: Style::default().bg(color(&ui.dropdown_bg)),

        header_art,
    }
}

impl Styles {
    /// Render the header art with the spinner injected and the accent glyphs
    /// (✘, ╱╲, ◄, ►, 啸龙志) in white; everything else in the primary color.
    pub fn render_header_art(&self, spinner: &str) -> Block {
        let mut out: Block = Vec::new();
        for line in self.header_art.trim_matches('\n').split('\n') {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let (before, after) = match line.split_once("%s") {
                Some((b, a)) => (b, Some(a)),
                None => (line, None),
            };
            spans.extend(self.style_art_segment(before));
            if let Some(after) = after {
                spans.push(Span::styled(spinner.to_string(), self.white));
                spans.extend(self.style_art_segment(after));
            }
            out.push(Line::from(spans));
        }
        out.push(Line::default()); // PaddingBottom(1)
        out
    }

    /// Style one art line: accent glyphs white, the rest primary.
    fn style_art_segment(&self, segment: &str) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        let mut buf = String::new();
        let flush = |buf: &mut String, spans: &mut Vec<Span<'static>>, style: Style| {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(buf), style));
            }
        };
        for c in segment.chars() {
            if matches!(c, '✘' | '╱' | '╲' | '◄' | '►' | '═' | '啸' | '龙' | '志') {
                flush(&mut buf, &mut spans, self.header);
                spans.push(Span::styled(c.to_string(), self.white));
            } else {
                buf.push(c);
            }
        }
        flush(&mut buf, &mut spans, self.header);
        spans
    }
}
