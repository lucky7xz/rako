//! What config.toml means: its fields and keybindings, the defaults that fill
//! its gaps, the rescue grid rako falls back to, the theme palettes, and how
//! the active profile is laid over it all. It works on bytes and values only;
//! reading files is the caller's job.

mod keymap;
mod keys_lint;
mod rescue;
mod themes;

pub use keymap::{Action, Bind, Screen, ScreenId};
pub use keys_lint::key_findings;
pub use rescue::rescue_config;
pub use themes::{ThemeConfig, UiColors, default_theme, hex_rgb, map_theme_to_ui, merge_themes};

use crate::profile::{self, Finding, Level};
use crate::tomlx::{self, Fields};

/// The settings file's name inside the config directory.
pub const FILE_NAME: &str = "config.toml";

/// The settings in effect: what config.toml says, with the active profile
/// laid over it (its grid size and commands always; its theme, header art and
/// shell when it sets them).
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
    pub batch_force_tmux: bool,
    pub keys: InputConfig,
    pub commands: Vec<profile::Command>,
}

/// The user-configurable keybindings and toggles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputConfig {
    // Toggles for standard navigation sets
    pub disable_wasd: bool,
    pub disable_vim: bool,

    // Configurable single-key actions
    pub explain: String,
    pub inventory: String,
    pub path_grid_mode: String,
    pub lock: String,
    /// Pressed with numb_modifier (alt+r by default); blanks the session
    /// behind the pump slider. Separate from lock, which anchors a profile.
    pub session_lock: String,
    pub profile_prev: String,
    pub profile_next: String,
    pub edit_file: String,
    /// Trashes the highlighted profile from the inventory.
    pub delete: String,
    // In path mode: filter the directory listing, and show hidden entries.
    pub path_search: String,
    pub toggle_hidden: String,
    /// Arms a two-key sequence: leader then 'b' (batch mode) or 1-9 (switch
    /// profile). The modifier chord (alt+1-9) still works.
    pub leader: String,
    /// Opens the key sheet: every key for every screen.
    pub help: String,

    // Computed sets for fast lookup
    pub nav_up: Vec<String>,
    pub nav_down: Vec<String>,
    pub nav_left: Vec<String>,
    pub nav_right: Vec<String>,
}

impl InputConfig {
    /// Populates the navigation sets from the disable flags. Call after
    /// loading the config.
    pub fn init_controls(&mut self) {
        let sets = [
            (&mut self.nav_up, "up", "w", "k"),
            (&mut self.nav_down, "down", "s", "j"),
            (&mut self.nav_left, "left", "a", "h"),
            (&mut self.nav_right, "right", "d", "l"),
        ];
        for (set, arrow, wasd, vim) in sets {
            *set = vec![arrow.to_string()]; // always include arrow keys
            if !self.disable_wasd {
                set.push(wasd.to_string());
            }
            if !self.disable_vim {
                set.push(vim.to_string());
            }
        }
    }
}

/// Reads config.toml into the base Config: no commands, those only ever come
/// from a profile. The second value lists every key path that matched no
/// setting, e.g. "keys.lader"; the error is a TOML error.
pub fn decode(raw: &[u8]) -> Result<(Config, Vec<String>), String> {
    let doc = tomlx::parse(raw)?;
    let mut f = Fields::new(&doc);
    let mut base = Config {
        default_shell: f.string("default_shell")?.unwrap_or_default(),
        numb_modifier: f.string("numb_modifier")?.unwrap_or_default(),
        profile: f.string("profile")?.unwrap_or_default(),
        lock_timeout_minutes: f.int("lock_timeout_minutes")?,
        auto_lock_enabled: f.boolean("auto_lock_enabled")?,
        batch_force_tmux: f.boolean("batch_force_tmux")?.unwrap_or(false),
        theme: f.string("theme")?.unwrap_or_default(), // global fallback theme
        ..Config::default()
    };
    let keys = f.table("keys")?;
    let mut unknown: Vec<String> = f.unread().into_iter().map(str::to_string).collect();
    if let Some(keys) = keys {
        let mut k = Fields::new(keys);
        let mut text = |name: &str| k.string(name).map(Option::unwrap_or_default);
        base.keys = InputConfig {
            explain: text("explain")?,
            inventory: text("inventory")?,
            path_grid_mode: text("path_grid_mode")?,
            lock: text("lock")?,
            session_lock: text("session_lock")?,
            profile_prev: text("profile_prev")?,
            profile_next: text("profile_next")?,
            edit_file: text("edit_file")?,
            delete: text("delete")?,
            path_search: text("path_search")?,
            toggle_hidden: text("toggle_hidden")?,
            leader: text("leader")?,
            help: text("help")?,
            disable_wasd: k.boolean("disable_wasd_bindings")?.unwrap_or(false),
            disable_vim: k.boolean("disable_vim_bindings")?.unwrap_or(false),
            ..InputConfig::default()
        };
        unknown.extend(k.unread().into_iter().map(|key| format!("keys.{key}")));
    }
    Ok((base, unknown))
}

/// Checks raw config.toml: what sends the loader to rescue mode (an error),
/// keys it ignores (a typo, or a setting rako no longer has), and bindings
/// that cannot work as written (key_findings).
pub fn lint(src: &[u8]) -> Vec<Finding> {
    let (mut base, unknown) = match decode(src) {
        Ok(decoded) => decoded,
        Err(e) => return vec![Finding { level: Level::Error, msg: e }],
    };
    let mut fs = Vec::new();
    if !unknown.is_empty() {
        fs.push(Finding {
            level: Level::Warning,
            msg: format!(
                "unrecognized key(s): {} (a typo, or a setting rako no longer has)",
                unknown.join(", ")
            ),
        });
    }
    base.apply_defaults();
    fs.extend(key_findings(&base));
    fs
}

