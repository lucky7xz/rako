//! Path mode: the breadcrumb of the folder rako works in, and the folders
//! beneath it.

use std::path::{MAIN_SEPARATOR, MAIN_SEPARATOR_STR, Path};

use super::key::{Key, Kind};
use super::model::Mode;
use super::paint::{Block, Colour, Line, Paint};
use super::styles::Styles;
use super::update::{is_down, is_left, is_right};
use crate::glyph;
use crate::host;
use crate::settings::{Action, Config, ScreenId};

#[derive(Debug, Clone, Default)]
pub(super) struct PathModel {
    pub current_path: String,
    pub path_components: Vec<String>,
    pub selected_path_index: usize,
    pub child_dirs: Vec<String>,
    pub child_dirs_error: bool,
    pub selected_child_index: usize,
    pub show_hidden: bool,
    pub searching: bool,
    pub filter: String,
    /// The folder the last Enter refused; cleared on the next keypress.
    pub denied_dir: String,
}

fn home() -> String {
    host::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Rewrites a path under home to start with "~"; anything else, and an empty
/// home, comes back unchanged.
fn collapse_home(path: &str, home: &str, sep: char) -> String {
    if home.is_empty() {
        return path.to_string();
    }
    if path == home {
        return "~".to_string();
    }
    match path.strip_prefix(&format!("{home}{sep}")) {
        Some(rest) => format!("~{sep}{rest}"),
        None => path.to_string(),
    }
}

/// Breaks a path into breadcrumb components:
///
///   /home/lucky  ->  [/ home lucky]
///   C:\Users     ->  [C: Users]
fn split_path(path: &str, sep: char) -> Vec<String> {
    if path.len() == sep.len_utf8() && path.starts_with(sep) {
        return vec![sep.to_string()];
    }
    let mut parts: Vec<String> = path.split(sep).map(str::to_string).collect();
    if parts.len() > 1 && parts[0].is_empty() {
        parts[0] = sep.to_string();
    }
    if parts.len() > 1 && parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    parts
}

/// Joins names with the separator, leaving out empty ones.
fn join(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.is_empty()).map(String::as_str).collect::<Vec<_>>().join(MAIN_SEPARATOR_STR)
}

impl PathModel {
    pub(super) fn init(start_path: &str) -> PathModel {
        let mut m = PathModel { current_path: start_path.to_string(), ..PathModel::default() };
        m.update_path_components();
        m.list_child_dirs();
        m
    }

    fn update_path_components(&mut self) {
        self.path_components = split_path(&collapse_home(&self.current_path, &home(), MAIN_SEPARATOR), MAIN_SEPARATOR);
        self.selected_path_index = self.path_components.len().saturating_sub(1);
    }

    fn list_child_dirs(&mut self) {
        self.child_dirs.clear();
        self.child_dirs_error = false;
        let path = self.build_path_from_components(self.selected_path_index);
        let dirs = match host::dirs(Path::new(&path)) {
            Ok(dirs) => dirs,
            Err(e) => {
                log::warn!("could not read directory {path}: {e}");
                self.child_dirs_error = true;
                return;
            }
        };
        let filter = self.filter.to_lowercase();
        // Hidden folders are skipped unless toggled; the search filter narrows the rest.
        self.child_dirs = dirs
            .into_iter()
            .filter(|name| self.show_hidden || !name.starts_with('.'))
            .filter(|name| filter.is_empty() || name.to_lowercase().contains(&filter))
            .collect();
        self.child_dirs.sort();
    }

    pub(super) fn build_path_from_components(&self, index: usize) -> String {
        let root = MAIN_SEPARATOR.to_string();
        let parts = &self.path_components;
        if parts.is_empty() {
            return self.current_path.clone();
        }
        if parts.len() == 1 && parts[0] == root {
            return root;
        }
        let upto = (index + 1).min(parts.len());
        let (joined, result) = if parts[0] == root {
            (&parts[1..upto], format!("{root}{}", join(&parts[1..upto])))
        } else if parts[0] == "~" {
            let rest = join(&parts[1..upto]);
            let home = home();
            (&parts[1..upto], if rest.is_empty() { home } else { format!("{home}{MAIN_SEPARATOR}{rest}") })
        } else {
            (&parts[..upto], join(&parts[..upto]))
        };
        // A Windows drive root needs its separator.
        if cfg!(windows) && joined.len() == 1 && result.ends_with(':') {
            return format!("{result}{MAIN_SEPARATOR}");
        }
        result
    }

