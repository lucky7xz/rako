//! The grid screen's keys, and the cursor moving over the grid.

use std::time::Duration;

use super::inventory::InventoryModel;
use super::key::Key;
use super::model::{Cmd, DetailState, GridNav, Mode, Model, Msg};
use super::update::{digit, is_down, is_left, is_right, is_up};
use crate::profile::{self, Command};
use crate::settings::{Action, InputConfig, ScreenId};

impl Model {
    pub(super) fn update_grid_mode(&mut self, key: &Key) -> Vec<Cmd> {
        // A pending leader sequence consumes the next key, whatever it is.
        if self.leader.pending {
            return self.handle_leader_continuation(key);
        }
        let act = self.config.screen(ScreenId::Grid).act(&key.name);
        match act {
            Action::Leader => return self.arm_leader(),
            Action::Jump => return self.quick_nav(digit(key)),
            _ => {}
        }
        // Any non-numeric key cancels a navigation sequence in progress.
        self.grid_nav.cancel();

        match act {
            Action::Quit | Action::Back => {
                self.quitting = true;
                return vec![Cmd::Quit];
            }
            // Glassroot blocks these two before they get here.
            Action::OpenInventory => {
                self.mode = Mode::Inventory;
                self.inventory = InventoryModel::init(&self.profile.config_dir);
            }
            Action::PathMode => {
                self.mode = Mode::Path;
                self.path.clear_search(); // a filter left from the last visit would hide directories
            }
            Action::Move => {
                self.grid_nav.step(&self.config.keys, key);
            }
            Action::Explain => {
                let selected = self.cursor_name();
                if selected.trim().is_empty() {
                    return Vec::new();
                }
                self.previous_mode = self.mode;
                self.active_detail = Some(match self.cursor_cell() {
                    Some((cmd, _)) => {
                        let text = if cmd.command.trim().is_empty() { "A folder. Enter opens it." } else { &cmd.command };
                        new_command_detail(
                            &cmd.name,
                            &self.run_address(Some(cmd), 0),
                            text,
                            &cmd.description,
                            cmd.auto_close_execution,
                            &self.path.current_path,
                        )
                    }
                    // Not found in config.
                    None => DetailState {
                        title: selected,
                        key_label: "Command".into(),
                        value: "Error: command not found".into(),
                        meta: vec![("CWD".into(), self.path.current_path.clone())],
                        of_cell: true,
                        ..DetailState::default()
                    },
                });
                self.mode = Mode::Info;
            }
            Action::Confirm => {
                // Exit Rescue Mode: reload the bundle and land on whatever is
                // actually equipped; with nothing equipped this resolves back
                // to the rescue grid.
                if self.cursor_name() == "Exit Rescue Mode" {
                    return vec![Cmd::Send(Msg::ReloadProfiles)];
                }
                let Some((cmd, sel)) = self.cursor_cell() else {
                    return Vec::new();
                };
                if cmd.items.is_empty() {
                    // A single command: run it.
                    self.selected = sel;
                    return vec![Cmd::Quit];
                }
                // A folder: open its dropdown.
                self.dropdown.items = cmd.items.clone();
                self.dropdown.row = self.grid_nav.cursor_row;
                self.dropdown.col = self.grid_nav.cursor_col;
                self.dropdown.selected_idx = 0;
                self.mode = Mode::Dropdown;
            }
            _ => {}
        }
        Vec::new()
    }

    /// The name the grid shows under the cursor; "" for an empty square.
    fn cursor_name(&self) -> String {
        let g = &self.grid_nav;
        g.grid.get(g.cursor_row).and_then(|r| r.get(g.cursor_col)).cloned().unwrap_or_default()
    }

