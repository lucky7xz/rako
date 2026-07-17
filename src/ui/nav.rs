//! Grid navigation helpers: populated-cell scanning, the Euclidean-nearest
//! cursor move, profile cycling, and the lock pump direction map.
//! Mirrors drako's core/grid_nav.go, core/profile_nav.go, core/lock.go and
//! ui/grid_update.go moveCursor.

/// The last column with any content in any row, or None.
pub fn find_last_populated_col(grid: &[Vec<String>]) -> Option<usize> {
    let mut last = None;
    for row in grid {
        for (c, val) in row.iter().enumerate() {
            if !val.is_empty() && last.is_none_or(|l| c > l) {
                last = Some(c);
            }
        }
    }
    last
}

/// The last row with content in the given column, or None.
pub fn find_last_populated_row(grid: &[Vec<String>], col: usize) -> Option<usize> {
    let mut last = None;
    for (r, row) in grid.iter().enumerate() {
        if row.get(col).is_some_and(|v| !v.is_empty()) {
            last = Some(r);
        }
    }
    last
}

/// The first row with content in the given column (0 as fallback).
pub fn find_first_populated_row(grid: &[Vec<String>], col: usize) -> usize {
    for (r, row) in grid.iter().enumerate() {
        if row.get(col).is_some_and(|v| !v.is_empty()) {
            return r;
        }
    }
    0
}

/// Move the cursor to the Euclidean-nearest non-empty cell in the requested
/// direction, skipping empty cells. No candidate leaves the cursor in place.
pub fn move_cursor(
    grid: &[Vec<String>],
    cursor_row: usize,
    cursor_col: usize,
    row_dir: i64,
    col_dir: i64,
) -> (usize, usize) {
    let mut best: Option<(usize, usize)> = None;
    let mut min_dist = f64::MAX;

    for (r, row) in grid.iter().enumerate() {
        for (c, val) in row.iter().enumerate() {
            if val.is_empty() || (r == cursor_row && c == cursor_col) {
                continue;
            }
            let row_diff = r as i64 - cursor_row as i64;
            let col_diff = c as i64 - cursor_col as i64;
            let correct_direction = (row_dir > 0 && row_diff > 0)
                || (row_dir < 0 && row_diff < 0)
                || (col_dir > 0 && col_diff > 0)
                || (col_dir < 0 && col_diff < 0);
            if !correct_direction {
                continue;
            }
            let dist = ((row_diff * row_diff + col_diff * col_diff) as f64).sqrt();
            if dist < min_dist {
                min_dist = dist;
                best = Some((r, c));
            }
        }
    }
    best.unwrap_or((cursor_row, cursor_col))
}

/// The next profile index with wrapping; direction is +1 or -1 (or any step).
pub fn next_profile_index(current: i64, direction: i64, total: i64) -> usize {
    if total <= 0 {
        return 0;
    }
    (current + direction).rem_euclid(total) as usize
}

/// The pump direction for a key: left/h/a -> -1, right/l/d -> +1, else 0.
pub fn pump_direction_for_key(key: &str) -> i64 {
    match key {
        "left" | "h" | "a" => -1,
        "right" | "l" | "d" => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect()
    }

    #[test]
    fn populated_scans() {
        let g = grid(&[&["a", "", ""], &["", "b", ""], &["c", "", ""]]);
        assert_eq!(find_last_populated_col(&g), Some(1));
        assert_eq!(find_last_populated_row(&g, 0), Some(2));
        assert_eq!(find_last_populated_row(&g, 2), None);
        assert_eq!(find_first_populated_row(&g, 1), 1);
        assert_eq!(find_first_populated_row(&g, 2), 0); // fallback
    }

    #[test]
    fn cursor_moves_to_nearest_in_direction() {
        // Layout:  a . b
        //          . . .
        //          c . d
        let g = grid(&[&["a", "", "b"], &["", "", ""], &["c", "", "d"]]);
        assert_eq!(move_cursor(&g, 0, 0, 0, 1), (0, 2)); // right from a -> b
        assert_eq!(move_cursor(&g, 0, 0, 1, 0), (2, 0)); // down from a -> c
        assert_eq!(move_cursor(&g, 2, 2, -1, 0), (0, 2)); // up from d -> b
        assert_eq!(move_cursor(&g, 0, 0, -1, 0), (0, 0)); // nothing above: stay
        // Nearest wins: from c moving right, d (dist 2) beats b (dist ~2.8).
        assert_eq!(move_cursor(&g, 2, 0, 0, 1), (2, 2));
    }

    #[test]
    fn profile_wrapping() {
        assert_eq!(next_profile_index(0, 1, 3), 1);
        assert_eq!(next_profile_index(2, 1, 3), 0);
        assert_eq!(next_profile_index(0, -1, 3), 2);
        assert_eq!(next_profile_index(0, 1, 0), 0);
    }

    #[test]
    fn pump_directions() {
        assert_eq!(pump_direction_for_key("left"), -1);
        assert_eq!(pump_direction_for_key("d"), 1);
        assert_eq!(pump_direction_for_key("x"), 0);
    }
}
