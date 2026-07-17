//! Path mode: cwd breadcrumb navigation with a child-dir list, incremental
//! filter, and hidden-file toggle; changing directory chdirs the process so
//! launched commands inherit it. Also hosts the config-dir file watcher.
//! Mirrors drako's ui/path_mode.go and ui/watcher.go.

use std::path::PathBuf;
use std::sync::mpsc;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::compose::{Block, HAlign, join_vertical, styled};
use super::styles::Styles;
use super::{App, Mode};

#[derive(Debug, Default)]
pub struct PathModel {
    pub current_path: String,
    pub path_components: Vec<String>,
    pub selected_path_index: usize,
    pub child_dirs: Vec<String>,
    pub child_dirs_error: bool,
    pub selected_child_index: usize,
    pub show_hidden: bool,
    pub searching: bool,
    pub filter: String,
}

impl PathModel {
    pub fn new(start_path: String) -> Self {
        let mut m = PathModel { current_path: start_path, ..Default::default() };
        m.update_path_components();
        m.list_child_dirs();
        m
    }

    /// Split the cwd into breadcrumb components, with ~ for home.
    pub fn update_path_components(&mut self) {
        let mut path = self.current_path.clone();
        if let Some(home) = dirs::home_dir() {
            let home = home.to_string_lossy().into_owned();
            if path == home {
                path = "~".into();
            } else if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
                path = format!("~/{rest}");
            }
        }

        let mut components: Vec<String> = if path == "/" {
            vec!["/".into()]
        } else {
            path.split(std::path::MAIN_SEPARATOR).map(String::from).collect()
        };
        if components.len() > 1 && components[0].is_empty() {
            components[0] = "/".into();
        }
        self.path_components = components;
        self.selected_path_index = self.path_components.len().saturating_sub(1);
    }

    /// List sub-directories of the selected breadcrumb component, honoring
    /// the hidden toggle and the incremental filter.
    pub fn list_child_dirs(&mut self) {
        self.child_dirs.clear();
        self.child_dirs_error = false;
        let path = self.build_path(self.selected_path_index);
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) => {
                log::info!("could not read directory {path:?}: {e}");
                self.child_dirs_error = true;
                return;
            }
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            if !self.show_hidden && name.starts_with('.') {
                continue;
            }
            if !self.filter.is_empty() && !name.to_lowercase().contains(&self.filter.to_lowercase()) {
                continue;
            }
            if entry.path().is_dir() {
                self.child_dirs.push(name);
            }
        }
        self.child_dirs.sort();
    }

    /// The absolute path for the breadcrumb up to `index` (inclusive).
    pub fn build_path(&self, index: usize) -> PathBuf {
        if self.path_components.is_empty() {
            return PathBuf::from(&self.current_path);
        }
        if self.path_components.len() == 1 && self.path_components[0] == "/" {
            return PathBuf::from("/");
        }
        let index = index.min(self.path_components.len() - 1);
        let mut out = match self.path_components[0].as_str() {
            "/" => PathBuf::from("/"),
            "~" => dirs::home_dir().unwrap_or_default(),
            first => PathBuf::from(first),
        };
        for part in &self.path_components[1..=index] {
            out.push(part);
        }
        // Windows drive-root fix: "C:" alone needs a trailing separator.
        if cfg!(windows) && index == 0 && out.to_string_lossy().ends_with(':') {
            out.push("");
        }
        out
    }

    fn start_search(&mut self) {
        self.searching = true;
        self.filter.clear();
        self.list_child_dirs();
    }

    fn clear_search(&mut self) {
        self.searching = false;
        self.filter.clear();
        self.list_child_dirs();
    }

    /// One search keystroke: backspace or a single char; others ignored.
    fn edit_filter(&mut self, key: &str) {
        if key == "backspace" {
            if !self.filter.is_empty() {
                self.filter.pop();
                self.list_child_dirs();
                self.selected_child_index = 0;
            }
            return;
        }
        if key.chars().count() == 1 {
            self.filter.push_str(key);
            self.list_child_dirs();
            self.selected_child_index = 0;
        }
    }

    fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.list_child_dirs();
        if self.child_dirs.is_empty() {
            self.selected_child_index = 0;
        } else if self.selected_child_index >= self.child_dirs.len() {
            self.selected_child_index = self.child_dirs.len() - 1;
        }
    }

    /// chdir the process to the target; on success refresh the breadcrumb.
    fn chdir(&mut self, target: &std::path::Path) -> bool {
        if std::env::set_current_dir(target).is_ok() {
            if let Ok(cwd) = std::env::current_dir() {
                self.current_path = cwd.to_string_lossy().into_owned();
            }
            self.update_path_components();
            self.list_child_dirs();
            return true;
        }
        false
    }

    pub fn render_path_bar(&self, active: bool, styles: &Styles) -> Block {
        let mut line = Line::default();
        for (i, component) in self.path_components.iter().enumerate() {
            if i > 0 {
                line.spans.push(Span::styled(" / ", styles.path_separator));
            }
            let style = if active && i == self.selected_path_index {
                styles.selected_path
            } else {
                styles.path
            };
            line.spans.push(Span::styled(format!(" {component} "), style));
        }
        vec![Line::default(), line] // PaddingTop(1)
    }

    pub fn render_child_dirs(&self, mode: Mode, styles: &Styles) -> Block {
        if mode != Mode::Child && mode != Mode::Path {
            return Vec::new();
        }
        let content: Block = if self.child_dirs_error {
            vec![styled("  [cannot read directory: permission denied or path invalid]", styles.offline)]
        } else if self.child_dirs.is_empty() {
            let msg = if self.filter.is_empty() { "  [no sub-directories]" } else { "  [no matches]" };
            vec![styled(msg, styles.help)]
        } else {
            let rows: Vec<Line> = self
                .child_dirs
                .iter()
                .enumerate()
                .map(|(i, dir)| {
                    if mode == Mode::Child && i == self.selected_child_index {
                        styled(format!("  › {dir}"), styles.selected_child_dir)
                    } else {
                        styled(format!("    {dir}"), styles.child_dir)
                    }
                })
                .collect();
            let max_visible = 5;
            let start = if mode == Mode::Child && self.selected_child_index >= max_visible {
                self.selected_child_index - max_visible + 1
            } else {
                0
            };
            let end = (start + max_visible).min(rows.len());
            rows[start..end].to_vec()
        };

        if self.searching {
            let bar = styled(format!("Search: {}_", self.filter), Style::default().fg(ratatui::style::Color::Yellow));
            let mut out = content;
            out.push(bar);
            return join_vertical(HAlign::Left, vec![out]);
        }
        content
    }
}