    /// Enters filter mode with an empty query.
    fn start_search(&mut self) {
        self.searching = true;
        self.filter.clear();
        self.list_child_dirs();
    }

    /// Leaves filter mode and restores the unfiltered listing.
    pub(super) fn clear_search(&mut self) {
        self.searching = false;
        self.filter.clear();
        self.list_child_dirs();
    }

    /// Applies one search key event to the active filter: backspace, or
    /// typed/pasted characters (a fast burst arrives as one event). Others
    /// are ignored.
    fn edit_filter(&mut self, key: &Key) {
        match key.kind {
            Kind::Backspace => {
                if self.filter.pop().is_none() {
                    return;
                }
            }
            Kind::Text => self.filter.push_str(&key.text),
            _ => return,
        }
        self.list_child_dirs();
        self.selected_child_index = 0;
    }

    /// The highlighted child's full path. A filter or the hidden toggle can
    /// empty the listing under the cursor, so there may be none.
    fn selected_child(&self) -> Option<String> {
        let child = self.child_dirs.get(self.selected_child_index)?;
        let parent = self.build_path_from_components(self.selected_path_index);
        Some(Path::new(&parent).join(child).to_string_lossy().into_owned())
    }

    /// Makes target rako's working directory and rebuilds the breadcrumb
    /// around it. Reading the path back resolves "..", links and relative
    /// components.
    fn enter_dir(&mut self, target: &str) -> bool {
        match host::enter(Path::new(target)) {
            Err(e) => {
                log::warn!("could not enter directory {target}: {e}");
                self.denied_dir =
                    Path::new(target).file_name().unwrap_or_default().to_string_lossy().into_owned();
                false
            }
            Ok(entered) => {
                self.current_path = entered.to_string_lossy().into_owned();
                // The filter was scoped to the directory we left.
                self.searching = false;
                self.filter.clear();
                self.update_path_components();
                self.list_child_dirs();
                self.selected_child_index = 0;
                true
            }
        }
    }

    /// Keeps the cursor on the child list, or drops it to the breadcrumb when
    /// the new directory is a dead end.
    fn descend_mode(&self) -> Mode {
        if self.child_dirs.is_empty() { Mode::Path } else { Mode::Child }
    }

