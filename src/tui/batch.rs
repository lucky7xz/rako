//! Batch mode: mark several cells, launch them together in a multiplexer. All
//! state lives in BatchState; the dropdown's keys and the explain popup's
//! keys are here too, as they share its marks.

use super::grid::new_command_detail;
use super::key::Key;
use super::model::{Cmd, Mode, Model};
use super::update::{digit, is_left, is_up};
use super::viewport::page_offset;
use crate::launch::Selection;
use crate::multiplex::{self, MAX_COMMANDS};
use crate::profile::Command;
use crate::settings::{Action, ScreenId};

#[derive(Debug, Clone, Default)]
pub(super) struct BatchState {
    /// The marked cells or folder items in marking order: the launch order,
    /// which decides how cells group into tabs.
    pub marked: Vec<Selection>,
    /// Scopes the mark set to the open folder's items: an inside batch never
    /// mixes with grid cells, and vice versa.
    pub dropdown: bool,
    /// The layout being chosen: None while marking, set once the dialog opens.
    pub tabs: Option<Vec<usize>>,
    /// 0 for the tab-count field, 1..=tabs for a tab's pane count.
    pub focus: usize,
}

impl BatchState {
    /// Reports whether the layout dialog is open.
    pub(super) fn choosing(&self) -> bool {
        self.tabs.is_some()
    }

    /// sel's 1-based position in the mark set, or 0 when unmarked.
    pub(super) fn mark(&self, sel: Selection) -> usize {
        self.marked.iter().position(|m| *m == sel).map_or(0, |i| i + 1)
    }

    /// Adds sel to the mark set or drops it, keeping the rest in order.
    fn toggle(&mut self, sel: Selection) {
        match self.marked.iter().position(|m| *m == sel) {
            Some(i) => {
                self.marked.remove(i);
            }
            None => self.marked.push(sel),
        }
    }
}

/// Reports whether a grid cell can join a batch: it must resolve to a direct,
/// non-empty command. Folder cells and platform-empty cells stay out.
pub(super) fn markable(cell: Option<&Command>) -> bool {
    cell.is_some_and(|c| !c.name.is_empty() && !c.command.is_empty() && c.items.is_empty())
}

impl Model {
    /// The single availability check for every batch entry point: glassroot's
    /// policy, then a reachable multiplexer. The commands say why not.
    fn batch_gate(&mut self) -> Result<(), Vec<Cmd>> {
        if !self.allow_batch() {
            return Err(self.set_profile_status("Batch unavailable here", false));
        }
        match (self.batch_backend)(self.config.batch_force_tmux) {
            Ok(()) => Ok(()),
            Err(e) => Err(self.set_profile_status(&e, false)),
        }
    }

    /// Gates and switches into batch mode with an empty mark set.
    pub(super) fn enter_batch_mode(&mut self) -> Vec<Cmd> {
        if let Err(cmds) = self.batch_gate() {
            return cmds;
        }
        self.batch = BatchState::default();
        self.mode = Mode::Batch;
        Vec::new()
    }

    /// Starts marking the open folder's items; the mode stays the dropdown's:
    /// marking is a property of the mark set, not a new mode.
    fn enter_dropdown_batch(&mut self) -> Vec<Cmd> {
        if let Err(cmds) = self.batch_gate() {
            return cmds;
        }
        self.batch = BatchState { dropdown: true, ..BatchState::default() };
        Vec::new()
    }

    /// Marks or unmarks sel, unless the batch is full.
    fn toggle_mark(&mut self, sel: Selection) -> Vec<Cmd> {
        if self.batch.mark(sel) == 0 && self.batch.marked.len() >= MAX_COMMANDS {
            return self.set_profile_status("Batch is full (9 max)", false);
        }
        self.batch.toggle(sel);
        Vec::new()
    }

    /// Toggles the mark on the folder item under the selector.
    fn mark_dropdown_item(&mut self) -> Vec<Cmd> {
        let Some(item) = self.dropdown.items.get(self.dropdown.selected_idx) else {
            return Vec::new();
        };
        if item.command.is_empty() {
            return self.set_profile_status("Item not batchable", false);
        }
        // By position: two items in a folder may share a name.
        let Some((_, mut sel)) = self.dropdown_cell() else {
            return Vec::new();
        };
        sel.item = self.dropdown.selected_idx + 1;
        self.toggle_mark(sel)
    }

