//! The info/error popup (explain, broken-profile queue).
//! Mirrors drako's ui/overlays_view.go viewInfoMode + update.go updateInfoMode.

use ratatui::text::{Line, Span};

use super::compose::{Block, HAlign, join_vertical, pad_line, plain, styled, wrap_text};
use super::layout::calculate_layout;
use super::{App, DetailState};

/// Assemble the info-popup content for a command.
pub fn new_command_detail(
    title: &str,
    value: &str,
    description: &str,
    auto_close_exec: Option<bool>,
    debug_exec: Option<bool>,
    cwd: &str,
) -> DetailState {
    let auto_close = auto_close_exec.unwrap_or(true);
    let exec_mode = if debug_exec.unwrap_or(false) { "debug" } else { "live" };
    DetailState {
        title: title.to_string(),
        key_label: "Command".into(),
        value: value.to_string(),
        description: description.to_string(),
        meta: vec![
            ("Exec".into(), exec_mode.into()),
            ("Auto-close".into(), auto_close.to_string()),
            ("CWD".into(), cwd.to_string()),
        ],
    }
}

pub fn update(app: &mut App, key: &str) {
    if app.profile.error_queue_active {
        if key == "y"
            && super::glassroot::allow_copy(app)
            && let Some(detail) = &app.active_detail
        {
            super::clipboard::copy_to_clipboard(&detail.value);
        }
        // Always delegate: handles queue exhaustion and the rescue trigger.
        app.present_next_broken_profile();
        return;
    }
    if key == "y" && super::glassroot::allow_copy(app) {
        if let Some(detail) = &app.active_detail {
            super::clipboard::copy_to_clipboard(&detail.value);
        }
        app.mode = app.previous_mode;
        app.active_detail = None;
        return;
    }
    app.mode = app.previous_mode;
    app.active_detail = None;
}

pub fn view(app: &App) -> Block {
    let layout = calculate_layout(app.term_w, app.term_h, &app.config);
    let header: Block =
        if layout.show_header { app.styles.render_header_art(app.spinner_view()) } else { Vec::new() };

    let Some(detail) = &app.active_detail else {
        return vec![plain("Error: No detail state")];
    };

    let bg = app.styles.dropdown_bg;
    let title_style = app.styles.title.patch(bg);
    let label_style = app.styles.help.patch(bg);
    let value_style = app.styles.item.patch(bg);

    let wrap_width = ((app.term_w as usize).saturating_sub(10)).clamp(20, 80);

    let mut raw: Block = Vec::new();
    if !detail.title.trim().is_empty() {
        raw.push(styled(detail.title.clone(), title_style));
    }
    if !detail.value.trim().is_empty() {
        raw.push(Line::default());
        let label =
            if detail.key_label.is_empty() { "Value:".to_string() } else { format!("{}:", detail.key_label) };
        raw.push(styled(label, label_style));
        for ln in wrap_text(&detail.value, wrap_width) {
            raw.push(styled(ln, value_style));
        }
    }
    if !detail.description.trim().is_empty() {
        raw.push(Line::default());
        raw.push(styled("Description:", label_style));
        for ln in wrap_text(&detail.description, wrap_width) {
            raw.push(styled(ln, value_style));
        }
    }
    if !detail.meta.is_empty() {
        raw.push(Line::default());
        for (label, value) in &detail.meta {
            raw.push(Line::from(vec![
                Span::styled(format!("{label}: "), label_style),
                Span::styled(value.clone(), value_style),
            ]));
        }
    }
    raw.push(Line::default());
    raw.push(styled("Press y to copy command/details to clipboard • any key to close", app.styles.help.patch(bg)));

    let popup = popup_box(app, raw);
    join_vertical(HAlign::Center, vec![header, popup])
}

/// Wrap popup lines in the thick-bordered, background-filled dropdown box
/// (drako's DropdownPopup style: ThickBorder, padding 1,2).
pub fn popup_box(app: &App, raw: Block) -> Block {
    let bg = app.styles.dropdown_bg;
    let border = app.styles.dropdown_border;
    let width = super::compose::block_width(&raw);
    let inner = width + 4; // padding 2 each side

    let mut out: Block = Vec::new();
    out.push(styled(format!("┏{}┓", "━".repeat(inner)), border));
    out.push(filler_line(inner, border, bg)); // padding row (1)
    for line in raw {
        let padded = pad_line(line, width, HAlign::Left, bg);
        let mut l = Line::from(Span::styled("┃", border));
        l.spans.push(Span::styled("  ", bg));
        l = super::compose::concat_lines(l, padded);
        l.spans.push(Span::styled("  ", bg));
        l.spans.push(Span::styled("┃", border));
        out.push(l);
    }
    out.push(filler_line(inner, border, bg));
    out.push(styled(format!("┗{}┛", "━".repeat(inner)), border));
    out
}

fn filler_line(inner: usize, border: ratatui::style::Style, bg: ratatui::style::Style) -> Line<'static> {
    Line::from(vec![
        Span::styled("┃", border),
        Span::styled(" ".repeat(inner), bg),
        Span::styled("┃", border),
    ])
}

/// Info mode key handling never happens here for Mode::Locked etc.; the
/// dispatch in mod.rs routes only Mode::Info.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Mode;
    use crate::ui::compose::to_string;

    #[test]
    fn info_view_shows_detail_and_meta() {
        let mut app = App::new_for_tests();
        app.term_w = 100;
        app.term_h = 40;
        let mut cfg = crate::config::rescue::rescue_config();
        cfg.apply_defaults();
        app.apply_config(cfg);
        app.mode = Mode::Info;
        app.active_detail = Some(new_command_detail(
            "My Cell",
            "echo hello",
            "a description",
            Some(false),
            None,
            "/tmp",
        ));
        let text = to_string(&view(&app));
        assert!(text.contains("My Cell"), "{text}");
        assert!(text.contains("Command:"), "{text}");
        assert!(text.contains("echo hello"), "{text}");
        assert!(text.contains("Description:"), "{text}");
        assert!(text.contains("Exec: live"), "{text}");
        assert!(text.contains("Auto-close: false"), "{text}");
        assert!(text.contains("CWD: /tmp"), "{text}");
    }

    #[test]
    fn any_key_closes_info_y_copies() {
        let mut app = App::new_for_tests();
        app.mode = Mode::Info;
        app.previous_mode = Mode::Grid;
        app.active_detail = Some(DetailState::default());
        update(&mut app, "x");
        assert_eq!(app.mode, Mode::Grid);
        assert!(app.active_detail.is_none());
    }
}