    /// Flips hidden-folder visibility and clamps the child cursor to the
    /// resized listing.
    fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.list_child_dirs();
        self.selected_child_index = self.selected_child_index.min(self.child_dirs.len().saturating_sub(1));
    }

    /// Handles a key on the path bar and says which mode follows.
    pub(super) fn update_path_mode(&mut self, key: &Key, cfg: &Config) -> Mode {
        self.denied_dir.clear(); // any keypress dismisses the last refusal

        if self.searching {
            match key.kind {
                Kind::Esc => self.clear_search(),
                // Enter leaves the search; the next Enter navigates.
                Kind::Enter => self.searching = false,
                _ => self.edit_filter(key),
            }
            // While searching, navigation is the arrow keys alone, so
            // letters stay letters.
            if key.kind == Kind::Down && !self.child_dirs.is_empty() {
                self.selected_child_index = 0;
                return Mode::Child;
            }
            return Mode::Path;
        }

        match cfg.screen(ScreenId::PathBar).act(&key.name) {
            Action::Back | Action::PathMode => return Mode::Grid,
            Action::Search => self.start_search(),
            Action::MoveH => {
                // Either way relists, and a filter belongs to the directory
                // it was typed in.
                if is_left(&cfg.keys, key) && self.selected_path_index > 0 {
                    self.selected_path_index -= 1;
                    self.clear_search();
                }
                if is_right(&cfg.keys, key) && self.selected_path_index + 1 < self.path_components.len() {
                    self.selected_path_index += 1;
                    self.clear_search();
                }
            }
            Action::Descend => {
                if !self.child_dirs.is_empty() {
                    self.selected_child_index = 0;
                    return Mode::Child;
                }
            }
            Action::Confirm => {
                let target = self.build_path_from_components(self.selected_path_index);
                self.enter_dir(&target);
            }
            Action::ToggleHidden => self.toggle_hidden(),
            _ => {}
        }
        Mode::Path
    }

    /// Handles a key among the folders and says which mode follows.
    pub(super) fn update_child_mode(&mut self, key: &Key, cfg: &Config) -> Mode {
        self.denied_dir.clear(); // any keypress dismisses the last refusal

        if self.searching {
            match key.kind {
                Kind::Esc => {
                    self.clear_search();
                    return Mode::Path; // back to the path bar, to avoid an accidental selection
                }
                Kind::Enter => {
                    self.searching = false;
                    // Enter acts on the selection at once.
                    let Some(target) = self.selected_child() else {
                        return Mode::Path;
                    };
                    if self.enter_dir(&target) {
                        return self.descend_mode();
                    }
                }
                _ => self.edit_filter(key),
            }
            // Navigation while searching: the arrow keys alone.
            match key.kind {
                Kind::Up if self.selected_child_index > 0 => self.selected_child_index -= 1,
                Kind::Up => return Mode::Path,
                Kind::Down if self.selected_child_index + 1 < self.child_dirs.len() => self.selected_child_index += 1,
                _ => {}
            }
            return Mode::Child;
        }

        match cfg.screen(ScreenId::PathChildren).act(&key.name) {
            Action::Back | Action::PathMode => return Mode::Grid,
            Action::Search => self.start_search(),
            Action::MoveV => {
                if is_down(&cfg.keys, key) {
                    if self.selected_child_index + 1 < self.child_dirs.len() {
                        self.selected_child_index += 1;
                    }
                } else if self.selected_child_index > 0 {
                    self.selected_child_index -= 1;
                } else {
                    return Mode::Path;
                }
            }
            Action::Confirm => {
                let Some(target) = self.selected_child() else {
                    return Mode::Path;
                };
                if self.enter_dir(&target) {
                    return self.descend_mode();
                }
            }
            Action::ToggleHidden => self.toggle_hidden(),
            _ => {}
        }
        Mode::Child
    }

    /// The path bar, trimmed to width; an empty line when there is no path.
    pub(super) fn render_path_bar(&self, active: bool, styles: &Styles, width: usize) -> Line {
        if self.path_components.is_empty() {
            return Line::new();
        }
        let rendered: Vec<Line> = self
            .path_components
            .iter()
            .enumerate()
            .map(|(i, component)| {
                let label = glyph::label(component); // a folder name is drawn, never trusted
                if active && i == self.selected_path_index {
                    // Brackets in the place of the padding: the selected
                    // folder shows without colour, and no folder moves.
                    Line::styled(format!("[{label}]"), styles.selected_path)
                } else {
                    Line::plain(" ").then(Line::styled(label, styles.path)).then(Line::plain(" "))
                }
            })
            .collect();
        let widths: Vec<usize> = rendered.iter().map(Line::width).collect();
        let separator =
            Line::plain(" ").then(Line::styled(MAIN_SEPARATOR.to_string(), styles.path_separator)).then(Line::plain(" "));
        let ellipsis = Line::plain(" ").then(Line::styled("…", styles.path)).then(Line::plain(" "));
        let (start, end) = path_window(&widths, separator.width(), ellipsis.width(), self.selected_path_index, width);

        let mut parts = Vec::new();
        if start > 0 {
            parts.push(ellipsis.clone());
        }
        parts.extend(rendered[start..end].iter().cloned());
        if end < rendered.len() {
            parts.push(ellipsis);
        }
        let mut bar = Line::new();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                bar = bar.then(separator.clone());
            }
            bar = bar.then(part);
        }
        bar.truncate(width, "...")
    }

    /// Lists the folders under the path bar, at most max_visible of them,
    /// with the search line and the last refusal under it. Nothing outside
    /// path mode.
    pub(super) fn render_child_dirs(&self, mode: Mode, styles: &Styles, width: usize, max_visible: usize) -> Block {
        if mode != Mode::Child && mode != Mode::Path {
            return Vec::new();
        }
        let note = |text: &str, paint: Paint| Line::styled(text, paint).truncate(width, "...");
        let mut content: Block = if self.child_dirs_error {
            vec![note("  [cannot read directory: permission denied or path invalid]", styles.offline)]
        } else if self.child_dirs.is_empty() {
            let msg = if self.filter.is_empty() { "  [no sub-directories]" } else { "  [no matches]" };
            vec![note(msg, styles.help)]
        } else {
            let rows: Vec<Line> = self
                .child_dirs
                .iter()
                .enumerate()
                .map(|(i, dir)| {
                    let selected = mode == Mode::Child && i == self.selected_child_index;
                    let (paint, marker) =
                        if selected { (styles.selected_child_dir, "› ") } else { (styles.child_dir, "  ") };
                    Line::plain("  ")
                        .then(Line::styled(format!("{marker}{}", glyph::label(dir)), paint))
                        .then(Line::plain("  "))
                        .truncate(width, "...")
                })
                .collect();
            let max_visible = max_visible.max(1);
            let start = if mode == Mode::Child && self.selected_child_index >= max_visible {
                self.selected_child_index - max_visible + 1
            } else {
                0
            };
            rows[start..(start + max_visible).min(rows.len())].to_vec()
        };

        // We are still in the old directory, so the refusal goes under its listing.
        if !self.denied_dir.is_empty() {
            let refusal =
                format!("  [cannot enter {}: permission denied or path invalid]", glyph::label(&self.denied_dir));
            content.push(note(&refusal, styles.offline));
        }
        if self.searching || !self.filter.is_empty() {
            // Enter ends the typing, not the filter.
            let cursor = if self.searching { "_" } else { "" };
            content.push(note(&format!("Search: {}{cursor}", self.filter), Paint::fg(Some(Colour::Indexed(220)))));
        }
        content
    }
}