    /// Navigation as usual; Space toggles the cursor cell's mark, Enter
    /// launches everything marked, Esc cancels. Marks live only in
    /// BatchState: the grid itself never learns about them.
    pub(super) fn update_batch_mode(&mut self, key: &Key) -> Vec<Cmd> {
        // The layout dialog owns every key once it is open.
        if self.batch.choosing() {
            return self.update_batch_dialog(key);
        }
        // Quick navigation works exactly like grid mode: digits jump the cursor.
        let act = self.config.screen(ScreenId::BatchMarking).act(&key.name);
        if act == Action::Jump {
            return self.quick_nav(digit(key));
        }
        // Any non-numeric key ends a quick-nav sequence in progress.
        self.grid_nav.cancel();

        match act {
            Action::Back => {
                self.batch = BatchState::default();
                self.mode = Mode::Grid;
            }
            Action::Mark => {
                let cell = self.cursor_cell().map(|(cell, sel)| (markable(Some(cell)), sel));
                return match cell {
                    Some((true, sel)) => self.toggle_mark(sel),
                    _ => self.set_profile_status("Cell not batchable", false),
                };
            }
            Action::Launch => return self.begin_launch(),
            Action::Move => {
                self.grid_nav.step(&self.config.keys, key);
            }
            _ => {}
        }
        Vec::new()
    }

    // The layout dialog: after Enter, before launch. It edits one value, how
    // the marked cells split into tabs, with two knobs. The tab count re-runs
    // the distribution; a tab's pane count moves a single pane between tabs.

    /// Opens the dialog, or launches a single cell straight away: it has only
    /// one layout.
    fn begin_launch(&mut self) -> Vec<Cmd> {
        match self.batch.marked.len() {
            0 => self.set_profile_status("Nothing marked", false),
            1 => self.launch_batch(),
            n => {
                self.batch.tabs = Some(multiplex::distribute(n, multiplex::min_tabs(n)));
                self.batch.focus = 0;
                Vec::new()
            }
        }
    }

    /// Hands the marked cells and their layout to the host and quits; the TUI
    /// starts again once the batch is done.
    fn launch_batch(&mut self) -> Vec<Cmd> {
        self.selected_batch = self.batch.marked.clone();
        self.selected_tabs = self.batch.tabs.clone().unwrap_or_default();
        vec![Cmd::Quit]
    }

