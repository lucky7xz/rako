//! The key sheet: one reference for every screen's keys, opened with the help
//! key (? by default). It replaces per-screen help lines, so the footer only
//! carries key_hint.

use super::key::Key;
use super::model::Model;
use super::paint::{Block, Line, Paint};
use super::styles::{POPUP_FRAME_H, POPUP_FRAME_V};
use super::update::{is_down, is_up};
use super::viewport::{fit_rows, page_offset, scroll_rows};
use super::highlight::HL_COMMENT;
use crate::glyph;
use crate::settings::{Action, Config, ScreenId};

/// The open key sheet.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SheetState {
    /// The first visible row when the sheet is taller than the screen.
    pub offset: usize,
}

/// One screen's bindings: what you press, and what it does.
struct SheetSection {
    title: &'static str,
    bindings: Vec<(String, &'static str)>,
    /// The screen the sheet was opened from.
    here: bool,
}

/// The order the sheet prints in: its sections (title, whether glassroot
/// blocks the whole screen), and in each the binds it shows, named by the
/// screen of the key table they stand on. Only the order is the sheet's own;
/// the keys and the words come from the table (settings/keymap.rs), so the
/// sheet cannot say something the handlers do not do.
type Section = (&'static str, bool, &'static [(ScreenId, Action)]);

const SHEET_LAYOUT: &[Section] = &[
    (
        "GRID",
        false,
        &[
            (ScreenId::Grid, Action::Confirm),
            (ScreenId::Grid, Action::Explain),
            (ScreenId::Grid, Action::Jump),
            (ScreenId::Grid, Action::Move),
            (ScreenId::Grid, Action::PathMode),
            (ScreenId::Grid, Action::OpenInventory),
            (ScreenId::Grid, Action::PinDeck),
            (ScreenId::Grid, Action::PrevDeck),
            (ScreenId::Grid, Action::NextDeck),
            (ScreenId::GridLeader, Action::PickDeck),
            (ScreenId::Grid, Action::SwitchDeck),
            (ScreenId::GridLeader, Action::Batch),
            (ScreenId::Grid, Action::Back),
        ],
    ),
    (
        "FOLDER",
        false,
        &[
            (ScreenId::Folder, Action::MoveV),
            (ScreenId::Folder, Action::Jump),
            (ScreenId::Folder, Action::Confirm),
            (ScreenId::Folder, Action::Explain),
            (ScreenId::FolderLeader, Action::Batch),
            (ScreenId::Folder, Action::Back),
        ],
    ),
    (
        "BATCH",
        true,
        &[
            (ScreenId::BatchMarking, Action::Mark),
            (ScreenId::BatchMarking, Action::Launch),
            (ScreenId::BatchLayout, Action::MoveH),
            (ScreenId::BatchLayout, Action::MoveV),
            (ScreenId::BatchLayout, Action::Back),
        ],
    ),
    (
        "PATH",
        true,
        &[
            (ScreenId::PathBar, Action::MoveH),
            (ScreenId::PathBar, Action::Descend),
            (ScreenId::PathChildren, Action::MoveV),
            (ScreenId::PathBar, Action::Confirm),
            (ScreenId::PathBar, Action::Search),
            (ScreenId::PathBar, Action::ToggleHidden),
            (ScreenId::PathBar, Action::Back),
        ],
    ),
    (
        "INVENTORY",
        true,
        &[
            (ScreenId::Inventory, Action::MoveV),
            (ScreenId::Inventory, Action::MoveH),
            (ScreenId::Inventory, Action::Confirm),
            (ScreenId::Inventory, Action::Specs),
            (ScreenId::Inventory, Action::Edit),
            (ScreenId::Inventory, Action::Trash),
            (ScreenId::Inventory, Action::Back),
        ],
    ),
    (
        "EXPLAIN",
        false,
        &[
            (ScreenId::ExplainPopup, Action::Scroll),
            (ScreenId::ExplainPopup, Action::Copy),
            (ScreenId::ExplainPopup, Action::Close),
        ],
    ),
    (
        "ANYWHERE",
        false,
        &[(ScreenId::Grid, Action::Help), (ScreenId::Grid, Action::LockSession), (ScreenId::Grid, Action::Quit)],
    ),
];

/// Every screen's keys as the key table has them under cfg, so a remapped key
/// shows as remapped. Glassroot leaves out what it blocks, so the sheet never
/// offers a key that does nothing.
fn sheet_sections(cfg: &Config, glassroot: bool) -> Vec<SheetSection> {
    SHEET_LAYOUT
        .iter()
        .filter(|(_, gated, _)| !(glassroot && *gated))
        .map(|(title, _, picks)| SheetSection {
            title,
            here: false,
            bindings: picks
                .iter()
                .filter_map(|(screen, act)| cfg.screen(*screen).bind(*act).cloned())
                .filter(|b| !(glassroot && b.gated))
                .map(|b| (b.label(), b.does))
                .collect(),
        })
        .collect()
}

impl Model {
    /// The screen the user is on, as the key table files it: its section of
    /// the key sheet, and what q does there. q quits only from the grid and
    /// backs out one step elsewhere; explain closes on any key, so it has no
    /// q of its own.
    fn here(&self) -> (&'static str, &'static str) {
        let s = self.config.screen(self.shown_screen());
        (s.sheet, s.q)
    }

