//! What a profile file is: its cells and their dropdown items, how the text
//! decodes and validates, which command a platform gets, and where each cell
//! sits on the grid. It works on bytes and values only; reading files is the
//! caller's job.

mod decode;
mod grid;
mod lint;

pub use decode::{Written, decode, written_commands};
pub use grid::{build_grid, covered_by, find_cell, flaws, parse_address, placed, shown_at};
pub use lint::{DISTRO_KEYWORDS, Finding, Level, lint, variant_keys};

/// A single item in a command dropdown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandItem {
    pub name: String,
    pub command: String,
    pub description: String,
    pub auto_close_execution: Option<bool>,
    pub debug_execution: Option<bool>,
    /// Keeps rako run from executing it; only the grid can.
    pub danger: bool,
}

/// A grid command.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Command {
    pub name: String,
    pub command: String,
    pub row: i64,
    pub col: String,
    pub description: String,
    pub auto_close_execution: Option<bool>,
    pub debug_execution: Option<bool>,
    pub items: Vec<CommandItem>,
    /// Keeps rako run from executing it; on a folder, every item too.
    pub danger: bool,
}

/// The content of a profile file (e.g. core.profile.toml), with every command
/// already chosen for one platform.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct File {
    pub x: i64,
    pub y: i64,
    pub theme: String,
    pub header_art: Option<String>,
    pub shell: Option<String>,
    pub assets: Option<Vec<String>>,
    pub commands: Vec<Command>,
}