/// Layers a profile on top of the base settings: grid size and commands
/// always come from the profile; theme, header art and shell only when the
/// profile sets them.
pub fn apply_profile_overlay(base: &Config, pf: &profile::File) -> Config {
    let mut cfg = base.clone();
    cfg.x = pf.x;
    cfg.y = pf.y;
    if !pf.theme.trim().is_empty() {
        cfg.theme = pf.theme.clone();
    }
    if pf.header_art.is_some() {
        cfg.header_art = pf.header_art.clone();
    }
    if let Some(shell) = &pf.shell {
        cfg.default_shell = shell.clone();
    }
    cfg.commands = pf.commands.clone();
    cfg
}

impl Config {
    /// Fills in any missing fields with default values, so the configuration
    /// is valid and complete.
    pub fn apply_defaults(&mut self) {
        let defaults = rescue::factory_settings();
        let fill = |field: &mut String, default: &str| {
            if field.trim().is_empty() {
                *field = default.to_string();
            }
        };
        fill(&mut self.numb_modifier, &defaults.numb_modifier);
        fill(&mut self.default_shell, &defaults.default_shell);
        fill(&mut self.theme, &defaults.theme);
        if self.auto_lock_enabled.is_none() {
            self.auto_lock_enabled = Some(true);
        }

        let (k, d) = (&mut self.keys, &defaults.keys);
        fill(&mut k.explain, &d.explain);
        fill(&mut k.inventory, &d.inventory);
        fill(&mut k.path_grid_mode, &d.path_grid_mode);
        fill(&mut k.lock, &d.lock);
        fill(&mut k.session_lock, &d.session_lock);
        fill(&mut k.profile_prev, &d.profile_prev);
        fill(&mut k.profile_next, &d.profile_next);
        fill(&mut k.edit_file, &d.edit_file);
        fill(&mut k.delete, &d.delete);
        fill(&mut k.path_search, &d.path_search);
        fill(&mut k.toggle_hidden, &d.toggle_hidden);
        fill(&mut k.leader, &d.leader);
        fill(&mut k.help, &d.help);

        // Initialize control sets (WASD, Vim, arrows)
        k.init_controls();
    }
}

/// The settings with nothing set: every default applied.
pub fn defaults() -> Config {
    let mut c = Config::default();
    c.apply_defaults();
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_reads_settings_and_names_unknown_keys() {
        let (c, unknown) = decode(
            b"default_shell = \"zsh\"\nProfile = \"work\"\nlock_timeout_minutes = 10\nbatch_force_tmux = true\nenv_whitelist = [\"HOME\"]\n[keys]\nexplain = \"x\"\nlader = \"m\"\ndisable_vim_bindings = true\n",
        )
        .unwrap();
        assert_eq!((c.default_shell.as_str(), c.profile.as_str()), ("zsh", "work"));
        assert_eq!(c.lock_timeout_minutes, Some(10));
        assert!(c.batch_force_tmux && c.keys.disable_vim && !c.keys.disable_wasd);
        assert_eq!(c.keys.explain, "x");
        assert!(c.commands.is_empty());
        assert_eq!(unknown, ["env_whitelist", "keys.lader"]);
    }

    #[test]
    fn lint_reports_errors_and_unknown_keys() {
        let fs = lint(b"default_shell = 5\n");
        assert!(fs.len() == 1 && fs[0].level == Level::Error, "{fs:?}");
        let fs = lint(b"env_whitelist = []\n");
        assert!(
            fs.len() == 1
                && fs[0].level == Level::Warning
                && fs[0].msg.contains("unrecognized key(s): env_whitelist (a typo, or a setting rako no longer has)"),
            "{fs:?}"
        );
    }

    #[test]
    fn defaults_fill_gaps_only() {
        let mut c = Config { default_shell: "fish".into(), auto_lock_enabled: Some(false), ..Config::default() };
        c.keys.explain = "x".into();
        c.keys.disable_vim = true;
        c.apply_defaults();
        assert_eq!((c.default_shell.as_str(), c.theme.as_str(), c.numb_modifier.as_str()), ("fish", "dracula", "alt"));
        assert_eq!(c.auto_lock_enabled, Some(false));
        assert_eq!(c.lock_timeout_minutes, None);
        assert_eq!((c.keys.explain.as_str(), c.keys.leader.as_str(), c.keys.help.as_str()), ("x", "m", "?"));
        assert_eq!(c.keys.nav_down, ["down", "s"]);
    }

    #[test]
    fn overlay_takes_grid_and_commands_always_the_rest_when_set() {
        let base = Config { theme: "nord".into(), default_shell: "bash".into(), ..Config::default() };
        let pf = profile::File {
            x: 2,
            y: 3,
            commands: vec![profile::Command { name: "a".into(), ..Default::default() }],
            ..Default::default()
        };
        let cfg = apply_profile_overlay(&base, &pf);
        assert_eq!((cfg.x, cfg.y, cfg.theme.as_str(), cfg.default_shell.as_str()), (2, 3, "nord", "bash"));
        assert_eq!(cfg.commands.len(), 1);

        let pf = profile::File {
            theme: "paper".into(),
            shell: Some("fish".into()),
            header_art: Some("ART".into()),
            ..pf
        };
        let cfg = apply_profile_overlay(&base, &pf);
        assert_eq!((cfg.theme.as_str(), cfg.default_shell.as_str()), ("paper", "fish"));
        assert_eq!(cfg.header_art.as_deref(), Some("ART"));
    }
}