    /// The footer's reminder of the two keys everyone needs: the key sheet,
    /// and what q does here.
    ///
    /// While the leader waits for its second key the hint says so, "m +
    /// [...]", so a press is seen to have landed; what may follow is on the
    /// key sheet. It is padded to the usual hint's width: the footer is
    /// centred on this line and must not move for half a second.
    pub(super) fn key_hint(&self) -> String {
        let hint = match self.here() {
            (_, "") => "any key closes".to_string(),
            (_, q) => format!("{} help · q {q}", self.config.keys.help),
        };
        if !self.leader.pending {
            return hint;
        }
        let waiting = format!("{} + [...]", self.config.keys.leader);
        let short = glyph::width(&hint).saturating_sub(glyph::width(&waiting));
        format!("{waiting}{}", " ".repeat(short))
    }

    /// The sheet as this screen shows it: the current screen's section first,
    /// marked here.
    fn sheet_here(&self) -> Vec<SheetSection> {
        let (here, _) = self.here();
        let mut secs = sheet_sections(&self.config, self.glassroot_mode);
        if let Some(i) = secs.iter().position(|s| s.title == here) {
            let mut current = secs.remove(i);
            current.here = true;
            secs.insert(0, current);
        }
        secs
    }

    /// Scrolls the open sheet a line (up/down) or a page (PgUp/PgDn); any
    /// other key closes it and does nothing else.
    pub(super) fn update_key_sheet(&mut self, key: &Key) {
        let Some(sheet) = self.sheet else { return };
        let (_, viewport_h, max_offset) = self.sheet_metrics();
        let offset = if let Some(paged) = page_offset(&key.name, sheet.offset, viewport_h, max_offset) {
            paged
        } else if is_up(&self.config.keys, key) {
            sheet.offset.saturating_sub(1)
        } else if is_down(&self.config.keys, key) {
            sheet.offset + 1
        } else {
            self.sheet = None;
            return;
        };
        self.sheet = Some(SheetState { offset: offset.min(max_offset) });
    }

    /// The width the sheet's rows are packed to: up to 60 columns, narrower
    /// when the terminal is, so the whole popup stays on screen. Popups float
    /// over the full terminal, so the frame is only the popup's border and
    /// padding, and the scrollbar column.
    fn sheet_width(&self) -> usize {
        self.term_width.saturating_sub(POPUP_FRAME_H + 2).clamp(8, 60)
    }

    /// The sheet's rows, how many fit on screen, and the largest scroll
    /// offset. The view and the scroll keys both ask here, so their numbers
    /// agree.
    fn sheet_metrics(&self) -> (Vec<Line>, usize, usize) {
        let lines = self.sheet_lines(self.sheet_width());
        let frame = POPUP_FRAME_V + 4; // + title, two spacers, hint
        let (viewport_h, max_offset) = fit_rows(lines.len(), self.term_height.saturating_sub(frame));
        (lines, viewport_h, max_offset)
    }