pub fn update_path_mode(app: &mut App, key: &str) {
    let pm = &mut app.path;
    if pm.searching {
        match key {
            "esc" => pm.clear_search(),
            // Consume Enter to leave search; the next Enter navigates.
            "enter" => pm.searching = false,
            "down" => {
                if !pm.child_dirs.is_empty() {
                    pm.selected_child_index = 0;
                    app.mode = Mode::Child;
                }
                return;
            }
            other => pm.edit_filter(other),
        }
        return;
    }

    let keys = app.config.keys.clone();
    match key {
        "q" | "esc" => app.mode = Mode::Grid,
        "e" => pm.start_search(),
        "." => pm.toggle_hidden(),
        k if keys.nav_left.iter().any(|n| n == k) => {
            if pm.selected_path_index > 0 {
                pm.selected_path_index -= 1;
                pm.list_child_dirs();
            }
        }
        k if keys.nav_right.iter().any(|n| n == k) => {
            if pm.selected_path_index + 1 < pm.path_components.len() {
                pm.selected_path_index += 1;
                pm.list_child_dirs();
            }
        }
        k if keys.nav_down.iter().any(|n| n == k) => {
            if !pm.child_dirs.is_empty() {
                pm.selected_child_index = 0;
                app.mode = Mode::Child;
            }
        }
        k if k == keys.path_grid_mode => app.mode = Mode::Grid,
        "enter" | " " => {
            let target = pm.build_path(pm.selected_path_index);
            if pm.chdir(&target) {
                app.mode = Mode::Grid;
            }
        }
        _ => {}
    }
}

