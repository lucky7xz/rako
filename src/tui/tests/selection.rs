//! drako's selection_test.go.

use super::setup::{cell, folder, grid, key, model_with};
use crate::tui::model::{Mode, Model};

/// Folders "git" (A0) and "docker" (B0) each hold an item named "Status",
/// and a plain cell "Logs" (C0) shares its name with a git item.
fn two_folders() -> Model {
    model_with(
        grid(3, 1, vec![
            folder("git", 0, "a", &[("Status", "git status"), ("Logs", "git log")]),
            folder("docker", 0, "b", &[("Status", "docker ps")]),
            cell("Logs", "journalctl -f", 0, "c"),
        ]),
        Mode::Grid,
    )
}

#[test]
fn dropdown_choice_runs_the_item_from_its_own_folder() {
    let mut m = two_folders();
    m.grid_nav.cursor_col = 1; // docker
    m.update_grid_mode(&key("enter"));
    m.update_dropdown_mode(&key("enter"));
    let got = m.selected.resolve(&m.config.commands);
    assert!(
        matches!(got, Some((_, Some(item))) if item.command == "docker ps"),
        "docker → Status ({:?}) resolves to {got:?}, want docker ps",
        m.selected
    );
}

#[test]
fn grid_cell_runs_itself_not_a_folder_item_of_the_same_name() {
    let mut m = two_folders();
    m.grid_nav.cursor_col = 2; // Logs cell
    m.update_grid_mode(&key("enter"));
    let got = m.selected.resolve(&m.config.commands);
    assert!(
        matches!(got, Some((c, None)) if c.command == "journalctl -f"),
        "Logs cell resolves to {got:?}, want the cell itself"
    );
}
