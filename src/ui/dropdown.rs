//! Dropdown mode: a folder cell's popup menu over the dimmed grid.
//! Mirrors drako's ui/update.go updateDropdownMode + overlays_view.go.

use std::time::Instant;

use ratatui::text::{Line, Span};

use super::compose::Block;
use super::info::{new_command_detail, popup_box};
use super::{App, LEADER_WINDOW, Mode};

pub fn update(app: &mut App, key: &str) {
    // Leader sequence: inside a dropdown the only continuation is 'b'
    // (start marking this folder's items); everything else is swallowed.
    if app.leader_deadline.is_some() {
        app.leader_deadline = None;
        if key == "b" {
            super::batch::enter_dropdown_batch(app);
        }
        return;
    }
    if key == app.config.keys.leader {
        app.leader_deadline = Some(Instant::now() + LEADER_WINDOW);
        return;
    }

    // An active dropdown batch owns space/enter/esc; other keys fall
    // through to the normal dropdown behavior below.
    if app.batch.dropdown && super::batch::update_dropdown_marking(app, key) {
        return;
    }

    // Number-based navigation (1-9); out-of-bounds selects the last item.
    if let Some(digit) = key.chars().next().filter(|c| ('1'..='9').contains(c))
        && key.len() == 1
    {
        let target = digit as usize - '1' as usize;
        if !app.dropdown.items.is_empty() {
            app.dropdown.selected_idx = target.min(app.dropdown.items.len() - 1);
        }
        return;
    }

    let keys = app.config.keys.clone();
    match key {
        "q" | "esc" => {
            app.mode = Mode::Grid;
            app.dropdown.items.clear();
        }
        "ctrl+c" => app.quitting = true,
        k if keys.nav_up.iter().any(|n| n == k) => {
            app.dropdown.selected_idx = app.dropdown.selected_idx.saturating_sub(1);
        }
        k if keys.nav_down.iter().any(|n| n == k) => {
            if app.dropdown.selected_idx + 1 < app.dropdown.items.len() {
                app.dropdown.selected_idx += 1;
            }
        }
        k if k == keys.explain => {
            let Some(item) = app.dropdown.items.get(app.dropdown.selected_idx).cloned() else {
                return;
            };
            let parent = app
                .grid
                .get(app.dropdown.row)
                .and_then(|r| r.get(app.dropdown.col))
                .cloned()
                .unwrap_or_default();
            app.previous_mode = app.mode;
            let title = if parent.trim().is_empty() {
                item.name.clone()
            } else {
                format!("{parent}: {}", item.name)
            };
            let cmd_str = if item.command.trim().is_empty() {
                "Error: no command configured".to_string()
            } else {
                item.command.clone()
            };
            app.active_detail = Some(new_command_detail(
                &title,
                &cmd_str,
                &item.description,
                item.auto_close_execution,
                item.debug_execution,
                &app.path.current_path,
            ));
            app.mode = Mode::Info;
        }
        "enter" | " " => {
            if let Some(item) = app.dropdown.items.get(app.dropdown.selected_idx) {
                app.selected = Some(item.name.clone());
            }
        }
        _ => {}
    }
}

/// The centered popup rendered OVER the grid (the event loop paints it on
/// top of the base view as a true overlay).
pub fn render_dropdown_popup(app: &App) -> Block {
    let bg = app.styles.dropdown_bg;
    let cursor_sel = app.styles.selected_cursor.patch(bg);
    let text_norm = app.styles.item.patch(bg);
    let text_sel = app.styles.selected_item.patch(bg);

    // Items are always numbered — digits jump the selector; in a dropdown
    // batch each runnable item also carries its mark glyph.
    let mut raw: Block = Vec::new();
    for (i, item) in app.dropdown.items.iter().enumerate() {
        let label = format!("{} {}{}", i + 1, super::batch::item_mark_prefix(app, item), item.name);
        if i == app.dropdown.selected_idx {
            raw.push(Line::from(vec![Span::styled("► ", cursor_sel), Span::styled(label, text_sel)]));
        } else {
            raw.push(Line::from(vec![Span::styled("  ", bg), Span::styled(label, text_norm)]));
        }
    }
    if app.batch.dropdown {
        let counter = Span::styled(
            format!("[ BATCH {}/{} ]", app.batch.marked.len(), crate::multiplex::MAX_COMMANDS),
            app.styles.title.patch(bg),
        );
        let hints = Span::styled(" Space mark · Enter launch", text_norm);
        raw.push(Line::from(vec![Span::styled("  ", bg), counter, hints]));
    }

    popup_box(app, raw)
}
