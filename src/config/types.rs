//! Core data shapes shared across rako. Field names and semantics mirror
//! drako's internal/config/types.go so existing deck files stay compatible.

/// One entry in a command dropdown ([[commands.items]]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandItem {
    pub name: String,
    pub command: String,
    pub description: String,
    pub auto_close_execution: Option<bool>,
    pub debug_execution: Option<bool>,
}

/// A grid command ([[commands]]). `command` is already platform-resolved.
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
}

/// Global configuration from config.toml.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppSettings {
    pub default_shell: String,
    pub numb_modifier: String,
    pub profile: String,
    pub lock_timeout_minutes: Option<i64>,
    pub auto_lock_enabled: Option<bool>,
    pub env_whitelist: Vec<String>,
    pub env_blocklist: Vec<String>,
    pub theme: String,
    pub keys: InputConfig,
}

/// Runtime configuration: settings + active profile overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub theme: String,
    pub header_art: Option<String>,
    pub default_shell: String,
    pub numb_modifier: String,
    pub x: i64,
    pub y: i64,
    pub profile: String,
    pub lock_timeout_minutes: Option<i64>,
    pub auto_lock_enabled: Option<bool>,
    pub env_whitelist: Vec<String>,
    pub env_blocklist: Vec<String>,
    pub keys: InputConfig,
    pub commands: Vec<Command>,
}

/// Content of one *.profile.toml file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileFile {
    pub x: i64,
    pub y: i64,
    pub theme: String,
    pub header_art: Option<String>,
    pub shell: Option<String>,
    pub assets: Option<Vec<String>>,
    pub commands: Vec<Command>,
}

/// Metadata and content of a discovered profile.
#[derive(Debug, Clone)]
pub struct ProfileInfo {
    pub name: String,
    pub path: String,
    pub profile: ProfileFile,
}

/// Details about a broken profile file.
#[derive(Debug, Clone)]
pub struct ProfileParseError {
    pub name: String,
    pub path: String,
    pub err: String,
}

/// The base config, effective config, and profile data as loaded from disk.
#[derive(Debug, Clone)]
pub struct ConfigBundle {
    pub base: Config,
    pub config: Config,
    pub profiles: Vec<ProfileInfo>,
    pub active_index: usize,
    pub config_dir: std::path::PathBuf,
    pub locked_name: String,
    pub broken: Vec<ProfileParseError>,
    /// Names the profile that was requested on this load (via the pivot lock,
    /// the session, or config.toml) but no longer exists, forcing the drop
    /// into Rescue Mode. Empty on every other path.
    pub dropped_profile: String,
}

/// TUI state that survives restarts: the locked profile and equipped order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PivotFile {
    pub locked: String,
    pub equipped_order: Vec<String>,
}

/// User-configurable keybindings and toggles ([keys] in config.toml).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputConfig {
    pub disable_wasd_bindings: bool,
    pub disable_vim_bindings: bool,

    pub explain: String,
    pub inventory: String,
    pub path_grid_mode: String,
    pub lock: String,
    pub profile_prev: String,
    pub profile_next: String,
    pub edit_file: String,
    pub leader: String,

    // Computed navigation sets, not read from TOML.
    pub nav_up: Vec<String>,
    pub nav_down: Vec<String>,
    pub nav_left: Vec<String>,
    pub nav_right: Vec<String>,
}

impl InputConfig {
    /// Populate the navigation sets from the disable flags. Call after load.
    pub fn init_controls(&mut self) {
        let sets: [(&mut Vec<String>, &str, &str, &str); 4] = [
            (&mut self.nav_up, "up", "w", "k"),
            (&mut self.nav_down, "down", "s", "j"),
            (&mut self.nav_left, "left", "a", "h"),
            (&mut self.nav_right, "right", "d", "l"),
        ];
        for (set, arrow, wasd, vim) in sets {
            set.clear();
            set.push(arrow.into());
            if !self.disable_wasd_bindings {
                set.push(wasd.into());
            }
            if !self.disable_vim_bindings {
                set.push(vim.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_controls_builds_nav_sets() {
        let mut keys = InputConfig::default();
        keys.init_controls();
        assert_eq!(keys.nav_up, vec!["up", "w", "k"]);
        assert_eq!(keys.nav_left, vec!["left", "a", "h"]);

        let mut no_vim = InputConfig { disable_vim_bindings: true, ..Default::default() };
        no_vim.init_controls();
        assert_eq!(no_vim.nav_down, vec!["down", "s"]);

        let mut arrows_only = InputConfig {
            disable_vim_bindings: true,
            disable_wasd_bindings: true,
            ..Default::default()
        };
        arrows_only.init_controls();
        assert_eq!(arrows_only.nav_right, vec!["right"]);
    }
}