    /// Handles one 1-9 keypress (as a 0-based index) of the two-step
    /// column-then-row jump. The first press selects a column, parks on its
    /// first populated row, and arms a 500ms timer; a second press while that
    /// timer is live selects a row within the chosen column and briefly
    /// flashes it as a "locked in" confirmation.
    pub(super) fn quick_nav(&mut self, target: usize) -> Vec<Cmd> {
        let nav = &mut self.grid_nav;
        if nav.nav_pending {
            // Second press: choose a row within the already-selected column.
            nav.nav_pending = false;
            let last_row = find_last_populated_row(&nav.grid, nav.cursor_col).unwrap_or(0);
            nav.cursor_row = target.min(last_row);
            nav.flash_active = true;
            nav.flash_seq += 1;
            return vec![Cmd::After(Duration::from_millis(280), Msg::RowFlashTimeout(nav.flash_seq))];
        }
        // First press: choose a column, parking on its first populated row. A
        // fresh sequence starting mid-flash shouldn't leave the old row's
        // flash showing alongside the new column highlight.
        nav.flash_active = false;
        let Some(last_col) = find_last_populated_col(&nav.grid) else {
            return Vec::new();
        };
        nav.cursor_col = target.min(last_col);
        nav.cursor_row = find_first_populated_row(&nav.grid, nav.cursor_col);
        nav.nav_pending = true;
        nav.nav_seq += 1;
        vec![Cmd::After(Duration::from_millis(500), Msg::NavTimeout(nav.nav_seq))]
    }

    /// What rako run takes for the cell shown, or its item n if n > 0
    /// ("core:A0"); "" when that wouldn't reach the cell on screen, as in
    /// rescue.
    pub(super) fn run_address(&self, shown: Option<&Command>, n: usize) -> String {
        let (Some(shown), Some(p)) = (shown, self.profile.profiles.get(self.profile.active_index)) else {
            return String::new();
        };
        let cmds = &p.profile.commands;
        match profile::find_cell(cmds, &shown.address()).map(|i| &cmds[i]) {
            Some(own) if own.name == shown.name && own.command == shown.command => {
                let addr = if n > 0 { own.item_address(n) } else { own.address() };
                format!("{}:{addr}", p.name)
            }
            _ => String::new(),
        }
    }
}

/// Builds the info popup for a command. value arrives resolved, so callers
/// keep their own empty-command text; an empty address is left out.
pub(super) fn new_command_detail(
    title: &str,
    address: &str,
    value: &str,
    description: &str,
    auto_close: Option<bool>,
    cwd: &str,
) -> DetailState {
    let mut meta = Vec::new();
    if !address.is_empty() {
        meta.push(("Address".to_string(), address.to_string()));
    }
    // Unset means close.
    meta.push(("Auto-close".to_string(), auto_close.unwrap_or(true).to_string()));
    meta.push(("CWD".to_string(), cwd.to_string()));
    DetailState {
        title: title.to_string(),
        key_label: "Command".into(),
        value: value.to_string(),
        description: description.to_string(),
        meta,
        of_cell: true,
        scroll_offset: 0,
    }
}

impl GridNav {
    /// Moves the cursor when key is a direction key, and reports whether it
    /// was one. Grid mode and batch mode both steer the cursor this way.
    pub(super) fn step(&mut self, keys: &InputConfig, key: &Key) -> bool {
        if is_up(keys, key) {
            self.move_cursor(-1, 0);
        } else if is_down(keys, key) {
            self.move_cursor(1, 0);
        } else if is_left(keys, key) {
            self.move_cursor(0, -1);
        } else if is_right(keys, key) {
            self.move_cursor(0, 1);
        } else {
            return false;
        }
        true
    }

    /// Jumps to the nearest filled cell in the given direction (one of
    /// row_dir, col_dir is -1 or 1). The first cell found at the smallest
    /// distance wins; with none that way, the cursor stays.
    fn move_cursor(&mut self, row_dir: i64, col_dir: i64) {
        let mut best: Option<(i64, usize, usize)> = None;
        for (r, row) in self.grid.iter().enumerate() {
            for (c, val) in row.iter().enumerate() {
                if val.is_empty() || (r == self.cursor_row && c == self.cursor_col) {
                    continue;
                }
                let row_diff = r as i64 - self.cursor_row as i64;
                let col_diff = c as i64 - self.cursor_col as i64;
                // That way: the cell lies on the side the key points to.
                let that_way = row_dir * row_diff > 0 || col_dir * col_diff > 0;
                // Squared distance orders cells exactly as the distance does.
                let dist = row_diff * row_diff + col_diff * col_diff;
                if that_way && best.is_none_or(|(d, _, _)| dist < d) {
                    best = Some((dist, r, c));
                }
            }
        }
        if let Some((_, r, c)) = best {
            (self.cursor_row, self.cursor_col) = (r, c);
        }
    }

