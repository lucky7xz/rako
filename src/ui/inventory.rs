//! Inventory mode: arrange equipped vs stashed profiles with pick-up-and-
//! place, apply via reconcile, and edit files in the user's editor.
//! Mirrors drako's ui/inventory_update.go, ui/inventory_view.go,
//! core/inventory.go, ui/editor.go.

use std::path::{Path, PathBuf};

use ratatui::text::{Line, Span};

use super::compose::{Block, HAlign, block_width, join_horizontal_top, join_vertical, plain, styled};
use super::layout::calculate_layout;
use super::{App, Mode};
use crate::paths;
use crate::profiles::PROFILE_SUFFIX;

pub const LIST_VISIBLE: usize = 0;
pub const LIST_INVENTORY: usize = 1;

/// The staged arrangement: equipped and stashed filenames plus the held item.
#[derive(Debug, Default, Clone)]
pub struct InventoryState {
    pub visible: Vec<String>,
    pub inventory: Vec<String>,
    pub held_item: Option<String>,
}

impl InventoryState {
    pub fn list(&self, list_id: usize) -> &Vec<String> {
        if list_id == LIST_VISIBLE { &self.visible } else { &self.inventory }
    }

    fn list_mut(&mut self, list_id: usize) -> &mut Vec<String> {
        if list_id == LIST_VISIBLE { &mut self.visible } else { &mut self.inventory }
    }

    /// Remove the item at index from the list and hold it.
    pub fn pick_up(&mut self, list_id: usize, index: usize) -> Result<(), String> {
        if self.held_item.is_some() {
            return Err("already holding an item".into());
        }
        let list = self.list_mut(list_id);
        if index >= list.len() {
            return Err("index out of bounds".into());
        }
        self.held_item = Some(list.remove(index));
        Ok(())
    }

