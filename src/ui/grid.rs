//! The main grid view and grid-mode key handling.
//! Mirrors drako's ui/grid_view.go, ui/grid_update.go, ui/view.go.

use std::time::Instant;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::compose::{
    Block, HAlign, block_width, concat_lines, join_horizontal_top, join_vertical, line_width,
    pad_line, styled, truncate_text,
};
use super::info::new_command_detail;
use super::layout::{
    APP_MARGIN_H, APP_MARGIN_V, CELL_RENDER_HEIGHT, MIN_CELL_FOOTPRINT, calculate_layout,
    cell_footprint, fit_footprint, visible_count, window,
};
use super::nav;
use super::{App, LEADER_WINDOW, Mode, QUICKNAV_WINDOW};

/// The grid-mode key handler.
pub fn update(app: &mut App, key: &str) {
    // A pending leader sequence consumes the next key, whatever it is.
    if app.leader_deadline.is_some() {
        handle_leader_continuation(app, key);
        return;
    }
    if key == app.config.keys.leader {
        app.leader_deadline = Some(Instant::now() + LEADER_WINDOW);
        return;
    }

    if let Some(num) = digit(key) {
        quick_nav(app, num - 1);
        return;
    }
    // Any non-numeric key cancels a navigation sequence in progress.
    app.quicknav_deadline = None;

    let keys = app.config.keys.clone();
    match key {
        "ctrl+c" | "q" => {
            app.quitting = true;
        }
        k if k == keys.inventory => {
            app.mode = Mode::Inventory;
            app.inventory = super::inventory::InventoryModel::init(&app.profile.config_dir);
        }
        k if k == keys.path_grid_mode => {
            app.mode = Mode::Path;
        }
        k if keys.nav_up.iter().any(|n| n == k) => move_cursor(app, -1, 0),
        k if keys.nav_down.iter().any(|n| n == k) => move_cursor(app, 1, 0),
        k if keys.nav_left.iter().any(|n| n == k) => move_cursor(app, 0, -1),
        k if keys.nav_right.iter().any(|n| n == k) => move_cursor(app, 0, 1),
        k if k == keys.explain => explain_cell(app),
        "enter" | " " => confirm_cell(app),
        _ => {}
    }
}

fn digit(key: &str) -> Option<usize> {
    let c = key.chars().next().filter(|c| ('1'..='9').contains(c))?;
    (key.len() == 1).then(|| c as usize - '0' as usize)
}

/// Leader continuations: 1-9 switches profile, 'b' enters batch mode.
/// Unknown keys are swallowed on purpose.
fn handle_leader_continuation(app: &mut App, key: &str) {
    app.leader_deadline = None;
    if let Some(num) = digit(key) {
        app.switch_to_profile_index(num - 1);
        return;
    }
    if key == "b" {
        super::batch::enter_batch_mode(app);
    }
}

/// One 1-9 keypress of the two-step column-then-row jump.
pub(super) fn quick_nav(app: &mut App, target_index: usize) {
    if app.quicknav_deadline.is_some() {
        // Second press: choose a row within the already-selected column.
        app.quicknav_deadline = None;
        if let Some(last_row) = nav::find_last_populated_row(&app.grid, app.cursor_col) {
            app.cursor_row = target_index.min(last_row);
        }
        return;
    }
    // First press: choose a column, parking on its first populated row.
    let Some(last_col) = nav::find_last_populated_col(&app.grid) else { return };
    let target_col = target_index.min(last_col);
    app.cursor_col = target_col;
    app.cursor_row = nav::find_first_populated_row(&app.grid, target_col);
    app.quicknav_deadline = Some(Instant::now() + QUICKNAV_WINDOW);
}

fn move_cursor(app: &mut App, row_dir: i64, col_dir: i64) {
    let (r, c) = nav::move_cursor(&app.grid, app.cursor_row, app.cursor_col, row_dir, col_dir);
    app.cursor_row = r;
    app.cursor_col = c;
}

fn cell_at_cursor(app: &App) -> String {
    app.grid
        .get(app.cursor_row)
        .and_then(|r| r.get(app.cursor_col))
        .cloned()
        .unwrap_or_default()
}