    /// Lays the sections out width columns wide: a blank line between them,
    /// each section's title (the current one in the accent colour behind a ▸,
    /// the rest dim), then its bindings as "[keys] does" chips packed into
    /// rows, kept apart by " · ".
    fn sheet_lines(&self, width: usize) -> Vec<Line> {
        let fill = Paint::default().on(self.styles.popup_bg);
        let dim = fill.with_fg(self.styles.help.fg);
        let key = fill.with_fg(self.styles.selected_cursor.fg);

        let mut lines = Vec::new();
        for (i, s) in self.sheet_here().iter().enumerate() {
            if i > 0 {
                lines.push(Line::new());
            }
            lines.push(if s.here {
                Line::styled(format!("▸ {}", s.title), key.bold())
            } else {
                Line::styled(format!("  {}", s.title), dim.bold())
            });
            let mut row = Line::new();
            for (keys, does) in &s.bindings {
                let chip = Line::styled("[", dim)
                    .then(Line::styled(keys.clone(), key))
                    .then(Line::styled("]", dim))
                    .then(Line::styled(format!(" {does}"), fill))
                    .truncate(width.saturating_sub(2), "...");
                if row.width() > 0 && row.width() + 3 + chip.width() > width {
                    lines.push(std::mem::take(&mut row));
                }
                if row.width() == 0 {
                    row.push("  ", fill); // under the title, past the ▸
                } else {
                    row.push(" · ", dim);
                }
                row = row.then(chip);
            }
            if row.width() > 0 {
                lines.push(row);
            }
        }
        lines
    }

    /// Draws the sheet as a popup, the dropdown's look, scrolled to the
    /// current offset with a scrollbar when it doesn't fit. Rows are padded
    /// to the packing width, not their own, so the border stays still while
    /// scrolling.
    pub(super) fn render_key_sheet(&self) -> Block {
        let (lines, viewport_h, max_offset) = self.sheet_metrics();
        let width = self.sheet_width();
        let fill = Paint::default().on(self.styles.popup_bg);
        let offset = self.sheet.map_or(0, |s| s.offset);
        let hint = if max_offset > 0 { "PgUp/PgDn scroll · any other key closes" } else { "any key closes" };

        // The title and hint start in the ▸ column, one level out from the sections.
        let mut raw = vec![Line::styled("Keys", self.styles.title.on(self.styles.popup_bg)), Line::new()];
        raw.extend(scroll_rows(&lines, offset, viewport_h, width, fill, fill.with_fg(Some(HL_COMMENT))));
        raw.push(Line::new());
        raw.push(Line::styled(glyph::truncate(hint, width, "..."), fill));
        self.styles.frame_popup(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    fn titles(secs: &[SheetSection]) -> Vec<&str> {
        secs.iter().map(|s| s.title).collect()
    }

    #[test]
    fn the_sheet_prints_the_key_table() {
        let secs = sheet_sections(&settings::defaults(), false);
        assert_eq!(titles(&secs), ["GRID", "FOLDER", "BATCH", "PATH", "INVENTORY", "EXPLAIN", "ANYWHERE"]);
        let grid = &secs[0].bindings;
        assert_eq!(grid[0], ("enter".to_string(), "run cell, open folder"));
        assert!(grid.contains(&("m 1-9".to_string(), "switch profile")));
        assert!(grid.contains(&("alt+1-9".to_string(), "switch profile")));
        assert!(grid.contains(&("m b".to_string(), "batch mode")));
        assert_eq!(secs[6].bindings.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(), ["?", "alt+r", "ctrl+c"]);
        // Every pick names a bind the table has.
        for (title, _, picks) in SHEET_LAYOUT {
            let section = secs.iter().find(|s| s.title == *title).unwrap();
            assert_eq!(section.bindings.len(), picks.len(), "{title}");
        }
    }

    // A remapped key shows as remapped.
    #[test]
    fn remaps_show() {
        let mut cfg = settings::defaults();
        cfg.keys.explain = "x".into();
        cfg.keys.leader = ",".into();
        cfg.keys.disable_vim = true;
        cfg.keys.init_controls();
        let grid = &sheet_sections(&cfg, false)[0].bindings;
        assert!(grid.contains(&("x".to_string(), "explain")));
        assert!(grid.contains(&(", b".to_string(), "batch mode")));
        assert!(grid.contains(&("←↑↓→ wasd".to_string(), "move")));
    }

    // Glassroot leaves out what it blocks: whole screens, and single keys.
    #[test]
    fn glassroot_leaves_out_what_it_blocks() {
        let secs = sheet_sections(&settings::defaults(), true);
        assert_eq!(titles(&secs), ["GRID", "FOLDER", "EXPLAIN", "ANYWHERE"]);
        let all: Vec<&str> = secs.iter().flat_map(|s| &s.bindings).map(|b| b.1).collect();
        for gone in ["inventory", "path mode", "anchor profile", "batch mode", "batch these", "copy"] {
            assert!(!all.contains(&gone), "{gone} is offered to a glassroot guest");
        }
        assert!(all.contains(&"explain") && all.contains(&"switch profile"));
    }
}
