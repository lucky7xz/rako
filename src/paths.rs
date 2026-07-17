//! Single authority on where rako's files live on disk. Pure: only computes
//! paths, never touches the filesystem. Mirrors drako's internal/paths.

use std::path::{Path, PathBuf};

const APP_DIR_NAME: &str = "rako";
pub const CONFIG_FILE_NAME: &str = "config.toml";
pub const PROFILE_SUFFIX_CORE: &str = "core.profile.toml";

/// Resolve rako's root config directory, e.g. ~/.config/rako on Linux.
pub fn config_dir() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|base| base.join(APP_DIR_NAME))
        .ok_or_else(|| "cannot resolve the user config directory (check HOME / XDG_CONFIG_HOME)".into())
}

pub fn inventory_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("inventory")
}

pub fn specs_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("specs")
}

pub fn assets_dir(config_dir: &Path, profile_name: &str) -> PathBuf {
    config_dir.join("assets").join(profile_name)
}

pub fn trash_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("trash")
}

pub fn config_file(config_dir: &Path) -> PathBuf {
    config_dir.join(CONFIG_FILE_NAME)
}

pub fn pivot_file(config_dir: &Path) -> PathBuf {
    config_dir.join("pivot.toml")
}

pub fn themes_file(config_dir: &Path) -> PathBuf {
    config_dir.join("themes.toml")
}

pub fn log_file(config_dir: &Path) -> PathBuf {
    config_dir.join("rako.log")
}

pub fn log_archive(config_dir: &Path) -> PathBuf {
    config_dir.join("rako.log.old")
}

pub fn history_file(config_dir: &Path) -> PathBuf {
    config_dir.join("history.log")
}

pub fn history_archive(config_dir: &Path) -> PathBuf {
    config_dir.join("history.log.old")
}

/// Every log file rako may have written; the deletion list for purge --logs.
pub fn log_files(config_dir: &Path) -> Vec<PathBuf> {
    vec![
        log_file(config_dir),
        log_archive(config_dir),
        history_file(config_dir),
        history_archive(config_dir),
    ]
}
