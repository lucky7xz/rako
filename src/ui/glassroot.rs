//! Glassroot mode: the sealed surface for serving rako over SSH. One policy
//! point that tucks away local escape hatches. Mirrors drako's ui/glassroot.go.

use crate::config::ConfigBundle;

use super::App;

/// Keys that are no-ops under glassroot: inventory, path mode, pivot lock.
pub fn blocks_key(app: &App, key: &str) -> bool {
    app.glassroot
        && (key == app.config.keys.inventory
            || key == app.config.keys.path_grid_mode
            || key == app.config.keys.lock)
}

/// Clipboard copy is disabled under glassroot.
pub fn allow_copy(app: &App) -> bool {
    !app.glassroot
}

/// A bundle glassroot refuses to serve: broken files or nothing equipped
/// (either would expose host paths, TOML contents, or Rescue Mode).
pub fn rejects_bundle(bundle: &ConfigBundle) -> bool {
    !bundle.broken.is_empty() || bundle.profiles.is_empty() || !bundle.dropped_profile.is_empty()
}
