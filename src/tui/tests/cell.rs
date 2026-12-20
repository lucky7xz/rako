//! drako's cell_test.go.

use super::setup::{cell, grid, key, model_with};
use crate::tui::model::{Action, Mode, Model, Session};

/// Two cells called "same" side by side, the cursor on the second.
fn same_name_model(mode: Mode) -> Model {
    let mut m = model_with(grid(2, 1, vec![cell("same", "echo FIRST", 0, "a"), cell("same", "echo SECOND", 0, "b")]), mode);
    m.grid_nav.cursor_col = 1;
    m
}

// With two cells of one name, the cell under the cursor is the one explained
// and the one run.
#[test]
fn same_named_cells_the_cell_under_the_cursor_runs() {
    let mut m = same_name_model(Mode::Grid);
    m.update_grid_mode(&key("e"));
    let shown = m.active_detail.as_ref().map(|d| d.value.clone());
    assert_eq!(shown.as_deref(), Some("echo SECOND"), "explain shows the second cell's command");

    let mut m = same_name_model(Mode::Grid);
    m.update_grid_mode(&key("enter"));
    let out = m.outcome();
    assert!(
        out.action == Action::Run && out.plans.len() == 1 && out.plans[0].argv.join(" ").contains("echo SECOND"),
        "enter runs {out:?}, want the second cell's command"
    );
}

// Marking the second cell of a name marks it, and leaves the first alone.
#[test]
fn same_named_cells_are_marked_apart() {
    let mut m = same_name_model(Mode::Batch);
    m.grid_nav.cursor_col = 0;
    m.update_batch_mode(&key(" "));
    m.grid_nav.cursor_col = 1;
    m.update_batch_mode(&key(" "));
    let marked = &m.batch.marked;
    assert!(marked.len() == 2 && marked[0] != marked[1], "marks = {marked:?}, want both cells, told apart");
}

// After a run the cursor returns to the square it was on, not to the first
// cell of that name.
#[test]
fn same_named_cells_the_cursor_returns_to_its_square() {
    let mut m = same_name_model(Mode::Grid);
    let s = m.session();
    m.grid_nav.cursor_col = 0;
    m.restore(&s);
    assert_eq!(m.grid_nav.cursor_col, 1);
}

// A cell that moved while a command ran is still followed by its name.
#[test]
fn restore_follows_a_cell_that_moved() {
    let mut m = same_name_model(Mode::Grid);
    m.grid_nav.grid = vec![vec!["other".into(), "moved".into()]];
    m.restore(&Session { cell: "moved".into(), row: 0, col: 0, ..Session::default() });
    assert_eq!(m.grid_nav.cursor_col, 1);
}
