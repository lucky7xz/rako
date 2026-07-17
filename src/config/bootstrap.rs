//! Embedded bootstrap assets and their restore-if-missing logic.
//! Mirrors drako's internal/config/bootstrap.go.

use std::path::Path;

use crate::paths;

/// Every file the binary ships, as (config-dir-relative path, content).
/// settings_template.toml materializes as config.toml.
pub const BOOTSTRAP_FILES: &[(&str, &str)] = &[
    ("settings_template.toml", include_str!("bootstrap/settings_template.toml")),
    ("core.profile.toml", include_str!("bootstrap/core.profile.toml")),
    ("themes.toml", include_str!("bootstrap/themes.toml")),
    ("inventory/jukebox.profile.toml", include_str!("bootstrap/inventory/jukebox.profile.toml")),
    ("inventory/ssh-101.profile.toml", include_str!("bootstrap/inventory/ssh-101.profile.toml")),
    ("inventory/tmux-101.profile.toml", include_str!("bootstrap/inventory/tmux-101.profile.toml")),
    ("specs/example.spec.toml", include_str!("bootstrap/specs/example.spec.toml")),
    ("LICENSE-MIT", include_str!("bootstrap/LICENSE-MIT")),
];

/// The embedded themes.toml document (also shipped to disk by restore).
pub const EMBEDDED_THEMES: &str = include_str!("bootstrap/themes.toml");

/// Write every embedded bootstrap file that is missing from dst_root and
/// return the relative paths created. Never overwrites an existing file. A
/// profile deck counts as present whether equipped (config root) or stashed
/// (inventory/), so a deck the user moved is never duplicated back.
pub fn restore_bootstrap(dst_root: &Path) -> Result<Vec<String>, String> {
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dst_root).map_err(io)?;
    let mut restored = Vec::new();

    for (rel, content) in BOOTSTRAP_FILES {
        // The settings template materializes as config.toml.
        let target_rel = if *rel == "settings_template.toml" { "config.toml" } else { rel };
        let target = dst_root.join(target_rel);

        // Never overwrite, and never duplicate a deck the user has moved.
        let present = if target_rel.ends_with(".profile.toml") {
            let base = target.file_name().unwrap().to_string_lossy().into_owned();
            profile_deck_present(dst_root, &base)
        } else {
            target.exists()
        };
        if present {
            continue;
        }

        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(&target, content).map_err(io)?;
        restored.push(target_rel.to_string());
    }
    Ok(restored)
}

/// Whether a bootstrap-shipped deck already lives in either place a deck can
/// be: equipped (config root) or stashed (inventory/).
fn profile_deck_present(dst_root: &Path, base: &str) -> bool {
    dst_root.join(base).exists() || paths::inventory_dir(dst_root).join(base).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rako-bootstrap-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn restores_everything_into_empty_dir() {
        let dir = tempdir("empty");
        let restored = restore_bootstrap(&dir).unwrap();
        assert!(restored.contains(&"config.toml".to_string()), "{restored:?}");
        assert!(restored.contains(&"core.profile.toml".to_string()));
        assert!(restored.contains(&"inventory/ssh-101.profile.toml".to_string()));
        assert!(restored.contains(&"specs/example.spec.toml".to_string()));
        assert!(dir.join("config.toml").exists());
        assert!(dir.join("themes.toml").exists());
        assert!(!dir.join("settings_template.toml").exists()); // materializes as config.toml
    }

    #[test]
    fn never_overwrites_and_respects_moved_decks() {
        let dir = tempdir("noclobber");
        std::fs::write(dir.join("config.toml"), "# mine\n").unwrap();
        // core deck stashed in inventory: counts as present.
        std::fs::create_dir_all(dir.join("inventory")).unwrap();
        std::fs::write(dir.join("inventory/core.profile.toml"), "# moved\n").unwrap();

        let restored = restore_bootstrap(&dir).unwrap();
        assert!(!restored.contains(&"config.toml".to_string()));
        assert!(!restored.contains(&"core.profile.toml".to_string()));
        assert_eq!(std::fs::read_to_string(dir.join("config.toml")).unwrap(), "# mine\n");
        assert!(!dir.join("core.profile.toml").exists());

        // Running again restores nothing.
        assert!(restore_bootstrap(&dir).unwrap().is_empty());
    }

    #[test]
    fn shipped_decks_parse_and_pass_check() {
        use crate::config::{check, de};
        for (rel, content) in BOOTSTRAP_FILES {
            if !rel.ends_with(".profile.toml") {
                continue;
            }
            for target in crate::config::platform::VARIANT_KEYS {
                de::parse_profile(content, target).unwrap_or_else(|e| panic!("{rel} ({target}): {e}"));
            }
            let errors: Vec<_> = check::check_profile(content)
                .into_iter()
                .filter(|f| f.level == check::Level::Error)
                .collect();
            assert!(errors.is_empty(), "{rel}: {errors:?}");
        }
    }
}