fn explain_cell(app: &mut App) {
    let selected = cell_at_cursor(app);
    if selected.trim().is_empty() {
        return;
    }
    app.previous_mode = app.mode;
    match app.config.commands.iter().find(|c| c.name == selected) {
        Some(cmd) => {
            let cmd_str = if cmd.command.trim().is_empty() {
                "Error: no command. ( This might be a folder of commands!)".to_string()
            } else {
                cmd.command.clone()
            };
            app.active_detail = Some(new_command_detail(
                &selected,
                &cmd_str,
                &cmd.description,
                cmd.auto_close_execution,
                cmd.debug_execution,
                &app.path.current_path,
            ));
        }
        None => {
            app.active_detail = Some(super::DetailState {
                title: selected,
                key_label: "Command".into(),
                value: "Error: command not found".into(),
                description: String::new(),
                meta: vec![("CWD".into(), app.path.current_path.clone())],
            });
        }
    }
    app.mode = Mode::Info;
}

fn confirm_cell(app: &mut App) {
    let selected = cell_at_cursor(app);

    // Special handling for the rescue grid's Exit Rescue Mode cell.
    if selected == "Exit Rescue Mode" {
        app.reload_bundle();
        return;
    }
    if selected.is_empty() {
        return;
    }
    if let Some(cmd) = app.config.commands.iter().find(|c| c.name == selected)
        && !cmd.items.is_empty()
    {
        app.mode = Mode::Dropdown;
        app.dropdown.row = app.cursor_row;
        app.dropdown.col = app.cursor_col;
        app.dropdown.items = cmd.items.clone();
        app.dropdown.selected_idx = 0;
        return;
    }
    app.selected = Some(selected);
}

// ── Rendering ────────────────────────────────────────────────────────

/// The default full view: header art, profile counter, grid, footer.
pub fn view_main(app: &App) -> Block {
    let layout = calculate_layout(app.term_w, app.term_h, &app.config);

    let header: Block =
        if layout.show_header { app.styles.render_header_art(app.spinner_view()) } else { Vec::new() };
    // The dropdown base view shows no counter line (drako's viewDropdownMode).
    let counter = match app.mode {
        Mode::Batch => super::batch::render_batch_counter(app),
        Mode::Dropdown => Vec::new(),
        _ => render_profile_counter(app),
    };

    let help_text = match app.mode {
        Mode::Path => "Path Mode | ←/→/ad: Select, ↓/s: Children, Enter: cd, e: Search, q/Esc: Back",
        Mode::Child => "Child Mode | ↑/↓/ws: Select, Enter: cd, e: Search, q/Esc: Back",
        Mode::Batch => &super::batch::batch_help_text(app),
        Mode::Dropdown => "Dropdown Mode | ↑/↓/ws: Select, Enter: Execute, Esc/q: Cancel",
        _ => "Grid Mode | Enter: Select, e: Explain, Tab: Path, r: Start-Lock, i: Inventory",
    };
    let help = styled(help_text.to_string(), app.styles.help);

    let footer: Block =
        if layout.show_footer { render_combined_footer(app, vec![help]) } else { Vec::new() };

    let chrome_lines = header.len() + counter.len() + footer.len();
    let budget = (app.term_h as usize).saturating_sub(APP_MARGIN_V + chrome_lines);
    let grid = render_grid(app, budget);

    let main = join_vertical(HAlign::Center, vec![header, counter, grid]);
    join_vertical(HAlign::Center, vec![main, footer])
}

pub fn render_profile_counter(app: &App) -> Block {
    let y = app.profile.profiles.len().min(9);
    let x = (app.profile.active_index + 1).min(9).min(y);
    vec![styled(format!("< {x} / {y} >"), app.styles.title)]
}

pub fn render_profile_bar(app: &App) -> Block {
    let username = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".into());
    let hostname = sysinfo::System::host_name().unwrap_or_else(|| "unknown".into());
    let os_arch = format!("({}/{})", std::env::consts::OS, std::env::consts::ARCH);

    let mut line = Line::from(vec![
        Span::raw(format!("HOST: {username}@{hostname} {os_arch}")),
        Span::styled(" | ", app.styles.help),
        Span::raw("PROFILE: "),
        Span::raw(app.active_name()),
        Span::styled(" | ", app.styles.help),
    ]);
    if !app.profile.pivot_name.is_empty() {
        line.spans.push(Span::raw(" "));
        line.spans.push(Span::styled(format!(" 🔒 {} ", app.profile.pivot_name), app.styles.lock_badge));
    }
    if app.glassroot {
        line.spans.push(Span::raw(" "));
        line.spans.push(Span::styled("🧊 G-ROOT", Style::default().fg(super::styles::color("#A8E6CF"))));
    }
    if !app.profile.status_message.is_empty() {
        let style =
            if app.profile.status_positive { app.styles.status_positive } else { app.styles.status_negative };
        line.spans.push(Span::raw(" "));
        line.spans.push(Span::styled(app.profile.status_message.clone(), style));
    }
    vec![Line::default(), line] // PaddingTop(1)
}

