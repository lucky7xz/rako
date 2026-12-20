//! The one place that knows where rako's files live; it only computes
//! paths. Never build a path to a well-known location by hand.

use std::path::{Path, PathBuf};

use super::{Error, Result};
use crate::settings;
use crate::text::quote;

// Well-known names under the rako config directory. They exist exactly once,
// in this block.
const APP_DIR_NAME: &str = "rako";
pub(super) const ASSETS_DIR_NAME: &str = "assets";

// Names callers use bare, relative to the config directory: the watcher and
// error reports match CONFIG_FILE_NAME, and lair opens its files by name.
pub const INVENTORY_DIR_NAME: &str = "inventory";
pub const SPECS_DIR_NAME: &str = "specs";
pub const TRASH_DIR_NAME: &str = "trash";
pub const PIVOT_FILE_NAME: &str = "pivot.toml";
pub const THEMES_FILE_NAME: &str = "themes.toml";
pub const CONFIG_FILE_NAME: &str = settings::FILE_NAME;
pub const LOG_FILE_NAME: &str = "rako.log";
pub const LOG_ARCHIVE_NAME: &str = "rako.log.old";
pub const HISTORY_FILE_NAME: &str = "history.log";
pub const HISTORY_ARCHIVE_NAME: &str = "history.log.old";

/// rako's root config directory: ~/.config/rako on every OS, or
/// $XDG_CONFIG_HOME/rako when that is set. It errors rather than guess.
pub fn config_dir() -> Result<PathBuf> {
    // An empty $HOME is none, as Go's os.UserHomeDir has it.
    let home = std::env::home_dir().filter(|h| !h.as_os_str().is_empty());
    config_dir_from(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from), home)
}

fn config_dir_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(xdg) = xdg.filter(|x| !x.as_os_str().is_empty()) {
        if !xdg.is_absolute() {
            return Err(Error::refused(format!(
                "XDG_CONFIG_HOME must be an absolute path, got {}",
                quote(&xdg.to_string_lossy())
            )));
        }
        return Ok(xdg.join(APP_DIR_NAME));
    }
    match home {
        Some(home) => Ok(home.join(".config").join(APP_DIR_NAME)),
        None => Err(Error::refused("cannot find your home directory")),
    }
}

/// Where stashed (non-equipped) profiles live.
pub fn inventory_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(INVENTORY_DIR_NAME)
}

/// Where *.spec.toml files (profile bundles) live.
pub fn specs_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(SPECS_DIR_NAME)
}

/// Where purged files are moved instead of being deleted.
pub fn trash_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(TRASH_DIR_NAME)
}

/// rako's main configuration file.
pub fn config_file(config_dir: &Path) -> PathBuf {
    config_dir.join(CONFIG_FILE_NAME)
}

/// Records the anchored profile and the equipped order.
pub fn pivot_file(config_dir: &Path) -> PathBuf {
    config_dir.join(PIVOT_FILE_NAME)
}

/// Holds user-defined theme palettes; when absent, the themes embedded in the
/// binary are used.
pub fn themes_file(config_dir: &Path) -> PathBuf {
    config_dir.join(THEMES_FILE_NAME)
}

/// rako's application log.
pub fn log_file(config_dir: &Path) -> PathBuf {
    config_dir.join(LOG_FILE_NAME)
}


#[cfg(test)]
mod tests {
    use super::*;

    // ~/.config/rako on every OS, an absolute XDG_CONFIG_HOME over it, and an
    // error rather than a guessed location.
    #[test]
    fn config_dir_rules() {
        let home = Some(PathBuf::from("/home/u"));
        assert_eq!(config_dir_from(None, home.clone()).unwrap(), Path::new("/home/u/.config/rako"));
        assert_eq!(config_dir_from(Some("/x/cfg".into()), home.clone()).unwrap(), Path::new("/x/cfg/rako"));
        assert_eq!(config_dir_from(Some("".into()), home.clone()).unwrap(), Path::new("/home/u/.config/rako"));
        let err = config_dir_from(Some("relative/cfg".into()), home).unwrap_err();
        assert!(err.to_string().contains("XDG_CONFIG_HOME must be an absolute path"), "{err}");
        assert!(config_dir_from(None, None).is_err());
    }

    // One table pins every well-known location, so a renamed one changes one
    // constant and one line here.
    #[test]
    fn well_known_locations() {
        let d = Path::new("/c");
        for (got, want) in [
            (inventory_dir(d), "/c/inventory"),
            (specs_dir(d), "/c/specs"),
            (trash_dir(d), "/c/trash"),
            (config_file(d), "/c/config.toml"),
            (pivot_file(d), "/c/pivot.toml"),
            (themes_file(d), "/c/themes.toml"),
            (log_file(d), "/c/rako.log"),
            // Opened by name only (rotation, purge --logs): the name is the location.
            (PathBuf::from(LOG_ARCHIVE_NAME), "rako.log.old"),
            (PathBuf::from(HISTORY_FILE_NAME), "history.log"),
            (PathBuf::from(HISTORY_ARCHIVE_NAME), "history.log.old"),
        ] {
            assert_eq!(got, Path::new(want));
        }
    }
}
