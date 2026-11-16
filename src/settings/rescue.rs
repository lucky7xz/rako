use std::path::Path;

use super::{Config, FILE_NAME, InputConfig};
use crate::profile::Command;

/// Keeps s one argument for the rescue shell, spaces and quotes included (a
/// home directory can hold both).
fn shell_quote(shell: &str, s: &str) -> String {
    if shell == "powershell" {
        format!("'{}'", s.replace('\'', "''"))
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The config rako ships with: what rescue mode runs on and what
/// apply_defaults fills gaps from.
pub(super) fn factory_settings() -> Config {
    // PowerShell 5.1 ships with Windows; users with PowerShell 7 can set "pwsh".
    let default_shell = if cfg!(windows) { "powershell" } else { "bash" };
    Config {
        x: 3,
        y: 3,
        theme: "dracula".into(), // a safe, dark theme
        numb_modifier: "alt".into(),
        default_shell: default_shell.into(),
        lock_timeout_minutes: Some(5),
        auto_lock_enabled: Some(true),
        keys: InputConfig {
            explain: "e".into(),
            inventory: "i".into(),
            path_grid_mode: "tab".into(),
            lock: "r".into(),
            session_lock: "r".into(),
            profile_prev: "o".into(),
            profile_next: "p".into(),
            edit_file: "e".into(),
            delete: "delete".into(),
            path_search: "e".into(),
            toggle_hidden: ".".into(),
            leader: "m".into(),
            help: "?".into(),
            ..InputConfig::default()
        },
        ..Config::default()
    }
}

/// A minimal "Safe Mode" configuration: tools to help the user fix a broken
/// one. config_dir is rako's config directory; two of the cells open it, or
/// the settings file inside it.
pub fn rescue_config(config_dir: &Path) -> Config {
    let mut cfg = factory_settings();

    let config_path = config_dir.join(FILE_NAME);
    let edit_cmd = format!("rako open {}", shell_quote(&cfg.default_shell, &config_path.to_string_lossy()));
    let open_dir_cmd = format!("rako open {}", shell_quote(&cfg.default_shell, &config_dir.to_string_lossy()));

    const TIP: &str = "Tip: You can switch to a working profile right now with 'o' (prev) or 'p' (next).";
    let cell = |name: &str, command: &str, description: String, row: i64, col: &str| Command {
        name: name.into(),
        command: command.into(),
        description,
        row,
        col: col.into(),
        ..Command::default()
    };

    cfg.commands = vec![
        // Left top: the cell the cursor lands on when rescue opens. The
        // command is intercepted by the UI.
        cell(
            "Exit Rescue Mode",
            "true",
            "Reloads your profiles and returns to whatever is equipped.\n\n• If no profiles are equipped, you stay in Rescue mode.".into(),
            0,
            "a",
        ),
        cell(
            "Remove Core Profile",
            "rako purge --target core",
            "Removes your core.profile.toml.\n\n• Use this if the core profile layout is broken.".into(),
            1,
            "a",
        ),
        cell(
            "Remove Another Profile",
            "rako purge --interactive",
            "Select a profile to remove.\n\n• Useful if a specific profile is broken and crashing Rako.\n• The profile will be moved to trash/.".into(),
            2,
            "a",
        ),
        cell(
            "Edit Config",
            &edit_cmd,
            format!("Opens the main configuration file in your default editor.\n\n• Use this to fix syntax errors in config.toml.\n• If this file is broken, Rako falls back to this Rescue mode.\n\n{TIP}"),
            0,
            "b",
        ),
        cell(
            "Documentation",
            "rako open https://github.com/lucky7xz/drako",
            format!("Opens the Drako documentation in your browser.\n\n• Check the syntax reference.\n• Find examples of valid profiles.\n\n{TIP}"),
            0,
            "c",
        ),
        cell(
            "Open Config Dir",
            &open_dir_cmd,
            format!("Opens the configuration directory.\n\n• Delete or fix broken profiles here.\n• Move unfinished profiles to a 'collection' subfolder to hide them.\n\n{TIP}"),
            1,
            "b",
        ),
        // "exit 0" is a no-op in bash and PowerShell alike; finishing triggers the reload.
        cell(
            "Reload Config",
            "exit 0",
            format!("Forces a reload of the configuration.\nRako automatically reloads on file save, but you can use this to manually retry.\n\n{TIP}"),
            1,
            "c",
        ),
        // Center bottom: the most destructive cell, farthest from the entry cursor.
        cell(
            "Reset Core (config & profile)",
            "rako purge --config",
            "Resets config.toml to defaults.\n\n• Your old config.toml will be moved to trash/. Note that if the Core profile has been removed, this will reinitialize it too\n• Use this to fix syntax errors in config.toml.\n• Rako will exit after this operation.".into(),
            2,
            "b",
        ),
        cell(
            "Restore Bootstrap Files",
            "rako restore-bootstrap",
            "Restores any bootstrap files that are missing — the core deck, starter decks like ssh-101, themes, and specs.\n\n• Use this if you stashed or deleted files shipped with rako and want them back.\n• Existing files are never overwritten.".into(),
            2,
            "c",
        ),
    ];
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile;

    #[test]
    fn rescue_grid_is_complete_and_sound() {
        let cfg = rescue_config(Path::new("/home/u/.config/rako"));
        assert_eq!((cfg.x, cfg.y, cfg.commands.len()), (3, 3, 9));
        let pf = profile::File { x: cfg.x, y: cfg.y, commands: cfg.commands.clone(), ..Default::default() };
        assert!(profile::flaws(&pf).is_empty());
        assert_eq!(cfg.commands[0].name, "Exit Rescue Mode");
        assert!(cfg.commands.iter().any(|c| c.command == "rako purge --config"));
    }

    // The rescue cells that open the config hand rako open one argument,
    // whatever the path holds (macOS: "Application Support"; names like O'Brien).
    #[test]
    fn open_cells_quote_the_path_whole() {
        let cfg = rescue_config(Path::new("/tmp/Application Support/o'brien/rako"));
        let edit = cfg.commands.iter().find(|c| c.name == "Edit Config").unwrap();
        assert_eq!(edit.command, "rako open '/tmp/Application Support/o'\\''brien/rako/config.toml'");
        let dir = cfg.commands.iter().find(|c| c.name == "Open Config Dir").unwrap();
        assert_eq!(dir.command, "rako open '/tmp/Application Support/o'\\''brien/rako'");
        assert_eq!(shell_quote("powershell", "C:\\o'b"), "'C:\\o''b'");
    }
}