/// The standard bottom block: help | NET/STATUS/THEME | profile | path.
pub fn render_combined_footer(app: &App, help: Vec<Line<'static>>) -> Block {
    let sep = || Span::styled(" | ", app.styles.help);
    let network_bar = vec![
        Line::default(), // PaddingTop(1)
        Line::from(vec![
            Span::raw("NET: "),
            Span::styled(app.net.traffic.clone(), app.net.traffic_style(&app.styles)),
            sep(),
            Span::raw("STATUS: "),
            Span::styled(app.net.online.clone(), app.net.online_style(&app.styles)),
            sep(),
            Span::raw("THEME: "),
            Span::styled(app.config.theme.clone(), app.styles.theme_name),
        ]),
    ];
    let profile_bar = render_profile_bar(app);
    let path_bar = app.path.render_path_bar(app.mode == Mode::Path, &app.styles);
    let child_dirs = app.path.render_child_dirs(app.mode, &app.styles);

    let mut items = Vec::new();
    if !help.is_empty() {
        items.push(help);
    }
    items.extend([network_bar, profile_bar, path_bar, child_dirs]);
    join_vertical(HAlign::Left, items)
}

/// Render the grid into at most `budget_lines` terminal lines, windowed
/// around the cursor with scroll markers when clipped.
pub fn render_grid(app: &App, budget_lines: usize) -> Block {
    let grid = &app.grid;
    let total_rows = grid.len();
    let total_cols = grid.first().map(Vec::len).unwrap_or(0);

    let max_row_num_width = format!("{}", total_rows.saturating_sub(1)).len();

    let width_budget = (app.term_w as usize).saturating_sub(APP_MARGIN_H + max_row_num_width + 1);
    let total_cell_width = fit_footprint(cell_footprint(grid), width_budget, total_cols);
    let max_content_width = total_cell_width - 4;

    // reserve 2: the right scroll marker appended to the header line
    let col_win = window(
        app.cursor_col,
        total_cols,
        visible_count(width_budget, total_cell_width, total_cols, 2),
    );
    let row_budget = budget_lines.saturating_sub(1); // column header line
    // reserve 1: the marker line under the grid while scrolling
    let row_win = window(
        app.cursor_row,
        total_rows,
        visible_count(row_budget, CELL_RENDER_HEIGHT, total_rows, 1),
    );

    // Header: ┌───[A]───┐ per visible column.
    let mut header_line = Line::default();
    for c in col_win.start..col_win.end {
        let label = format!("[{}]", column_to_letter(c));
        let inner = total_cell_width - 2;
        let dashes = inner.saturating_sub(label.len());
        let (left, right) = (dashes / 2, dashes - dashes / 2);
        header_line.spans.push(Span::raw(format!("┌{}", "─".repeat(left))));
        header_line.spans.push(Span::styled(label, app.styles.title));
        header_line.spans.push(Span::raw(format!("{}┐", "─".repeat(right))));
    }

    // Body rows: each visible row is a 3-line strip of cells prefixed by the
    // row number on its middle line.
    let row_prefix = " ".repeat(max_row_num_width + 1);
    let mut final_rows: Vec<Block> = Vec::new();
    #[allow(clippy::needless_range_loop)] // absolute r/c indices are the point here
    for r in row_win.start..row_win.end {
        let mut cells: Vec<Block> = Vec::new();
        for c in col_win.start..col_win.end {
            let selected = matches!(app.mode, Mode::Grid | Mode::Batch)
                && r == app.cursor_row
                && c == app.cursor_col;
            cells.push(render_cell(app, &grid[r][c], max_content_width, selected));
        }
        let strip = join_horizontal_top(cells);
        let row_num = format!("{:>width$}❭", r, width = max_row_num_width);
        let mut lines = Vec::with_capacity(strip.len());
        for (j, line) in strip.into_iter().enumerate() {
            let prefix = if j == 1 { row_num.clone() } else { row_prefix.clone() };
            lines.push(concat_lines(Line::from(Span::raw(prefix)), line));
        }
        final_rows.push(lines);
    }

    // Vertical scroll markers share one line under the grid.
    if row_win.scrolling() {
        let down = if row_win.hidden_after > 0 { "▾" } else { " " };
        let up = if row_win.hidden_before > 0 { "▴" } else { " " };
        final_rows.push(vec![styled(format!("{down} {up}"), app.styles.selected_cursor)]);
    }

    // Header padding + horizontal scroll markers flanking it.
    let padded_header = if col_win.scrolling() {
        let left = if col_win.hidden_before > 0 {
            Span::styled("◂", app.styles.selected_cursor)
        } else {
            Span::raw(" ")
        };
        let mut line = Line::from(vec![
            Span::raw(" ".repeat(max_row_num_width.saturating_sub(1))),
            left,
            Span::raw(" "),
        ]);
        line = concat_lines(line, header_line);
        if col_win.hidden_after > 0 {
            line.spans.push(Span::raw(" "));
            line.spans.push(Span::styled("▸", app.styles.selected_cursor));
        }
        line
    } else {
        concat_lines(Line::from(Span::raw(row_prefix)), header_line)
    };

    let body = join_vertical(HAlign::Center, final_rows);
    join_vertical(HAlign::Left, vec![vec![padded_header], body])
}

