//! What runs for a selection: the command line, its environment and how the
//! run ends. It only decides; starting the process is the caller's job.

mod env;
mod selection;
mod shell;

pub use env::env;
pub use selection::Selection;
pub use shell::{fallback_shell, known_shell, shell_argv, shell_names};

use crate::profile::Command;

/// Everything needed to run one entry. Making one does nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The entry's name as shown on screen.
    pub name: String,
    /// The command line; empty when there is nothing to run.
    pub argv: Vec<String>,
    /// The active profile, exported as RAKO_PROFILE.
    pub profile: String,
    /// After success, return to rako without a keypress.
    pub auto_close: bool,
    /// Capture the output and show it once the command ends.
    pub debug: bool,
}

impl Plan {
    /// Reports whether the plan has a command to run. A cell with no command
    /// for this platform, or a selection the config no longer has, has none.
    pub fn runnable(&self) -> bool {
        !self.argv.is_empty()
    }
}

/// Plans the run of sel among cells, under shell: a cell runs with its own
/// command and flags, an item with the item's. active is the active profile's
/// name.
pub fn plan_for(shell: &str, cells: &[Command], sel: Selection, active: &str) -> Plan {
    let name = sel.name(cells);
    let Some((cell, item)) = sel.resolve(cells) else {
        return Plan { name, profile: active.to_string(), ..Plan::default() };
    };
    let (command, auto_close, debug) = match item {
        Some(item) => (&item.command, item.auto_close_execution, item.debug_execution),
        None => (&cell.command, cell.auto_close_execution, cell.debug_execution),
    };
    let mut plan = plan_shell(shell, &name, command, active);
    plan.auto_close = auto_close.unwrap_or(true);
    plan.debug = debug.unwrap_or(false);
    plan
}

/// Plans running command through shell, with a cell's default flags. A blank
/// command leaves the plan with nothing to run.
pub fn plan_shell(shell: &str, name: &str, command: &str, active: &str) -> Plan {
    let mut plan = Plan { name: name.to_string(), profile: active.to_string(), auto_close: true, ..Plan::default() };
    if !command.trim().is_empty() {
        plan.argv = shell_argv(shell, command);
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::CommandItem;

    fn sel(n: usize, item: usize) -> Selection {
        Selection { n, item }
    }

    fn test_cells() -> Vec<Command> {
        vec![
            Command { name: "hello".into(), command: "echo hi".into(), ..Command::default() },
            Command {
                name: "careful".into(),
                command: "sudo reboot".into(),
                auto_close_execution: Some(false),
                debug_execution: Some(true),
                ..Command::default()
            },
            Command { name: "empty-cell".into(), ..Command::default() },
            Command { name: "blank-cell".into(), command: "   ".into(), ..Command::default() },
            Command {
                name: "folder".into(),
                items: vec![
                    CommandItem {
                        name: "child".into(),
                        command: "ls -la".into(),
                        auto_close_execution: Some(false),
                        ..CommandItem::default()
                    },
                    CommandItem { name: "bare-child".into(), ..CommandItem::default() },
                ],
                ..Command::default()
            },
        ]
    }

    fn plan(s: Selection, active: &str) -> Plan {
        plan_for("bash", &test_cells(), s, active)
    }

    #[test]
    fn top_level_command() {
        let p = plan(sel(1, 0), "work");
        assert!(p.runnable());
        assert_eq!(p.argv, ["bash", "-lc", "echo hi"]);
        assert!(p.auto_close && !p.debug);
        assert_eq!((p.name.as_str(), p.profile.as_str()), ("hello", "work"));
    }

    #[test]
    fn flag_overrides() {
        let p = plan(sel(2, 0), "");
        assert!(!p.auto_close && p.debug);
    }

    #[test]
    fn dropdown_item() {
        let p = plan(sel(5, 1), "");
        assert_eq!(p.argv, ["bash", "-lc", "ls -la"]);
        assert!(!p.auto_close, "the item's own flag counts");
        assert_eq!(p.name, "child");
    }

    #[test]
    fn configured_but_empty() {
        for s in [sel(3, 0), sel(4, 0), sel(5, 2)] {
            assert!(!plan(s, "").runnable(), "{s:?}");
        }
    }

    // A number past the profile's commands, or an item past the folder's end.
    #[test]
    fn not_found() {
        for s in [sel(9, 0), sel(5, 9)] {
            let p = plan(s, "");
            assert!(!p.runnable(), "{s:?}");
            assert_eq!(p.name, "", "there is no such entry");
        }
    }

    // rako run resolves its cell by address and plans it here; a blank
    // command must come out as nothing to run, the same as it does for the grid.
    #[test]
    fn shell_plan() {
        let p = plan_shell("sh", "cell", "echo hi", "work");
        assert_eq!(p.argv, ["sh", "-c", "echo hi"]);
        assert!(p.name == "cell" && p.profile == "work" && p.auto_close && !p.debug);
        for blank in ["", "   ", "\t\n"] {
            assert!(!plan_shell("sh", "cell", blank, "work").runnable(), "{blank:?}");
        }
    }
}
