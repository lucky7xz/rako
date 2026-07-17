//! Layout constants, element visibility, and the stateless grid viewport.
//! Mirrors drako's ui/layout.go and ui/viewport.go.

use crate::config::Config;

pub const GRID_CELL_HEIGHT: usize = 4;
pub const GRID_MAX_TEXT_WIDTH: usize = 25;
/// The narrowest a cell may be compressed to when terminal space is tight
/// (8 text columns + padding + border).
pub const MIN_CELL_FOOTPRINT: usize = 12;

pub const LAYOUT_HEADER_HEIGHT: usize = 10; // logo + spacing
pub const LAYOUT_VERT_PADDING: usize = 2;

/// A bigger grid scrolls instead of demanding more terminal.
pub const MIN_VISIBLE_GRID_ROWS: i64 = 3;

/// The app frame margin (lipgloss Margin(1, 2)).
pub const APP_MARGIN_V: usize = 2; // top + bottom
pub const APP_MARGIN_H: usize = 4; // left + right

/// One rendered cell is 3 lines: border top, content, border bottom.
pub const CELL_RENDER_HEIGHT: usize = 3;

/// Which chrome elements are visible at this terminal size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub show_header: bool,
    pub show_footer: bool,
}

/// Prioritize the grid and footer: too short hides the header first, then
/// the footer.
pub fn calculate_layout(_term_w: u16, term_h: u16, cfg: &Config) -> Layout {
    let grid_height = (cfg.y.clamp(0, MIN_VISIBLE_GRID_ROWS) as usize) * GRID_CELL_HEIGHT;
    let footer_height = 14;
    let full_height = grid_height + LAYOUT_HEADER_HEIGHT + footer_height + LAYOUT_VERT_PADDING;

    let mut l = Layout { show_header: true, show_footer: true };
    if (term_h as usize) < full_height {
        l.show_header = false;
        if (term_h as usize) < grid_height + footer_height + LAYOUT_VERT_PADDING {
            l.show_footer = false;
        }
    }
    l
}

/// The visible slice of one grid axis. `end` is exclusive.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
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

/// Center the visible span on the cursor and clamp to the grid.
pub fn window(cursor: usize, total: usize, visible: usize) -> GridWindow {
    if total == 0 {
        return GridWindow::default();
    }
    if visible >= total {
        return GridWindow { start: 0, end: total, ..Default::default() };
    }
    let visible = visible.max(1);
    let cursor = cursor.min(total - 1);
    let offset = cursor.saturating_sub(visible / 2).min(total - visible);
    GridWindow {
        start: offset,
        end: offset + visible,
        hidden_before: offset,
        hidden_after: total - (offset + visible),
    }
}

/// How many cells of `cell_size` fit in `budget`. When the whole axis fits,
/// returns total; otherwise `reserve` is subtracted (scroll indicators) and
/// at least one cell is always shown.
pub fn visible_count(budget: usize, cell_size: usize, total: usize, reserve: usize) -> usize {
    if cell_size == 0 || total == 0 {
        return total;
    }
    if budget / cell_size >= total {
        return total;
    }
    (budget.saturating_sub(reserve) / cell_size).max(1)
}

/// The on-screen width of one rendered cell: the widest content across ALL
/// cells, capped at GRID_MAX_TEXT_WIDTH, plus padding (1+1) and border (1+1).
pub fn cell_footprint(grid: &[Vec<String>]) -> usize {
    use unicode_width::UnicodeWidthStr;
    let widest = grid.iter().flatten().map(|c| c.as_str().width()).max().unwrap_or(0);
    widest.min(GRID_MAX_TEXT_WIDTH) + 4
}

/// Clamp the content-preferred footprint to what the terminal affords the
/// minimum 2-column window; compression stops at MIN_CELL_FOOTPRINT.
pub fn fit_footprint(content: usize, width_budget: usize, total_cols: usize) -> usize {
    let min_cols = total_cols.min(2);
    if min_cols < 1 {
        return content;
    }
    let mut avail = width_budget;
    if total_cols > min_cols {
        avail = avail.saturating_sub(2); // the appended ▸ marker
    }
    content.min((avail / min_cols).max(MIN_CELL_FOOTPRINT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_centers_and_clamps() {
        assert_eq!(window(0, 5, 10), GridWindow { start: 0, end: 5, ..Default::default() });
        let w = window(4, 9, 3);
        assert_eq!((w.start, w.end), (3, 6));
        assert_eq!((w.hidden_before, w.hidden_after), (3, 3));
        let top = window(0, 9, 3);
        assert_eq!((top.start, top.end), (0, 3));
        let bottom = window(8, 9, 3);
        assert_eq!((bottom.start, bottom.end), (6, 9));
        assert!(bottom.scrolling());
    }

    #[test]
    fn visible_count_reserves_marker_space() {
        assert_eq!(visible_count(100, 10, 5, 2), 5); // all fit
        assert_eq!(visible_count(35, 10, 5, 2), 3);
        assert_eq!(visible_count(5, 10, 5, 2), 1); // at least one
    }

    #[test]
    fn footprints() {
        let grid = vec![vec!["ab".to_string(), "a-much-longer-cell-name-here".to_string()]];
        assert_eq!(cell_footprint(&grid), GRID_MAX_TEXT_WIDTH + 4);
        assert_eq!(cell_footprint(&[vec!["abc".to_string()]]), 7);

        assert_eq!(fit_footprint(29, 100, 3), 29); // plenty of room
        assert_eq!(fit_footprint(29, 30, 3), 14); // (30-2)/2
        assert_eq!(fit_footprint(29, 10, 3), MIN_CELL_FOOTPRINT); // floor
    }

    #[test]
    fn layout_hides_header_then_footer() {
        let cfg = Config { x: 3, y: 3, ..Default::default() };
        let all = calculate_layout(100, 50, &cfg);
        assert!(all.show_header && all.show_footer);
        let short = calculate_layout(100, 30, &cfg);
        assert!(!short.show_header && short.show_footer);
        let tiny = calculate_layout(100, 15, &cfg);
        assert!(!tiny.show_header && !tiny.show_footer);
    }
}
