//! The grid viewport is stateless: the visible window on each axis is derived
//! from the cursor at render time, so no offset needs to be stored or kept in
//! sync with cursor movement. Popups that do not fit scroll by one rule, kept
//! here too.

use super::paint::{Line, Paint};
use crate::glyph;

/// The visible slice of one grid axis. end is exclusive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridWindow {
    pub start: usize,
    pub end: usize,
    pub hidden_before: usize,
    pub hidden_after: usize,
}

impl GridWindow {
    pub fn scrolling(&self) -> bool {
        self.hidden_before + self.hidden_after > 0
    }
}

/// Centres the visible span on the cursor and clamps it to the grid.
/// Axis-agnostic: used for rows and columns alike.
pub fn window(cursor: usize, total: usize, visible: usize) -> GridWindow {
    if total == 0 {
        return GridWindow::default();
    }
    if visible >= total {
        return GridWindow { start: 0, end: total, ..GridWindow::default() };
    }
    let visible = visible.max(1);
    let cursor = cursor.min(total - 1);
    let offset = cursor.saturating_sub(visible / 2).min(total - visible);
    GridWindow { start: offset, end: offset + visible, hidden_before: offset, hidden_after: total - (offset + visible) }
}

/// How many cells of size cell_size fit in budget. When the whole axis fits,
/// it is total. Otherwise reserve is subtracted (space for scroll indicators)
/// and at least one cell is always shown.
pub fn visible_count(budget: usize, cell_size: usize, total: usize, reserve: usize) -> usize {
    if cell_size == 0 || total == 0 || budget / cell_size >= total {
        return total;
    }
    (budget.saturating_sub(reserve) / cell_size).max(1)
}

/// The widest a cell's text is ever allowed to be.
pub const GRID_MAX_TEXT_WIDTH: usize = 25;
/// The narrowest a cell may be compressed to when terminal space is tight (8
/// text columns + padding + border).
pub const MIN_CELL_FOOTPRINT: usize = 12;

/// The on-screen width of one rendered cell: the widest content across all
/// cells (so the grid keeps its shape while scrolling) plus mark, the room a
/// batch mark takes in front of a name; capped at GRID_MAX_TEXT_WIDTH, plus
/// padding (1+1) and border (1+1). The content is never narrower than one
/// column, so the header label [A] always fits its cell.
pub fn cell_footprint(grid: &[Vec<String>], mark: usize) -> usize {
    let widest = grid.iter().flatten().map(|cell| glyph::width(cell)).max().unwrap_or(0);
    (widest + mark).clamp(1, GRID_MAX_TEXT_WIDTH) + 4
}

/// Clamps the content-preferred cell footprint to what the terminal affords
/// the minimum 2-column window, so text length can widen cells only within
/// available space, never past it. Compression stops at MIN_CELL_FOOTPRINT to
/// keep truncated text legible; narrower content simply keeps its natural size.
pub fn fit_footprint(content: usize, width_budget: usize, total_cols: usize) -> usize {
    let min_cols = total_cols.min(2);
    if min_cols < 1 {
        return content;
    }
    // The appended ▸ marker takes two columns while the grid scrolls.
    let avail = if total_cols > min_cols { width_budget.saturating_sub(2) } else { width_budget };
    content.min((avail / min_cols).max(MIN_CELL_FOOTPRINT))
}

// One rule for a popup whose rows do not fit the terminal: the rows scroll as
// one block between the popup's pinned top and bottom, with a scrollbar
// beside them. The key sheet, explain and the dropdown all use it, so "taller
// than the screen" has one answer.

/// Says how many of total rows show at once in room lines, and the largest
/// scroll offset. At least three rows show, however small the terminal.
pub fn fit_rows(total: usize, room: usize) -> (usize, usize) {
    let viewport_h = total.min(room.max(3));
    (viewport_h, total - viewport_h)
}

/// Moves offset a page for PgUp and PgDn, one row short of a full page so a
/// line of context carries over. None for any other key.
pub fn page_offset(key: &str, offset: usize, viewport_h: usize, max_offset: usize) -> Option<usize> {
    let page = viewport_h.saturating_sub(1);
    match key {
        "pgup" => Some(offset.saturating_sub(page)),
        "pgdown" => Some((offset + page).min(max_offset)),
        _ => None,
    }
}

/// The block as drawn: viewport_h rows from offset, each padded to width,
/// with the scrollbar column when there are more rows than show.
pub fn scroll_rows(lines: &[Line], offset: usize, viewport_h: usize, width: usize, fill: Paint, track: Paint) -> Vec<Line> {
    let viewport_h = viewport_h.min(lines.len());
    let offset = offset.min(lines.len() - viewport_h);
    let mut body: Vec<Line> = lines[offset..offset + viewport_h].iter().map(|l| l.clone().pad_to(width, fill)).collect();
    if lines.len() > viewport_h {
        let bars = scrollbar_column(lines.len(), offset, viewport_h);
        for (row, thumb) in body.iter_mut().zip(bars) {
            row.push(" ", fill);
            if thumb {
                row.push("█", Paint { bold: true, ..fill });
            } else {
                row.push("░", track);
            }
        }
    }
    body
}