    /// Insert the held item into the list at index (clamped).
    pub fn place(&mut self, list_id: usize, index: usize) -> Result<(), String> {
        let Some(item) = self.held_item.take() else {
            return Err("no item held".into());
        };
        let list = self.list_mut(list_id);
        let index = index.min(list.len());
        list.insert(index, item);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct InventoryModel {
    pub state: InventoryState,
    pub cursor: usize,
    /// 0 visible list, 1 inventory list, 2 apply button, 3 rescue button.
    pub focused_list: usize,
    pub status: String,
    pub err: Option<String>,
    /// A file the user asked to edit; the event loop suspends the TUI for it.
    pub pending_edit: Option<PathBuf>,
}

impl InventoryModel {
    pub fn init(config_dir: &Path) -> InventoryModel {
        let inventory_dir = paths::inventory_dir(config_dir);
        if let Err(e) = std::fs::create_dir_all(&inventory_dir) {
            return InventoryModel { err: Some(e.to_string()), ..Default::default() };
        }
        let list_files = |dir: &Path| -> Result<Vec<String>, String> {
            Ok(crate::profiles::list(dir)?.into_iter().map(|e| e.file).collect())
        };
        let visible_files = match list_files(config_dir) {
            Ok(f) => f,
            Err(e) => return InventoryModel { err: Some(e), ..Default::default() },
        };
        let inventory = match list_files(&inventory_dir) {
            Ok(f) => f,
            Err(e) => return InventoryModel { err: Some(e), ..Default::default() },
        };

        // Order the visible list by the persisted equipped_order; leftovers
        // follow alphabetically.
        let mut visible = Vec::new();
        let mut remaining = visible_files;
        if let Ok(pf) = crate::config::pivot::read_pivot(config_dir) {
            for n in &pf.equipped_order {
                if let Some(pos) =
                    remaining.iter().position(|f| f.trim_end_matches(PROFILE_SUFFIX) == n)
                {
                    visible.push(remaining.remove(pos));
                }
            }
        }
        remaining.sort();
        visible.extend(remaining);

        InventoryModel {
            state: InventoryState { visible, inventory, held_item: None },
            ..Default::default()
        }
    }

    /// The highlighted list item's current on-disk location. Staged moves
    /// don't matter: disk is unchanged until Apply Changes runs.
    fn selected_file_path(&self, config_dir: &Path) -> Option<PathBuf> {
        if self.focused_list > LIST_INVENTORY {
            return None;
        }
        let name = self.state.list(self.focused_list).get(self.cursor)?;
        Some(if self.focused_list == LIST_VISIBLE {
            config_dir.join(name)
        } else {
            paths::inventory_dir(config_dir).join(name)
        })
    }
}

pub fn update(app: &mut App, key: &str) {
    if app.inventory.err.is_some() {
        // Any key dismisses an error.
        app.mode = Mode::Grid;
        app.inventory.err = None;
        return;
    }

    let keys = app.config.keys.clone();
    match key {
        "q" | "esc" => {
            app.present_next_broken_profile(); // return to next error or grid
        }
        "ctrl+c" => app.quitting = true,
        k if keys.nav_up.iter().any(|n| n == k) => {
            if app.inventory.focused_list > 0 {
                app.inventory.focused_list -= 1;
                app.inventory.cursor = 0;
            }
        }
        k if keys.nav_down.iter().any(|n| n == k) => {
            if app.inventory.focused_list < 3 {
                app.inventory.focused_list += 1;
                app.inventory.cursor = 0;
            }
        }
        k if keys.nav_left.iter().any(|n| n == k) => {
            if app.inventory.focused_list <= LIST_INVENTORY && app.inventory.cursor > 0 {
                app.inventory.cursor -= 1;
            }
        }
        k if keys.nav_right.iter().any(|n| n == k) => {
            if app.inventory.focused_list <= LIST_INVENTORY {
                let len = app.inventory.state.list(app.inventory.focused_list).len();
                if app.inventory.cursor + 1 < len {
                    app.inventory.cursor += 1;
                }
            }
        }
        k if k == keys.path_grid_mode => {
            // Reuse tab for focus cycling across lists and buttons.
            app.inventory.focused_list = (app.inventory.focused_list + 1) % 4;
            app.inventory.cursor = 0;
        }
        k if k == keys.edit_file => {
            if app.glassroot {
                // Unreachable (glassroot gates inventory itself), kept as
                // defense in depth: an editor is a shell.
                return;
            }
            if app.inventory.state.held_item.is_some() {
                app.inventory.status = "Place the held item before editing".into();
                return;
            }
            let Some(path) = app.inventory.selected_file_path(&app.profile.config_dir) else {
                return;
            };
            if !path.exists() {
                app.inventory.status = "Cannot edit: file not found".into();
                return;
            }
            app.inventory.pending_edit = Some(path);
        }
        "enter" | " " => confirm(app),
        _ => {}
    }
}

fn confirm(app: &mut App) {
    let inv = &mut app.inventory;
    if inv.focused_list == 2 {
        // Apply: reconcile disk to the arranged visible list, persist order.
        let desired: Vec<String> = inv
            .state
            .visible
            .iter()
            .map(|v| v.trim_end_matches(PROFILE_SUFFIX).to_string())
            .collect();
        if let Err(e) = crate::profiles::reconcile(&app.profile.config_dir, &desired) {
            inv.err = Some(format!("apply inventory changes failed: {e}"));
            return;
        }
        if let Err(e) = crate::config::pivot::write_pivot_equipped_order(&app.profile.config_dir, &desired) {
            log::warn!("could not write equipped order: {e}");
        }
        app.reload_bundle();
        return;
    }
    if inv.focused_list == 3 {
        // Rescue Mode button.
        app.mode = Mode::Grid;
        let mut cfg = crate::config::rescue::rescue_config();
        cfg.apply_defaults();
        app.apply_config(cfg);
        return;
    }

    if inv.state.held_item.is_none() {
        if let Err(e) = inv.state.pick_up(inv.focused_list, inv.cursor) {
            inv.status = e;
        } else {
            let len = inv.state.list(inv.focused_list).len();
            if inv.cursor >= len && len > 0 {
                inv.cursor = len - 1;
            }
        }
    } else if let Err(e) = inv.state.place(inv.focused_list, inv.cursor) {
        inv.status = e;
    }
}

pub fn view(app: &App) -> Block {
    let inv = &app.inventory;
    if let Some(err) = &inv.err {
        return join_vertical(
            HAlign::Center,
            vec![vec![
                styled("Error", app.styles.error_title),
                styled(err.clone(), app.styles.error_text),
                plain(""),
                styled("Press any key to return to the grid.", app.styles.help),
            ]],
        );
    }

    let layout = calculate_layout(app.term_w, app.term_h, &app.config);
    let mut blocks: Vec<Block> = Vec::new();

    if layout.show_header {
        blocks.push(title_box(app, "Inventory Management"));
        blocks.push(vec![Line::default()]);
    }

    blocks.push(vec![styled("Equipped Items", app.styles.list_header)]);
    blocks.push(render_inventory_grid(app, &inv.state.visible, LIST_VISIBLE));
    blocks.push(vec![Line::default()]);
    blocks.push(vec![styled("Inventory Items", app.styles.list_header)]);
    blocks.push(render_inventory_grid(app, &inv.state.inventory, LIST_INVENTORY));
    blocks.push(vec![Line::default()]);

    let apply_style =
        if inv.focused_list == 2 { app.styles.selected_button } else { app.styles.button };
    blocks.push(vec![styled("   [ Apply Changes ]   ", apply_style)]);
    blocks.push(vec![Line::default()]);
    let rescue_style =
        if inv.focused_list == 3 { app.styles.selected_rescue_button } else { app.styles.rescue_button };
    blocks.push(vec![styled("   [ Rescue Mode ]   ", rescue_style)]);
    blocks.push(vec![Line::default()]);

    let held = match &inv.state.held_item {
        Some(item) => Line::from(vec![
            Span::styled("Holding: ", app.styles.help),
            Span::styled(item.clone(), app.styles.selected_item),
        ]),
        None => plain(" "),
    };
    blocks.push(vec![held]);
    if !inv.status.is_empty() {
        blocks.push(vec![styled(inv.status.clone(), app.styles.help)]);
    }

    if layout.show_footer {
        blocks.push(vec![Line::default()]);
        blocks.push(vec![styled(
            "↑/↓/tab: Switch Grid | ←/→: Move | space/enter: Lift/Place | e: Edit | q/esc: Back",
            app.styles.help,
        )]);
        blocks.push(vec![styled(
            format!("{} | {}", crate::cli::APP_NAME, crate::cli::version()),
            app.styles.help,
        )]);
    }

    join_vertical(HAlign::Center, blocks)
}

fn title_box(app: &App, title: &str) -> Block {
    let border = app.styles.cell_border;
    let inner = title.len() + 2;
    vec![
        styled(format!("╔{}╗", "═".repeat(inner)), border),
        Line::from(vec![
            Span::styled("║ ", border),
            Span::styled(title.to_string(), app.styles.title),
            Span::styled(" ║", border),
        ]),
        styled(format!("╚{}╝", "═".repeat(inner)), border),
    ]
}

/// Profile names as bordered cells, wrapped into rows that fit the terminal.
fn render_inventory_grid(app: &App, names: &[String], list_id: usize) -> Block {
    let focused = app.inventory.focused_list == list_id;
    let placeholder = vec![" (empty) ".to_string()];
    let items = if names.is_empty() { &placeholder } else { names };

    let mut cells: Vec<Block> = Vec::new();
    for (i, name) in items.iter().enumerate() {
        let selected = focused && (names.is_empty() || i == app.inventory.cursor);
        cells.push(bordered_cell(app, name, selected));
    }

    let cell_width = cells.first().map(|c| block_width(c)).unwrap_or(1).max(1);
    let per_line = ((app.term_w as usize) / cell_width).max(1);

    let mut rows: Vec<Block> = Vec::new();
    for chunk in cells.chunks(per_line) {
        rows.push(join_horizontal_top(chunk.to_vec()));
    }
    join_vertical(HAlign::Left, rows)
}

fn bordered_cell(app: &App, name: &str, selected: bool) -> Block {
    let border = if selected { app.styles.sel_cell_border } else { app.styles.cell_border };
    let text = if selected { app.styles.sel_cell_text } else { ratatui::style::Style::default() };
    let width = unicode_width::UnicodeWidthStr::width(name) + 2;
    vec![
        styled(format!("┍{}┑", "━".repeat(width)), border),
        Line::from(vec![
            Span::styled("  ", border),
            Span::styled(name.to_string(), text),
            Span::styled("  ", border),
        ]),
        styled(format!("┕{}┙", "━".repeat(width)), border),
    ]
}

/// Pick the user's editor: $VISUAL, $EDITOR (either may carry arguments),
/// then common fallbacks.
pub fn resolve_editor() -> Result<Vec<String>, String> {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(v) = std::env::var(var) {
            let parts: Vec<String> = v.split_whitespace().map(String::from).collect();
            if !parts.is_empty() {
                return Ok(parts);
            }
        }
    }
    for candidate in ["nano", "vim", "vi"] {
        if crate::core::exec::look_path(candidate).is_some() {
            return Ok(vec![candidate.to_string()]);
        }
    }
    if cfg!(windows) {
        return Ok(vec!["notepad".to_string()]);
    }
    Err("no editor found: set $EDITOR".into())
}

/// Suspend the TUI, run the editor on `path`, resume, then reload and show a
/// validity verdict (drako's tea.ExecProcess + afterEdit).
pub fn run_editor(
    app: &mut App,
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    path: &Path,
) -> std::io::Result<()> {
    let edit_result = match resolve_editor() {
        Err(e) => Err(e),
        Ok(editor) => {
            crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen)?;
            crossterm::terminal::disable_raw_mode()?;
            let status = std::process::Command::new(&editor[0])
                .args(&editor[1..])
                .arg(path)
                .status();
            crossterm::terminal::enable_raw_mode()?;
            crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
            terminal.clear()?;
            match status {
                Ok(_) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    };
    after_edit(app, path, edit_result);
    Ok(())
}

/// React to the editor closing: reload everything, let the broken-profile
/// queue take over if the edit broke an equipped profile, otherwise return
/// to the inventory with a validity verdict.
fn after_edit(app: &mut App, path: &Path, result: Result<(), String>) {
    if let Err(e) = result {
        app.inventory.status = format!("Edit failed: {e}");
        app.mode = Mode::Inventory;
        return;
    }

    match crate::config::load::reload_config(&app.profile.session_profile) {
        Err(e) => {
            app.inventory.status = format!("Reload failed: {e}");
            app.mode = Mode::Inventory;
        }
        Ok(bundle) => {
            app.apply_bundle(bundle.clone());
            if !bundle.broken.is_empty() {
                if app.glassroot {
                    app.fail_glassroot();
                    return;
                }
                app.profile.pending_errors.extend(bundle.broken);
                app.profile.error_queue_active = true;
                app.present_next_broken_profile();
                return;
            }

            // Rebuild the inventory (validity may have changed), keep cursor.
            let prev_focus = app.inventory.focused_list;
            let prev_cursor = app.inventory.cursor;
            app.inventory = InventoryModel::init(&app.profile.config_dir);
            app.inventory.focused_list = prev_focus;
            app.inventory.cursor = prev_cursor;
            if prev_focus <= LIST_INVENTORY {
                let len = app.inventory.state.list(prev_focus).len();
                if app.inventory.cursor >= len {
                    app.inventory.cursor = len.saturating_sub(1);
                }
            }

            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let target = crate::config::platform::detect_runtime_target();
            app.inventory.status = match crate::config::discover::check_profile_file(path, &target) {
                Err(e) => format!("⚠️ {name} has errors: {e}"),
                Ok(()) => format!("✓ Saved: {name}"),
            };
            app.mode = Mode::Inventory;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_up_and_place() {
        let mut s = InventoryState {
            visible: vec!["a".into(), "b".into()],
            inventory: vec!["c".into()],
            held_item: None,
        };
        s.pick_up(LIST_VISIBLE, 1).unwrap();
        assert_eq!(s.held_item.as_deref(), Some("b"));
        assert_eq!(s.visible, vec!["a"]);
        assert!(s.pick_up(LIST_VISIBLE, 0).is_err()); // already holding

        s.place(LIST_INVENTORY, 0).unwrap();
        assert_eq!(s.inventory, vec!["b", "c"]);
        assert!(s.place(LIST_INVENTORY, 0).is_err()); // nothing held

        s.pick_up(LIST_INVENTORY, 0).unwrap();
        s.place(LIST_INVENTORY, 99).unwrap(); // clamped to the end
        assert_eq!(s.inventory, vec!["c", "b"]);
        assert!(s.pick_up(LIST_VISIBLE, 5).is_err()); // out of bounds
    }

    #[test]
    fn init_orders_by_pivot() {
        let dir = std::env::temp_dir().join(format!("rako-inv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["aa.profile.toml", "bb.profile.toml", "cc.profile.toml"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        crate::config::pivot::write_pivot_equipped_order(&dir, &["bb".into(), "cc".into()]).unwrap();
        let inv = InventoryModel::init(&dir);
        assert_eq!(inv.state.visible, vec!["bb.profile.toml", "cc.profile.toml", "aa.profile.toml"]);
    }
}