/// One bordered "retro" cell: ┍━━┑ / content with padding / ┕━━┙.
fn render_cell(app: &App, name: &str, max_content_width: usize, selected: bool) -> Block {
    let border = if selected { app.styles.sel_cell_border } else { app.styles.cell_border };
    let text = if selected { app.styles.sel_cell_text } else { Style::default() };

    let content =
        truncate_text(&format!("{}{}", super::batch::cell_prefix(app, name), name), max_content_width, "...");
    let content_w = line_width(&Line::from(Span::raw(content.clone())));
    let inner_width = max_content_width + 2; // 1 padding column each side

    // Total cell width = inner + 2 border columns = footprint.
    let top = format!("┍{}┑", "━".repeat(inner_width));
    let bottom = format!("┕{}┙", "━".repeat(inner_width));
    let middle = Line::from(vec![
        Span::styled(" ", border), // left border (blank in the retro border)
        Span::raw(" "),            // left padding
        Span::styled(content, text),
        Span::raw(" ".repeat(max_content_width.saturating_sub(content_w) + 1)),
        Span::styled(" ", border), // right border
    ]);

    vec![styled(top, border), middle, styled(bottom, border)]
}

pub fn column_to_letter(col: usize) -> String {
    if col > 25 {
        return "?".into();
    }
    ((b'A' + col as u8) as char).to_string()
}

/// Whether the terminal cannot fit even the minimum 2x2 grid window, plus
/// the required dimensions for the overlay.
pub fn below_minimum(app: &App) -> (bool, usize, usize) {
    let total_rows = app.grid.len();
    let total_cols = app.grid.first().map(Vec::len).unwrap_or(0);
    let min_rows = total_rows.min(2);
    let min_cols = total_cols.min(2);

    let max_row_num_width = format!("{}", total_rows.saturating_sub(1)).len();

    // Chrome floor: hidden header/counter/footer still cost one line each,
    // plus the column-header line; markers only when the axis scrolls.
    let mut req_h = APP_MARGIN_V + 3 + 1 + min_rows * CELL_RENDER_HEIGHT;
    if total_rows > min_rows {
        req_h += 1; // the ▾ ▴ marker line
    }
    let mut req_w = APP_MARGIN_H
        + max_row_num_width
        + 1
        + min_cols * cell_footprint(&app.grid).min(MIN_CELL_FOOTPRINT);
    if total_cols > min_cols {
        req_w += 2; // the appended ▸ marker
    }
    ((app.term_w as usize) < req_w || (app.term_h as usize) < req_h, req_w, req_h)
}

pub fn render_size_overlay(app: &App, req_w: usize, req_h: usize) -> Block {
    let border = Style::default().fg(super::styles::color("#FF5F5F"));
    let content = vec![
        styled("Terminal too small", app.styles.title),
        styled(
            format!("Current: {}x{}  |  Required: {req_w}x{req_h}", app.term_w, app.term_h),
            app.styles.help,
        ),
        styled("Hint: maximize the window or lower grid size (x,y)", app.styles.help),
    ];
    boxed(content, border, 1, 2)
}