/// viewport_h cells, true for the thumb and false for the track, for a list
/// of total lines scrolled to offset. The thumb's length is proportional to
/// the visible fraction and its position maps offset linearly, so the bottom
/// offset lands the thumb flush against the track's end.
fn scrollbar_column(total: usize, offset: usize, viewport_h: usize) -> Vec<bool> {
    let thumb_len = (viewport_h * viewport_h / total.max(1)).clamp(1, viewport_h.max(1));
    let max_offset = total.saturating_sub(viewport_h).max(1);
    let thumb_start = (offset * (viewport_h - thumb_len) / max_offset).min(viewport_h - thumb_len);
    (0..viewport_h).map(|i| i >= thumb_start && i < thumb_start + thumb_len).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_centres_on_the_cursor_and_clamps() {
        assert_eq!(window(0, 0, 3), GridWindow::default());
        assert_eq!(window(2, 5, 9), GridWindow { start: 0, end: 5, hidden_before: 0, hidden_after: 0 });
        assert_eq!(window(0, 10, 3), GridWindow { start: 0, end: 3, hidden_before: 0, hidden_after: 7 });
        assert_eq!(window(5, 10, 3), GridWindow { start: 4, end: 7, hidden_before: 4, hidden_after: 3 });
        assert_eq!(window(9, 10, 3), GridWindow { start: 7, end: 10, hidden_before: 7, hidden_after: 0 });
        assert_eq!(window(99, 10, 0).end, 10, "at least one cell, cursor clamped");
        assert!(window(5, 10, 3).scrolling() && !window(0, 3, 3).scrolling());
    }

    #[test]
    fn visible_count_reserves_room_only_when_scrolling() {
        assert_eq!(visible_count(12, 3, 4, 1), 4, "the whole axis fits: no reserve");
        assert_eq!(visible_count(11, 3, 4, 1), 3);
        assert_eq!(visible_count(9, 3, 4, 1), 2);
        assert_eq!(visible_count(1, 3, 4, 1), 1, "at least one");
        assert_eq!(visible_count(5, 0, 4, 1), 4);
    }

    #[test]
    fn footprints() {
        let grid = vec![vec!["ab".to_string(), String::new()], vec!["啸龙志".to_string(), "x".repeat(40)]];
        assert_eq!(cell_footprint(&grid, 0), GRID_MAX_TEXT_WIDTH + 4);
        assert_eq!(cell_footprint(&grid[..1], 0), 6);
        assert_eq!(cell_footprint(&grid[..1], 2), 8, "a batch mark takes its room");
        assert_eq!(cell_footprint(&[vec![String::new()]], 0), 5, "never narrower than one column");

        assert_eq!(fit_footprint(29, 100, 3), 29);
        assert_eq!(fit_footprint(29, 40, 3), 19, "compressed to the two-column window less the marker");
        assert_eq!(fit_footprint(29, 10, 3), MIN_CELL_FOOTPRINT, "never below the floor");
        assert_eq!(fit_footprint(8, 10, 3), 8, "narrow content keeps its size");
        assert_eq!(fit_footprint(29, 40, 0), 29);
    }

    #[test]
    fn popups_page_with_a_line_of_context() {
        assert_eq!(fit_rows(10, 20), (10, 0));
        assert_eq!(fit_rows(10, 6), (6, 4));
        assert_eq!(fit_rows(10, 1), (3, 7), "at least three rows show");
        assert_eq!(page_offset("pgdown", 0, 6, 4), Some(4));
        assert_eq!(page_offset("pgdown", 0, 6, 20), Some(5));
        assert_eq!(page_offset("pgup", 3, 6, 20), Some(0));
        assert_eq!(page_offset("x", 3, 6, 20), None);
    }

    #[test]
    fn the_scrollbar_reaches_both_ends() {
        let thumb = |offset| scrollbar_column(20, offset, 5);
        assert_eq!(thumb(0), [true, false, false, false, false]);
        assert_eq!(thumb(15), [false, false, false, false, true]);
        let lines: Vec<Line> = (0..6).map(|i| Line::plain(format!("row{i}"))).collect();
        let none = Paint::default();
        let rows = scroll_rows(&lines, 99, 3, 6, none, none);
        assert_eq!(rows.iter().map(Line::text).collect::<Vec<_>>(), ["row3   ░", "row4   ░", "row5   █"]);
        let all = scroll_rows(&lines, 0, 9, 6, none, none);
        assert_eq!(all.len(), 6);
        assert_eq!(all[0].text(), "row0  ", "no scrollbar when everything shows");
    }
}
