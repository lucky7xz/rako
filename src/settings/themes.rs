use std::collections::BTreeMap;

use crate::text::quote;
use crate::tomlx::{self, Fields, Value};

/// The color palette for a theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeConfig {
    pub primary: String,    // main brand color
    pub secondary: String,  // secondary accent color
    pub background: String, // main background
    pub foreground: String, // main text color
    pub comment: String,    // muted text, borders
    pub success: String,    // for positive status
    pub warning: String,    // for warnings
    pub error: String,      // for errors
    pub info: String,       // for informational messages
    pub accent: String,     // for selected items, cursors
}

/// dracula, the built-in fallback theme, defined in code so it always exists:
/// the palette every other theme is layered on.
pub fn default_theme() -> ThemeConfig {
    ThemeConfig {
        primary: "#ff2e63".into(),
        secondary: "#ff8c00".into(),
        background: "#0d0221".into(),
        foreground: "#f0f0f0".into(),
        comment: "#776ca0".into(),
        success: "#00f5d4".into(),
        warning: "#f9f871".into(),
        error: "#ff2e63".into(),
        info: "#00f5d4".into(),
        accent: "#ff2e63".into(),
    }
}

/// Decodes data's themes onto dst: a colour a theme leaves out keeps the
/// layer below's, or dracula's for a new theme. Malformed input is logged and
/// ignored.
pub fn merge_themes(dst: &mut BTreeMap<String, ThemeConfig>, data: &[u8], source: &str) {
    let parsed = match tomlx::parse(data) {
        Ok(parsed) => parsed,
        Err(e) => {
            log::warn!("themes: {source} is malformed, ignoring it: {e}");
            return;
        }
    };
    for (name, value) in &parsed {
        let mut theme = dst.get(name).cloned().unwrap_or_else(default_theme);
        match overlay(&mut theme, value) {
            Ok(()) => {
                dst.insert(name.clone(), theme);
            }
            Err(e) => log::warn!("themes: {source}: theme {} is malformed, ignoring it: {e}", quote(name)),
        }
    }
}

fn overlay(theme: &mut ThemeConfig, value: &Value) -> Result<(), String> {
    let Value::Table(t) = value else {
        return Err(format!("a theme is a table, got {}", tomlx::type_name(value)));
    };
    let mut f = Fields::new(t);
    for (name, colour) in [
        ("primary", &mut theme.primary),
        ("secondary", &mut theme.secondary),
        ("background", &mut theme.background),
        ("foreground", &mut theme.foreground),
        ("comment", &mut theme.comment),
        ("success", &mut theme.success),
        ("warning", &mut theme.warning),
        ("error", &mut theme.error),
        ("info", &mut theme.info),
        ("accent", &mut theme.accent),
    ] {
        if let Some(written) = f.string(name)? {
            *colour = written;
        }
    }
    Ok(())
}

/// Concrete UI component colors derived from a theme.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    pub locked_fg: String,

    pub button_fg: String,
    pub button_bg: String,
    pub button_sel_fg: String,
    pub button_sel_bg: String,

    pub dropdown_border: String,
    pub dropdown_fg: String,
    pub dropdown_bg: String,
}

/// Maps a theme to concrete UI component colors.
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
        locked_fg: mix(&t.accent, &t.background, LOCKED_ACCENT_WEIGHT),

        button_fg: t.foreground.clone(),
        button_bg: t.comment.clone(),
        button_sel_fg: t.background.clone(),
        button_sel_bg: t.primary.clone(),

        dropdown_border: t.primary.clone(),
        dropdown_fg: t.foreground.clone(),
        dropdown_bg: "#1a1a1a".into(),
    }
}

/// Blends Accent toward Background instead of toward black, so a dark shade
/// doesn't shift hue (e.g. red toward orange).
const LOCKED_ACCENT_WEIGHT: f64 = 0.45;

/// Blends a toward b, keeping weight of a; a comes back unchanged when either
/// isn't #RRGGBB.
fn mix(a: &str, b: &str, weight: f64) -> String {
    let (Some(x), Some(y)) = (hex_rgb(a), hex_rgb(b)) else {
        return a.to_string();
    };
    let ch = |i: usize| (x[i] as f64 * weight + y[i] as f64 * (1.0 - weight)) as u8;
    format!("#{:02x}{:02x}{:02x}", ch(0), ch(1), ch(2))
}

/// Parses a "#RRGGBB" string into its three channels.
pub fn hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let ch = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([ch(0)?, ch(2)?, ch(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_blends_and_leaves_malformed_alone() {
        assert_eq!(mix("#ff2e63", "#0d0221", LOCKED_ACCENT_WEIGHT), "#79153e");
        assert_eq!(mix("not-a-color", "#000000", 0.5), "not-a-color");
        assert_eq!(mix("#ff2e63", "#zzzzzz", 0.5), "#ff2e63");
    }

    #[test]
    fn merge_layers_themes() {
        let mut themes = BTreeMap::new();
        themes.insert("dracula".to_string(), default_theme());
        merge_themes(&mut themes, b"[nord]\nprimary = \"#111111\"\n[dracula]\nAccent = \"#222222\"\n", "a");
        assert_eq!(themes["nord"].primary, "#111111");
        assert_eq!(themes["nord"].comment, default_theme().comment, "a new theme starts from dracula");
        assert_eq!(themes["dracula"].accent, "#222222");

        // A later layer changes only what it names.
        merge_themes(&mut themes, b"[nord]\ncomment = \"#333333\"\n", "b");
        assert_eq!((themes["nord"].primary.as_str(), themes["nord"].comment.as_str()), ("#111111", "#333333"));

        // Malformed input changes nothing; one malformed theme spares the rest.
        let before = themes.clone();
        merge_themes(&mut themes, b"[nord\n", "c");
        assert_eq!(themes, before);
        merge_themes(&mut themes, b"[bad]\nprimary = 5\n[good]\nprimary = \"#444444\"\n", "d");
        assert!(!themes.contains_key("bad"));
        assert_eq!(themes["good"].primary, "#444444");
    }

    #[test]
    fn ui_mapping() {
        let ui = map_theme_to_ui(&default_theme());
        assert_eq!(ui.header_fg, "#ff2e63");
        assert_eq!(ui.locked_fg, "#79153e");
        assert_eq!(ui.dropdown_bg, "#1a1a1a");
    }
}
