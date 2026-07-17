//! Rescue Mode configuration and defaults.
//! Mirrors drako's internal/config/rescue.go and defaults.go.

use crate::paths;

use super::types::{Command, Config, InputConfig};

/// A minimal "Safe Mode" configuration with tools to help the user fix a
/// broken configuration.
pub fn rescue_config() -> Config {
    let default_shell = if cfg!(target_os = "windows") {
        "powershell" // 5.1 ships with Windows; users with PowerShell 7 can set "pwsh"
    } else {
        "bash"
    };

    // Used only to build the "Edit Config" / "Open Config Dir" helper
    // commands; resolution has already succeeded by the time rescue mode
    // can run.
    let config_dir = paths::config_dir().unwrap_or_default();
    let config_path = paths::config_file(&config_dir);
    let edit_cmd = format!("rako open {}", config_path.display());
    let open_dir_cmd = format!("rako open {}", config_dir.display());

    let cell = |name: &str, command: String, description: &str, row: i64, col: &str| Command {
        name: name.into(),
        command,
        description: description.into(),
        row,
        col: col.into(),
        ..Default::default()
    };

    Config {
        x: 3,
        y: 3,
        theme: "dracula".into(), // A safe, dark theme
        numb_modifier: "alt".into(),
        default_shell: default_shell.into(),
        lock_timeout_minutes: Some(5),
        auto_lock_enabled: Some(true),
        keys: InputConfig {
            explain: "e".into(),
            inventory: "i".into(),
            path_grid_mode: "tab".into(),
            lock: "r".into(),
            profile_prev: "o".into(),
            profile_next: "p".into(),
            edit_file: "e".into(),
            leader: "m".into(),
            ..Default::default()
        },
        commands: vec![
            cell(
                "Reset Core (config & profile)",
                "rako purge --config".into(),
                "Resets config.toml to defaults.\n\n• Your old config.toml will be moved to trash/. Note that if the Core profile has been removed, this will reinitialize it too\n• Use this to fix syntax errors in config.toml.\n• Rako will exit after this operation.",
                0,
                "a",
            ),
            cell(
                "Remove Core Profile",
                "rako purge --target core".into(),
                "Removes your core.profile.toml.\n\n• Use this if the core profile layout is broken.",
                1,
                "a",
            ),
            cell(
                "Remove Another Profile",
                "rako purge --interactive".into(),
                "Select a profile to remove.\n\n• Useful if a specific profile is broken and crashing Rako.\n• The profile will be moved to trash/.",
                2,
                "a",
            ),
            cell(
                "Edit Config",
                edit_cmd,
                "Opens the main configuration file in your default editor.\n\n• Use this to fix syntax errors in config.toml.\n• If this file is broken, Rako falls back to this Rescue mode.\n\nTip: You can switch to a working profile right now with 'o' (prev) or 'p' (next).",
                0,
                "b",
            ),
            cell(
                "Documentation",
                "rako open https://github.com/lucky7xz/drako".into(),
                "Opens the deck documentation in your browser.\n\n• Check the syntax reference.\n• Find examples of valid profiles.\n\nTip: You can switch to a working profile right now with 'o' (prev) or 'p' (next).",
                0,
                "c",
            ),
            cell(
                "Open Config Dir",
                open_dir_cmd,
                "Opens the configuration directory.\n\n• Delete or fix broken profiles here.\n• Move unfinished profiles to a 'collection' subfolder to hide them.\n\nTip: You can switch to a working profile right now with 'o' (prev) or 'p' (next).",
                1,
                "b",
            ),
            cell(
                "Reload Config",
                "true".into(), // No-op, but triggers an update loop because execution finishes
                "Forces a reload of the configuration.\nRako automatically reloads on file save, but you can use this to manually retry.\n\nTip: You can switch to a working profile right now with 'o' (prev) or 'p' (next).",
                1,
                "c",
            ),
            cell(
                "Exit Rescue Mode",
                "true".into(), // Intercepted by UI
                "Reloads your profiles and returns to whatever is equipped.\n\n• If no profiles are equipped, you stay in Rescue mode.",
                2,
                "b",
            ),
            cell(
                "Restore Bootstrap Files",
                "rako restore-bootstrap".into(),
                "Restores any bootstrap files that are missing — the core deck, starter decks like ssh-utils, themes, and specs.\n\n• Use this if you stashed or deleted files shipped with rako and want them back.\n• Existing files are never overwritten.",
                2,
                "c",
            ),
        ],
        ..Default::default()
    }
}

impl Config {
    /// Fill in any missing fields with default values so the configuration
    /// is valid and complete. Also computes the navigation key sets.
    pub fn apply_defaults(&mut self) {
        let defaults = rescue_config();

        if self.numb_modifier.trim().is_empty() {
            self.numb_modifier = defaults.numb_modifier;
        }
        if self.default_shell.trim().is_empty() {
            self.default_shell = defaults.default_shell;
        }
        if self.theme.trim().is_empty() {
            self.theme = defaults.theme;
        }
        if self.auto_lock_enabled.is_none() {
            self.auto_lock_enabled = Some(true);
        }

        let key_defaults = [
            (&mut self.keys.explain, defaults.keys.explain),
            (&mut self.keys.inventory, defaults.keys.inventory),
            (&mut self.keys.path_grid_mode, defaults.keys.path_grid_mode),
            (&mut self.keys.lock, defaults.keys.lock),
            (&mut self.keys.profile_prev, defaults.keys.profile_prev),
            (&mut self.keys.profile_next, defaults.keys.profile_next),
            (&mut self.keys.edit_file, defaults.keys.edit_file),
            (&mut self.keys.leader, defaults.keys.leader),
        ];
        for (key, default) in key_defaults {
            if key.trim().is_empty() {
                *key = default;
            }
        }

        self.keys.init_controls();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::grid;

    #[test]
    fn rescue_config_is_a_valid_3x3_grid() {
        let cfg = rescue_config();
        assert_eq!((cfg.x, cfg.y), (3, 3));
        assert_eq!(cfg.theme, "dracula");
        assert_eq!(cfg.numb_modifier, "alt");
        assert_eq!(cfg.lock_timeout_minutes, Some(5));
        assert_eq!(cfg.auto_lock_enabled, Some(true));
        grid::validate_config(&cfg).unwrap();
        // Self-repair cells reference rako, not drako.
        assert!(cfg.commands.iter().any(|c| c.command == "rako purge --config"));
        assert!(cfg.commands.iter().any(|c| c.name == "Exit Rescue Mode"));
        assert_eq!(cfg.keys.explain, "e");
        assert_eq!(cfg.keys.leader, "m");
    }

    #[test]
    fn defaults_fill_missing_only() {
        let mut cfg = Config { default_shell: "fish".into(), ..Default::default() };
        cfg.apply_defaults();
        assert_eq!(cfg.default_shell, "fish"); // kept
        assert_eq!(cfg.numb_modifier, "alt");
        assert_eq!(cfg.theme, "dracula");
        assert_eq!(cfg.auto_lock_enabled, Some(true));
        assert_eq!(cfg.keys.inventory, "i");
        assert_eq!(cfg.keys.path_grid_mode, "tab");
        assert!(!cfg.keys.nav_up.is_empty()); // controls initialized

        let mut custom = Config::default();
        custom.keys.explain = "x".into();
        custom.apply_defaults();
        assert_eq!(custom.keys.explain, "x"); // kept
        assert_eq!(custom.keys.lock, "r");
    }
}