/// How many folders path mode lists at once when there is room; the list
/// scrolls with the selection.
pub(super) const MAX_CHILD_DIR_ROWS: usize = 5;

/// Picks the run of components that fits budget, always including cursor and
/// growing outward from it. Widths rather than text: the components are
/// styled, so only the caller can measure them.
fn path_window(widths: &[usize], sep_width: usize, ellipsis_width: usize, cursor: usize, budget: usize) -> (usize, usize) {
    let n = widths.len();
    if n == 0 {
        return (0, 0);
    }
    let cursor = cursor.min(n - 1);
    // Counts the "…" markers only on the sides that actually elide.
    let span = |s: usize, e: usize| {
        let mut w = (e - s - 1) * sep_width + widths[s..e].iter().sum::<usize>();
        if s > 0 {
            w += ellipsis_width + sep_width;
        }
        if e < n {
            w += ellipsis_width + sep_width;
        }
        w
    };
    if span(0, n) <= budget {
        return (0, n);
    }
    // The cursor's component is always shown, even when it alone overflows;
    // the bar is truncated then.
    let (mut start, mut end) = (cursor, cursor + 1);
    loop {
        let mut grew = false;
        if end < n && span(start, end + 1) <= budget {
            end += 1;
            grew = true;
        }
        if start > 0 && span(start - 1, end) <= budget {
            start -= 1;
            grew = true;
        }
        if !grew {
            return (start, end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::paint::block_text;
    use super::*;
    use crate::lair::testdir::TestDir;
    use crate::settings;

    #[test]
    fn collapse_and_split() {
        assert_eq!(collapse_home("/home/u/code", "/home/u", '/'), "~/code");
        assert_eq!(collapse_home("/home/u", "/home/u", '/'), "~");
        assert_eq!(collapse_home("/home/uu/code", "/home/u", '/'), "/home/uu/code");
        assert_eq!(collapse_home("/etc", "", '/'), "/etc");
        assert_eq!(collapse_home("C:\\Users\\u\\x", "C:\\Users\\u", '\\'), "~\\x");
        assert_eq!(split_path("/home/lucky", '/'), ["/", "home", "lucky"]);
        assert_eq!(split_path("/", '/'), ["/"]);
        assert_eq!(split_path("~/code/", '/'), ["~", "code"]);
        assert_eq!(split_path("C:\\Users", '\\'), ["C:", "Users"]);
    }

    fn model_at(tmp: &TestDir) -> PathModel {
        let mut m = PathModel { current_path: tmp.path().to_string_lossy().into_owned(), ..PathModel::default() };
        m.path_components = split_path(&m.current_path, MAIN_SEPARATOR);
        m.selected_path_index = m.path_components.len() - 1;
        m.list_child_dirs();
        m
    }

    #[cfg(unix)]
    #[test]
    fn lists_folders_hides_dotted_ones_and_filters() {
        let tmp = TestDir::new();
        for dir in ["beta", "Alpha", ".hidden", "alphabet"] {
            tmp.mkdir(dir);
        }
        tmp.write("file.txt", "");
        let mut m = model_at(&tmp);
        assert_eq!(m.child_dirs, ["Alpha", "alphabet", "beta"]);
        assert_eq!(m.build_path_from_components(m.selected_path_index), m.current_path);
        assert_eq!(m.build_path_from_components(0), "/");

        m.toggle_hidden();
        assert_eq!(m.child_dirs, [".hidden", "Alpha", "alphabet", "beta"]);
        m.toggle_hidden();

        let cfg = settings::defaults();
        assert_eq!(m.update_path_mode(&Key::named("e"), &cfg), Mode::Path);
        assert!(m.searching);
        m.update_path_mode(&Key::typed("ALP"), &cfg);
        assert_eq!(m.child_dirs, ["Alpha", "alphabet"], "the filter ignores case");
        m.update_path_mode(&Key::named("q"), &cfg);
        assert_eq!(m.filter, "ALPq", "while searching, every letter is typed");
        m.update_path_mode(&Key::named("backspace"), &cfg);
        assert_eq!(m.update_path_mode(&Key::named("enter"), &cfg), Mode::Path);
        assert!(!m.searching && m.filter == "ALP", "Enter ends the typing, not the filter");
        assert_eq!(m.update_path_mode(&Key::named("down"), &cfg), Mode::Child);
        assert_eq!(m.update_child_mode(&Key::named("up"), &cfg), Mode::Path, "up from the first child is the path bar");
        assert_eq!(m.update_path_mode(&Key::named("esc"), &cfg), Mode::Grid);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_folder_says_so() {
        let tmp = TestDir::new();
        let mut m = model_at(&tmp);
        m.path_components.push("gone".into());
        m.selected_path_index += 1;
        m.list_child_dirs();
        assert!(m.child_dirs_error);
        let styles = Styles::default();
        let text = block_text(&m.render_child_dirs(Mode::Path, &styles, 80, 5));
        assert_eq!(text, "  [cannot read directory: permission denied or path invalid]");
        assert!(m.render_child_dirs(Mode::Grid, &styles, 80, 5).is_empty());
    }

    #[test]
    fn the_path_bar_marks_the_selected_folder_and_elides_around_it() {
        let styles = Styles::default();
        let mut m = PathModel {
            path_components: ["~", "code", "chronyx", "rako", "src"].iter().map(|s| s.to_string()).collect(),
            selected_path_index: 4,
            ..PathModel::default()
        };
        let sep = MAIN_SEPARATOR;
        let full = m.render_path_bar(true, &styles, 80).text();
        assert_eq!(full, format!(" ~  {sep}  code  {sep}  chronyx  {sep}  rako  {sep} [src]"));
        assert_eq!(m.render_path_bar(false, &styles, 80).text().trim_end(), full.replace("[src]", " src").trim_end());

        let narrow = m.render_path_bar(true, &styles, 24).text();
        assert!(narrow.starts_with(" … ") && narrow.ends_with("[src]") && Line::plain(narrow.clone()).width() <= 24, "{narrow}");
        m.selected_path_index = 0;
        let left = m.render_path_bar(true, &styles, 24).text();
        assert!(left.starts_with("[~]") && left.ends_with(" … "), "{left}");
        assert_eq!(PathModel::default().render_path_bar(true, &styles, 80), Line::new());
    }

    #[test]
    fn path_window_grows_outward_from_the_cursor() {
        let w = [3, 6, 9, 6, 5];
        assert_eq!(path_window(&w, 3, 3, 4, 100), (0, 5));
        assert_eq!(path_window(&w, 3, 3, 4, 24), (3, 5));
        assert_eq!(path_window(&w, 3, 3, 2, 1), (2, 3), "the cursor's folder always shows");
        assert_eq!(path_window(&[], 3, 3, 0, 10), (0, 0));
    }

    #[test]
    fn folders_scroll_with_the_selection_and_names_are_drawn_safely() {
        let styles = Styles::default();
        let m = PathModel {
            child_dirs: (0..8).map(|i| format!("d{i}")).chain(["bad\x1b[2J".to_string()]).collect(),
            selected_child_index: 6,
            filter: "d".into(),
            searching: true,
            denied_dir: "locked".into(),
            ..PathModel::default()
        };
        let text = block_text(&m.render_child_dirs(Mode::Child, &styles, 80, 3));
        assert_eq!(
            text,
            "    d4  \n    d5  \n  › d6  \n  [cannot enter locked: permission denied or path invalid]\nSearch: d_"
        );
        let all = block_text(&m.render_child_dirs(Mode::Path, &styles, 80, 20));
        assert!(!all.contains('\x1b') && all.contains("bad\u{fffd}[2J"), "{all}");
        let empty = PathModel { filter: "zz".into(), ..PathModel::default() };
        assert_eq!(block_text(&empty.render_child_dirs(Mode::Path, &styles, 80, 3)), "  [no matches]\nSearch: zz");
    }
}
