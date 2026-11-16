use std::collections::BTreeMap;
use std::path::Path;

use super::Lair;
use super::paths::{THEMES_FILE_NAME, themes_file};
use crate::settings::{self, ThemeConfig};

const EMBEDDED_THEMES: &[u8] = include_bytes!("bootstrap/themes.toml");

/// Layers themes, later layers overriding by name: the dracula foundation,
/// the embedded themes, then the user's themes.toml.
fn build_themes(config_dir: Option<&Path>) -> BTreeMap<String, ThemeConfig> {
    let mut themes = BTreeMap::from([("dracula".to_string(), settings::default_theme())]);
    settings::merge_themes(&mut themes, EMBEDDED_THEMES, "embedded themes");
    if let Some(config_dir) = config_dir {
        let user_path = themes_file(config_dir);
        // A config directory that does not exist yet has no themes of its own.
        match Lair::open(config_dir).and_then(|l| l.read(THEMES_FILE_NAME)) {
            Ok(data) => settings::merge_themes(&mut themes, &data, &user_path.to_string_lossy()),
            Err(e) if e.is_not_found() => {}
            Err(e) => log::warn!("themes: could not read {}: {e}", user_path.display()),
        }
    }
    themes
}

/// The palette called name, or dracula: from the built-in themes and the
/// themes.toml in config_dir (None for the built-in ones only). The layers
/// are read on every call, so an edited themes.toml applies on the next
/// reload.
pub fn theme(config_dir: Option<&Path>, name: &str) -> ThemeConfig {
    build_themes(config_dir).remove(name).unwrap_or_else(settings::default_theme)
}

/// Every theme name theme knows for config_dir, sorted. Any other name is
/// drawn as dracula.
pub fn theme_names(config_dir: Option<&Path>) -> Vec<String> {
    build_themes(config_dir).into_keys().collect()
}

#[cfg(test)]
mod tests {
    use super::super::testdir::TestDir;
    use super::*;

    // The in-code dracula is always present, even with no user themes file:
    // it is the guaranteed fallback. The themes shipped in the binary load
    // alongside it.
    #[test]
    fn dracula_foundation_and_embedded_themes() {
        assert_eq!(theme(None, "dracula"), settings::default_theme());
        assert_eq!(theme(None, "no-such-theme"), settings::default_theme());
        let names = theme_names(None);
        for want in ["dracula", "jade", "nord", "paper"] {
            assert!(names.contains(&want.to_string()), "{want} missing from {names:?}");
        }
        assert_ne!(theme(None, "jade"), settings::default_theme());
        assert!(names.is_sorted());
    }

    // A user's themes.toml adds new themes and overrides by name, [dracula]
    // included. A partial override keeps the colours it leaves out; a new
    // theme fills its gaps from dracula.
    #[test]
    fn user_themes_win() {
        let tmp = TestDir::new();
        tmp.write(
            "themes.toml",
            "[mine]\nprimary = \"#010203\"\n[dracula]\naccent = \"#040506\"\n[jade]\ncomment = \"#070809\"\n",
        );
        let dir = Some(tmp.path());
        assert_eq!(theme(dir, "mine").primary, "#010203");
        assert_eq!(theme(dir, "mine").comment, settings::default_theme().comment);
        assert_eq!(theme(dir, "dracula").accent, "#040506");
        assert_eq!(theme(dir, "jade").comment, "#070809");
        assert_eq!(theme(dir, "jade").primary, theme(None, "jade").primary);
        assert!(theme_names(dir).contains(&"mine".to_string()));
    }

    // A broken themes.toml is ignored, not fatal; the watcher reloads on any
    // .toml change, so the next lookup sees the edited palette.
    #[test]
    fn malformed_is_ignored_and_edits_are_seen() {
        let tmp = TestDir::new();
        tmp.write("themes.toml", "[mine\n");
        assert_eq!(theme(Some(tmp.path()), "jade"), theme(None, "jade"));
        tmp.write("themes.toml", "[mine]\nprimary = \"#111111\"\n");
        assert_eq!(theme(Some(tmp.path()), "mine").primary, "#111111");
        tmp.write("themes.toml", "[mine]\nprimary = \"#222222\"\n");
        assert_eq!(theme(Some(tmp.path()), "mine").primary, "#222222");
    }
}
