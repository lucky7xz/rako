//! drako's batch_mode_test.go.

use super::setup::{cell, folder, grid, model_with};
use crate::tui::model::{Mode, Model};

/// A 2x2 grid: "one" (A0) and "two" (B0) are runnable, "folder" (A1) is a
/// dropdown without its own command, B1 is empty.
pub(super) fn batch_test_model() -> Model {
    model_with(
        grid(2, 2, vec![cell("one", "echo 1", 0, "a"), cell("two", "echo 2", 0, "b"), folder("folder", 1, "a", &[("child", "true")])]),
        Mode::Batch,
    )
}