    /// Ends a quicknav sequence and any flash in progress.
    pub(super) fn cancel(&mut self) {
        self.nav_pending = false;
        self.flash_active = false;
    }

    /// Pulls the cursor back inside the grid bounds after the grid changes
    /// shape (e.g. a profile switch to a smaller layout).
    pub(super) fn clamp_cursor(&mut self) {
        let Some(first) = self.grid.first() else { return };
        self.cursor_row = self.cursor_row.min(self.grid.len() - 1);
        if !first.is_empty() {
            self.cursor_col = self.cursor_col.min(first.len() - 1);
        }
    }
}

/// The index of the last column that has any content in any row.
fn find_last_populated_col(grid: &[Vec<String>]) -> Option<usize> {
    grid.iter().filter_map(|row| row.iter().rposition(|cell| !cell.is_empty())).max()
}

/// The index of the last row in the column that has content.
fn find_last_populated_row(grid: &[Vec<String>], col: usize) -> Option<usize> {
    grid.iter().rposition(|row| row.get(col).is_some_and(|cell| !cell.is_empty()))
}

/// The index of the first row in the column that has content; 0 when none has.
fn find_first_populated_row(grid: &[Vec<String>], col: usize) -> usize {
    grid.iter().position(|row| row.get(col).is_some_and(|cell| !cell.is_empty())).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(rows: &[&[&str]], at: (usize, usize)) -> GridNav {
        GridNav {
            grid: rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect(),
            cursor_row: at.0,
            cursor_col: at.1,
            ..GridNav::default()
        }
    }

    #[test]
    fn the_cursor_jumps_to_the_nearest_filled_cell_that_way() {
        let rows: &[&[&str]] = &[&["a", "", "c"], &["", "", ""], &["g", "", "i"]];
        let mut g = nav(rows, (0, 0));
        g.move_cursor(0, 1);
        assert_eq!((g.cursor_row, g.cursor_col), (0, 2), "over the empty square");
        g.move_cursor(1, 0);
        assert_eq!((g.cursor_row, g.cursor_col), (2, 2));
        g.move_cursor(0, 1);
        assert_eq!((g.cursor_row, g.cursor_col), (2, 2), "nothing that way: the cursor stays");
        g.move_cursor(-1, 0);
        assert_eq!((g.cursor_row, g.cursor_col), (0, 2));
    }

    #[test]
    fn populated_rows_and_columns() {
        let g = nav(&[&["a", "", ""], &["", "b", ""], &["", "c", ""]], (0, 0));
        assert_eq!(find_last_populated_col(&g.grid), Some(1));
        assert_eq!(find_last_populated_row(&g.grid, 1), Some(2));
        assert_eq!(find_first_populated_row(&g.grid, 1), 1);
        assert_eq!(find_last_populated_row(&g.grid, 2), None);
        assert_eq!(find_first_populated_row(&g.grid, 2), 0);
        assert_eq!(find_last_populated_col(&[]), None);
    }

    #[test]
    fn clamp_pulls_the_cursor_inside() {
        let mut g = nav(&[&["a", "b"], &["c", "d"]], (5, 7));
        g.clamp_cursor();
        assert_eq!((g.cursor_row, g.cursor_col), (1, 1));
        let mut empty = nav(&[], (3, 3));
        empty.clamp_cursor();
        assert_eq!((empty.cursor_row, empty.cursor_col), (3, 3));
    }

    #[test]
    fn a_command_detail_leaves_out_an_empty_address() {
        let d = new_command_detail("T", "", "echo", "desc", None, "/w");
        assert_eq!(d.meta, [("Auto-close".to_string(), "true".to_string()), ("CWD".to_string(), "/w".to_string())]);
        let d = new_command_detail("T", "core:A0", "echo", "", Some(false), "/w");
        assert_eq!(d.meta[0], ("Address".to_string(), "core:A0".to_string()));
        assert_eq!(d.meta[1].1, "false");
        assert!(d.of_cell);
    }
}