    /// Consumes a key while the layout dialog is open.
    fn update_batch_dialog(&mut self, key: &Key) -> Vec<Cmd> {
        let tabs = self.batch.tabs.as_ref().map_or(0, Vec::len);
        match self.config.screen(ScreenId::BatchLayout).act(&key.name) {
            Action::Back => {
                self.batch.tabs = None;
                self.batch.focus = 0;
            }
            Action::Launch => return self.launch_batch(),
            // The fields sit in a row, so left/right picks one and up/down
            // changes the value it holds.
            Action::MoveH => {
                self.batch.focus = if is_left(&self.config.keys, key) {
                    self.batch.focus.saturating_sub(1)
                } else {
                    (self.batch.focus + 1).min(tabs)
                };
            }
            Action::MoveV => {
                let delta = if is_up(&self.config.keys, key) { 1 } else { -1 };
                return self.adjust_layout(delta);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Applies delta to the focused field: the tab count redistributes every
    /// cell, a tab's pane count moves one pane and leaves the count alone.
    fn adjust_layout(&mut self, delta: i32) -> Vec<Cmd> {
        let n = self.batch.marked.len();
        let Some(tabs) = self.batch.tabs.clone() else {
            return Vec::new();
        };
        if self.batch.focus == 0 {
            let k = (tabs.len() as i32 + delta).clamp(multiplex::min_tabs(n) as i32, n as i32) as usize;
            self.batch.tabs = Some(multiplex::distribute(n, k));
            return Vec::new();
        }
        match multiplex::shift(&tabs, self.batch.focus - 1, delta) {
            Some(moved) => {
                self.batch.tabs = Some(moved);
                Vec::new()
            }
            None => self.set_profile_status("No room to move that pane", false),
        }
    }

    // ── The folder's dropdown ────────────────────────────────────────

    pub(super) fn update_dropdown_mode(&mut self, key: &Key) -> Vec<Cmd> {
        // The layout dialog owns every key once it is open, the leader included.
        if self.batch.choosing() {
            return self.update_batch_dialog(key);
        }
        // The key table knows the folder in three states: after the leader
        // (the only continuation is b, start marking; everything else is
        // swallowed), marking for a batch (space, enter and esc belong to the
        // batch), and plain.
        let act = self.act(key);
        if self.leader.pending {
            self.leader.pending = false;
            return if act == Action::Batch { self.enter_dropdown_batch() } else { Vec::new() };
        }
        let items = self.dropdown.items.len();
        match act {
            Action::Leader => return self.arm_leader(),
            Action::Jump => {
                // Past the last item, select the last.
                if items > 0 {
                    self.dropdown.selected_idx = digit(key).min(items - 1);
                }
            }
            Action::Back => {
                if self.batch.dropdown {
                    // End marking, keep the dropdown open; the next esc/q closes it.
                    self.batch = BatchState::default();
                } else {
                    self.mode = Mode::Grid;
                    self.dropdown.items.clear();
                }
            }
            Action::Mark => return self.mark_dropdown_item(),
            Action::Launch => return self.begin_launch(),
            Action::MoveV => {
                if is_up(&self.config.keys, key) {
                    self.dropdown.selected_idx = self.dropdown.selected_idx.saturating_sub(1);
                } else if self.dropdown.selected_idx + 1 < items {
                    self.dropdown.selected_idx += 1;
                }
            }
            Action::Explain => {
                let Some(item) = self.dropdown.items.get(self.dropdown.selected_idx) else {
                    return Vec::new();
                };
                let parent = self.dropdown_cell().map(|(cell, _)| cell);
                let title = match parent {
                    Some(p) if !p.name.trim().is_empty() => format!("{}: {}", p.name, item.name),
                    _ => item.name.clone(),
                };
                let text = if item.command.trim().is_empty() { "Error: no command configured" } else { &item.command };
                let detail = new_command_detail(
                    &title,
                    &self.run_address(parent, self.dropdown.selected_idx + 1),
                    text,
                    &item.description,
                    item.auto_close_execution,
                    &self.path.current_path,
                );
                self.previous_mode = self.mode;
                self.active_detail = Some(detail);
                self.mode = Mode::Info;
            }
            Action::Confirm => {
                // Run the selected dropdown item.
                if self.dropdown.selected_idx < items
                    && let Some((_, mut sel)) = self.dropdown_cell()
                {
                    sel.item = self.dropdown.selected_idx + 1;
                    self.selected = sel;
                    return vec![Cmd::Quit];
                }
            }
            _ => {}
        }
        Vec::new()
    }

    // ── The explain popup ────────────────────────────────────────────

    pub(super) fn update_info_mode(&mut self, key: &Key) -> Vec<Cmd> {
        let act = self.config.screen(ScreenId::ExplainPopup).act(&key.name);
        let copy = match &self.active_detail {
            Some(d) if act == Action::Copy && self.allow_copy() => vec![Cmd::Copy(d.value.clone())],
            _ => Vec::new(),
        };
        if self.profile.error_queue_active {
            // Always hand over to the queue: it handles running out, and the
            // drop into rescue.
            self.present_next_broken_profile();
            return copy;
        }
        if act == Action::Scroll && self.active_detail.is_some() {
            let layout = self.explain_layout();
            if let Some(d) = &mut self.active_detail
                && let Some(offset) = page_offset(&key.name, d.scroll_offset, layout.viewport_h, layout.max_offset)
            {
                d.scroll_offset = offset;
            }
            return Vec::new();
        }
        if act == Action::Copy && !self.allow_copy() {
            return Vec::new();
        }
        // Any other key closes the popup; the copy key copies on its way out.
        self.mode = self.previous_mode;
        self.active_detail = None;
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_keep_their_order() {
        let sel = |n| Selection { n, item: 0 };
        let mut b = BatchState::default();
        b.toggle(sel(3));
        b.toggle(sel(1));
        b.toggle(sel(2));
        assert_eq!((b.mark(sel(3)), b.mark(sel(1)), b.mark(sel(2)), b.mark(sel(9))), (1, 2, 3, 0));
        b.toggle(sel(1));
        assert_eq!((b.mark(sel(3)), b.mark(sel(2)), b.mark(sel(1))), (1, 2, 0));
        assert!(!b.choosing());
    }

    #[test]
    fn only_a_direct_command_can_be_marked() {
        let cell = |name: &str, command: &str, items: usize| Command {
            name: name.into(),
            command: command.into(),
            items: vec![Default::default(); items],
            ..Command::default()
        };
        assert!(markable(Some(&cell("a", "echo", 0))));
        assert!(!markable(Some(&cell("", "echo", 0))));
        assert!(!markable(Some(&cell("a", "", 0))));
        assert!(!markable(Some(&cell("a", "echo", 1))));
        assert!(!markable(None));
    }
}