pub fn update_child_mode(app: &mut App, key: &str) {
    let pm = &mut app.path;
    if pm.searching {
        match key {
            "esc" => {
                pm.clear_search();
                app.mode = Mode::Path; // avoid accidental selection
                return;
            }
            "enter" => {
                pm.searching = false;
                // Act on the selection immediately.
                if let Some(child) = pm.child_dirs.get(pm.selected_child_index).cloned() {
                    let target = pm.build_path(pm.selected_path_index).join(child);
                    if pm.chdir(&target) {
                        app.mode = Mode::Grid;
                    }
                }
                return;
            }
            "up" => {
                if pm.selected_child_index > 0 {
                    pm.selected_child_index -= 1;
                } else {
                    app.mode = Mode::Path;
                }
                return;
            }
            "down" => {
                if pm.selected_child_index + 1 < pm.child_dirs.len() {
                    pm.selected_child_index += 1;
                }
                return;
            }
            other => pm.edit_filter(other),
        }
        return;
    }

    let keys = app.config.keys.clone();
    match key {
        "q" | "esc" => app.mode = Mode::Grid,
        "e" => pm.start_search(),
        "." => pm.toggle_hidden(),
        k if keys.nav_up.iter().any(|n| n == k) => {
            if pm.selected_child_index > 0 {
                pm.selected_child_index -= 1;
            } else {
                app.mode = Mode::Path;
            }
        }
        k if keys.nav_down.iter().any(|n| n == k) => {
            if pm.selected_child_index + 1 < pm.child_dirs.len() {
                pm.selected_child_index += 1;
            }
        }
        k if k == keys.path_grid_mode => app.mode = Mode::Grid,
        "enter" | " " => {
            if let Some(child) = pm.child_dirs.get(pm.selected_child_index).cloned() {
                let target = pm.build_path(pm.selected_path_index).join(child);
                if pm.chdir(&target) {
                    app.mode = Mode::Grid;
                }
            }
        }
        _ => {}
    }
}

/// Watches the config-dir root for *.toml writes/creates (hot reload).
pub struct ConfigWatcher {
    _watcher: notify::RecommendedWatcher,
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    config_dir: PathBuf,
}

impl ConfigWatcher {
    pub fn start() -> Option<ConfigWatcher> {
        use notify::Watcher;
        let config_dir = crate::paths::config_dir().ok()?;
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx).ok()?;
        watcher.watch(&config_dir, notify::RecursiveMode::NonRecursive).ok()?;
        log::info!("watching for config changes in: {}", config_dir.display());
        Some(ConfigWatcher { _watcher: watcher, rx, config_dir })
    }

    /// Drain pending events; true when a relevant change arrived.
    pub fn changed(&self) -> bool {
        let mut hit = false;
        while let Ok(event) = self.rx.try_recv() {
            let Ok(event) = event else { continue };
            if !matches!(event.kind, notify::EventKind::Modify(_) | notify::EventKind::Create(_)) {
                continue;
            }
            for path in &event.paths {
                let is_toml = path.extension().is_some_and(|e| e == "toml");
                let in_root = path.parent() == Some(self.config_dir.as_path());
                if is_toml && in_root {
                    log::info!("detected change in: {}", path.display());
                    hit = true;
                }
            }
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_and_path_building() {
        let mut pm = PathModel::new("/usr/local/bin".into());
        assert_eq!(pm.path_components, vec!["/", "usr", "local", "bin"]);
        assert_eq!(pm.selected_path_index, 3);
        assert_eq!(pm.build_path(0), PathBuf::from("/"));
        assert_eq!(pm.build_path(2), PathBuf::from("/usr/local"));
        assert_eq!(pm.build_path(3), PathBuf::from("/usr/local/bin"));

        if let Some(home) = dirs::home_dir() {
            pm.current_path = home.to_string_lossy().into_owned();
            pm.update_path_components();
            assert_eq!(pm.path_components, vec!["~"]);
            assert_eq!(pm.build_path(0), home);
        }
    }

    #[test]
    fn child_listing_filters_and_hidden() {
        let dir = std::env::temp_dir().join(format!("rako-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("alpha")).unwrap();
        std::fs::create_dir_all(dir.join("beta")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("file.txt"), "x").unwrap();

        let mut pm = PathModel::new(dir.to_string_lossy().into_owned());
        assert_eq!(pm.child_dirs, vec!["alpha", "beta"]); // no files, no hidden

        pm.toggle_hidden();
        assert_eq!(pm.child_dirs, vec![".hidden", "alpha", "beta"]);

        pm.filter = "ALP".into();
        pm.list_child_dirs();
        assert_eq!(pm.child_dirs, vec!["alpha"]); // case-insensitive

        pm.filter = "zzz".into();
        pm.list_child_dirs();
        assert!(pm.child_dirs.is_empty());
    }
}
