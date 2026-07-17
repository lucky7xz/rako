//! Theme palettes: built-in dracula, embedded themes.toml, then the user's
//! themes.toml, later layers overriding by name.
//! Mirrors drako's internal/config/themes.go.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use toml::Value;

use crate::paths;

/// The color palette for a theme (hex strings).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThemeConfig {
    pub primary: String,
    pub secondary: String,
    pub background: String,
    pub foreground: String,
    pub comment: String,
    pub success: String,
    pub warning: String,
    pub error: String,
    pub info: String,
    pub accent: String,
}

/// Concrete UI component colors derived from a theme.
#[derive(Debug, Clone, Default)]
pub struct UiColors {
    pub header_fg: String,
    pub footer_fg: String,

    pub grid_border: String,
    pub grid_sel_border: String,
    pub grid_sel_text: String,

    pub path: String,
    pub path_selected: String,
    pub path_separator: String,

    pub status_info: String,
    pub status_positive: String,
    pub status_negative: String,
    pub warning: String,

    pub help_fg: String,
    pub title_fg: String,
    pub list_header_fg: String,
    pub cursor_fg: String,

    pub button_fg: String,
    pub button_bg: String,
    pub button_sel_fg: String,
    pub button_sel_bg: String,

    pub dropdown_border: String,
    pub dropdown_fg: String,
    pub dropdown_bg: String,
}

/// The built-in fallback theme, defined in code so it always exists.
pub fn dracula() -> ThemeConfig {
    ThemeConfig {
        primary: "#ff2e63".into(),
        secondary: "#ff8c00".into(),
        background: "#0d0221".into(),
        foreground: "#f0f0f0".into(),
        comment: "#5c527f".into(),
        success: "#00f5d4".into(),
        warning: "#f9f871".into(),
        error: "#ff2e63".into(),
        info: "#00f5d4".into(),
        accent: "#ff2e63".into(),
    }
}

/// Layer themes: dracula foundation, embedded themes, user themes.toml.
pub fn build_themes(config_dir: Option<&Path>) -> HashMap<String, ThemeConfig> {
    let mut themes = HashMap::from([("dracula".to_string(), dracula())]);
    merge_themes(&mut themes, super::bootstrap::EMBEDDED_THEMES);
    if let Some(dir) = config_dir
        && let Ok(data) = std::fs::read_to_string(paths::themes_file(dir))
    {
        merge_themes(&mut themes, &data);
    }
    themes
}

/// The color palette for a theme name; unknown names fall back to dracula.
/// Themes are loaded once per process.
pub fn get_theme(name: &str) -> ThemeConfig {
    static THEMES: OnceLock<HashMap<String, ThemeConfig>> = OnceLock::new();
    let themes = THEMES.get_or_init(|| build_themes(paths::config_dir().ok().as_deref()));
    themes.get(name).cloned().unwrap_or_else(dracula)
}

/// Map a theme palette to concrete UI component colors.
pub fn map_theme_to_ui(t: &ThemeConfig) -> UiColors {
    UiColors {
        header_fg: t.primary.clone(),
        footer_fg: t.comment.clone(),

        grid_border: t.comment.clone(),
        grid_sel_border: t.accent.clone(),
        grid_sel_text: t.accent.clone(),

        path: t.primary.clone(),
        path_selected: t.accent.clone(),
        path_separator: t.comment.clone(),

        status_info: t.info.clone(),
        status_positive: t.success.clone(),
        status_negative: t.error.clone(),
        warning: t.warning.clone(),

        help_fg: t.comment.clone(),
        title_fg: t.primary.clone(),
        list_header_fg: t.secondary.clone(),
        cursor_fg: t.accent.clone(),

        button_fg: t.foreground.clone(),
        button_bg: t.comment.clone(),
        button_sel_fg: t.background.clone(),
        button_sel_bg: t.primary.clone(),

        dropdown_border: t.primary.clone(),
        dropdown_fg: t.foreground.clone(),
        dropdown_bg: "#1a1a1a".into(),
    }
}

/// Decode a themes.toml document ([name] tables with capitalized color
/// keys) and merge into dst; malformed documents are ignored.
fn merge_themes(dst: &mut HashMap<String, ThemeConfig>, data: &str) {
    let Ok(table) = data.parse::<toml::Table>() else {
        return;
    };
    for (name, value) in table {
        let Value::Table(t) = value else { continue };
        let get = |key: &str| -> String {
            for (k, v) in &t {
                if k.eq_ignore_ascii_case(key)
                    && let Value::String(s) = v
                {
                    return s.clone();
                }
            }
            String::new()
        };
        dst.insert(
            name,
            ThemeConfig {
                primary: get("primary"),
                secondary: get("secondary"),
                background: get("background"),
                foreground: get("foreground"),
                comment: get("comment"),
                success: get("success"),
                warning: get("warning"),
                error: get("error"),
                info: get("info"),
                accent: get("accent"),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_parses_capitalized_keys() {
        let mut themes = HashMap::new();
        merge_themes(
            &mut themes,
            "[nord]\nPrimary = \"#88C0D0\"\nBackground = \"#2E3440\"\nAccent = \"#A3BE8C\"\n",
        );
        let nord = &themes["nord"];
        assert_eq!(nord.primary, "#88C0D0");
        assert_eq!(nord.background, "#2E3440");
        assert_eq!(nord.accent, "#A3BE8C");
        assert_eq!(nord.secondary, ""); // unset fields default empty

        // Malformed data is ignored, existing themes untouched.
        merge_themes(&mut themes, "not [valid toml");
        assert!(themes.contains_key("nord"));
    }

    #[test]
    fn build_layers_builtin_embedded_and_user() {
        // No user dir: dracula + embedded themes exist.
        let themes = build_themes(None);
        assert!(themes.contains_key("dracula"));
        assert!(themes.len() > 1, "embedded themes.toml should add more themes");

        // User overlay overrides by name.
        let dir = std::env::temp_dir().join(format!("rako-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("themes.toml"), "[dracula]\nPrimary = \"#000001\"\n").unwrap();
        let overlaid = build_themes(Some(&dir));
        assert_eq!(overlaid["dracula"].primary, "#000001");
    }

    #[test]
    fn ui_mapping_matches_drako() {
        let ui = map_theme_to_ui(&dracula());
        assert_eq!(ui.header_fg, "#ff2e63");
        assert_eq!(ui.grid_border, "#5c527f");
        assert_eq!(ui.button_sel_bg, "#ff2e63");
        assert_eq!(ui.dropdown_bg, "#1a1a1a");
    }
}
