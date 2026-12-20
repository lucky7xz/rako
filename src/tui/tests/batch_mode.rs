//! drako's batch_mode_test.go.

use super::setup::{cell, folder, grid, key, model_with, pick_named};
use crate::launch::Selection;
use crate::tui::model::{Cmd, Mode, Model};

/// A 2x2 grid: "one" (A0) and "two" (B0) are runnable, "folder" (A1) is a
/// dropdown without its own command, B1 is empty.
pub(super) fn batch_test_model() -> Model {
    model_with(
        grid(2, 2, vec![cell("one", "echo 1", 0, "a"), cell("two", "echo 2", 0, "b"), folder("folder", 1, "a", &[("child", "true")])]),
        Mode::Batch,
    )
}

fn press(m: &mut Model, name: &str) -> Vec<Cmd> {
    m.update_batch_mode(&key(name))
}

/// A mark per cell name.
fn cell_marks(m: &Model, names: &[&str]) -> Vec<Selection> {
    names.iter().map(|n| pick_named(m, n, 0)).collect()
}

#[test]
fn the_mark_toggles() {
    let mut m = batch_test_model();
    press(&mut m, " ");
    assert_eq!(m.batch.mark(pick_named(&m, "one", 0)), 1, "space must mark the cursor cell");
    press(&mut m, " ");
    assert_eq!(m.batch.mark(pick_named(&m, "one", 0)), 0, "space again must unmark");
}

#[test]
fn a_folder_cell_is_not_markable() {
    let mut m = batch_test_model();
    (m.grid_nav.cursor_row, m.grid_nav.cursor_col) = (1, 0); // "folder"
    press(&mut m, " ");
    assert_eq!(m.batch.mark(pick_named(&m, "folder", 0)), 0, "cells without a direct command must not be markable");
    assert!(!m.profile.status_message.is_empty(), "refusing a mark should explain itself in the status line");
}

#[test]
fn the_cap_is_nine() {
    let mut m = batch_test_model();
    m.batch.marked = cell_marks(&m, &["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9"]);
    press(&mut m, " ");
    assert_eq!(m.batch.mark(pick_named(&m, "one", 0)), 0, "the tenth mark must be refused");
    assert!(m.profile.status_message.contains('9'), "the status should state the cap, got {:?}", m.profile.status_message);
}

#[test]
fn launch_collects_in_selection_order() {
    let mut m = batch_test_model();
    // Mark "two" first, then "one": the launch follows the marking, not the
    // grid, because the order decides how cells group into tabs.
    for k in ["right", " ", "left", " "] {
        press(&mut m, k);
    }
    // Enter opens the layout dialog; a second Enter accepts it and launches.
    press(&mut m, "enter");
    let cmds = press(&mut m, "enter");
    assert_eq!(m.selected_batch, [pick_named(&m, "two", 0), pick_named(&m, "one", 0)]);
    assert!(cmds.contains(&Cmd::Quit), "the launch must quit the TUI to hand the terminal over: {cmds:?}");
    assert!(!m.quitting, "a batch launch relaunches the TUI afterwards: quitting must stay false");
}

#[test]
fn launch_with_nothing_marked() {
    let mut m = batch_test_model();
    press(&mut m, "enter");
    assert!(m.selected_batch.is_empty(), "enter with no marks must not launch");
    assert!(!m.profile.status_message.is_empty(), "an empty launch should explain itself");
}

// Esc and q cancel: the footer offers both, and q is the cancel key
// everywhere else.
#[test]
fn esc_and_q_cancel_and_clear() {
    for k in ["esc", "q"] {
        let mut m = batch_test_model();
        m.batch.marked = cell_marks(&m, &["one"]);
        press(&mut m, k);
        assert_eq!(m.mode, Mode::Grid, "{k} must return to the grid");
        assert!(m.batch.marked.is_empty(), "{k}: cancel must clear the marks");
    }
}

#[test]
fn navigation_still_moves() {
    let mut m = batch_test_model();
    press(&mut m, "right");
    assert_eq!(m.grid_nav.cursor_col, 1, "navigation must keep working in batch mode");
}

#[test]
fn quick_nav_jumps() {
    let mut m = batch_test_model();
    press(&mut m, "2");
    assert_eq!(m.grid_nav.cursor_col, 1, "quick-nav must work in batch mode");
    // The jump composes with marking: space marks the cell jumped to.
    press(&mut m, " ");
    assert_ne!(m.batch.mark(pick_named(&m, "two", 0)), 0, "space after a quick-nav jump should mark the target cell");
}