/// Wrap a block in a rounded border with padding — the lipgloss bordered
/// panel used by overlays.
pub fn boxed(content: Block, border: Style, pad_v: usize, pad_h: usize) -> Block {
    let inner_w = block_width(&content) + pad_h * 2;
    let mut out = Vec::new();
    out.push(styled(format!("╭{}╮", "─".repeat(inner_w)), border));
    for _ in 0..pad_v {
        out.push(hline_padded(inner_w, border));
    }
    for line in content {
        let padded = pad_line(line, inner_w - pad_h * 2, HAlign::Center, Style::default());
        let mut l = Line::from(Span::styled("│", border));
        l.spans.push(Span::raw(" ".repeat(pad_h)));
        l = concat_lines(l, padded);
        l.spans.push(Span::raw(" ".repeat(pad_h)));
        l.spans.push(Span::styled("│", border));
        out.push(l);
    }
    for _ in 0..pad_v {
        out.push(hline_padded(inner_w, border));
    }
    out.push(styled(format!("╰{}╯", "─".repeat(inner_w)), border));
    out
}

fn hline_padded(inner_w: usize, border: Style) -> Line<'static> {
    Line::from(vec![
        Span::styled("│", border),
        Span::raw(" ".repeat(inner_w)),
        Span::styled("│", border),
    ])
}

pub fn render_footer(app: &App) -> Block {
    vec![
        Line::default(),
        Line::default(),
        Line::default(),
        styled("[ github.com/lucky7xz | {chronyx}.xyz ]", app.styles.footer),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::compose::to_string;

    fn test_app() -> App {
        let mut cfg = crate::config::rescue::rescue_config();
        cfg.apply_defaults();
        let mut app = App::new_for_tests();
        app.term_w = 120;
        app.term_h = 50;
        app.apply_config(cfg);
        app
    }

    #[test]
    fn grid_renders_headers_rows_and_cursor() {
        let app = test_app();
        let grid = render_grid(&app, 40);
        let text = to_string(&grid);
        assert!(text.contains("[A]"), "{text}");
        assert!(text.contains("[C]"), "{text}");
        assert!(text.contains("0❭"), "{text}");
        assert!(text.contains("2❭"), "{text}");
        assert!(text.contains("┍"), "{text}");
        assert!(text.contains("Exit Rescue Mode"), "{text}");
    }

    #[test]
    fn scrolling_grid_shows_markers() {
        let mut app = test_app();
        // A 9x9 grid in a small terminal must scroll both axes.
        let mut commands = Vec::new();
        for r in 0..9 {
            for c in 0..9 {
                commands.push(crate::config::Command {
                    name: format!("cell-{r}-{c}"),
                    command: "true".into(),
                    row: r,
                    col: ((b'a' + c as u8) as char).to_string(),
                    ..Default::default()
                });
            }
        }
        let cfg = crate::config::Config { x: 9, y: 9, commands, ..Default::default() };
        app.apply_config(cfg);
        app.term_w = 60;
        app.term_h = 20;
        app.cursor_row = 4;
        app.cursor_col = 4;
        let text = to_string(&render_grid(&app, 14));
        assert!(text.contains("▾"), "{text}");
        assert!(text.contains("▴"), "{text}");
        assert!(text.contains("◂"), "{text}");
        assert!(text.contains("▸"), "{text}");
    }

    #[test]
    fn size_gate_fires_when_tiny() {
        let mut app = test_app();
        app.term_w = 20;
        app.term_h = 8;
        let (too_small, req_w, req_h) = below_minimum(&app);
        assert!(too_small);
        assert!(req_w > 20 || req_h > 8);

        app.term_w = 120;
        app.term_h = 50;
        assert!(!below_minimum(&app).0);
    }

    #[test]
    fn full_view_contains_chrome() {
        let app = test_app();
        let text = to_string(&view_main(&app));
        assert!(text.contains("Grid Mode |"), "{text}");
        assert!(text.contains("PROFILE:"), "{text}");
        assert!(text.contains("THEME:"), "{text}");
        assert!(text.contains("< 0 / 0 >"), "{text}"); // rescue: zero profiles
    }
}
