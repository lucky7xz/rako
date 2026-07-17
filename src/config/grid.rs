//! Grid addressing: column letters, cell resolution, grid building.
//! Mirrors drako's internal/config/grid.go.

use super::types::{Command, Config};

/// Translate a column letter ('a'-'y') to its zero-based index.
/// 'z' means "last column" and maps to -1, resolved by the caller.
pub fn letter_to_column(s: &str) -> Result<i64, String> {
    let lower = s.to_lowercase();
    let bytes = lower.as_bytes();
    if bytes.len() != 1 {
        return Err("column must be a single letter".into());
    }
    match bytes[0] {
        b'z' => Ok(-1),
        c @ b'a'..=b'y' => Ok(i64::from(c - b'a')),
        _ => Err("column must be a letter from 'a' to 'y', or 'z' for the last column".into()),
    }
}

/// Resolve a command's grid position against the grid dimensions.
/// Row/col of -1 mean "last" and resolve to y-1 / x-1 here.
pub fn resolve_cell(cmd: &Command, cfg: &Config) -> Result<(i64, i64), String> {
    let mut col = letter_to_column(&cmd.col)?;
    let mut row = cmd.row;
    if row == -1 {
        row = cfg.y - 1;
    }
    if col == -1 {
        col = cfg.x - 1;
    }
    Ok((row, col))
}

/// Check that every command's resolved cell fits the grid.
pub fn validate_config(cfg: &Config) -> Result<(), String> {
    for cmd in &cfg.commands {
        let (row, col) = resolve_cell(cmd, cfg)
            .map_err(|e| format!("command {:?} has invalid column {:?}: {e}", cmd.name, cmd.col))?;
        if row >= cfg.y {
            return Err(format!("command {:?} needs y >= {} (have {})", cmd.name, row + 1, cfg.y));
        }
        if col >= cfg.x {
            return Err(format!("command {:?} needs x >= {} (have {})", cmd.name, col + 1, cfg.x));
        }
    }
    Ok(())
}

/// Place command names into a y-by-x grid of cells. Out-of-bounds or
/// unaddressable commands are skipped, never fatal.
pub fn build_grid(cfg: &Config) -> Vec<Vec<String>> {
    let (x, y) = (cfg.x.max(0) as usize, cfg.y.max(0) as usize);
    let mut grid = vec![vec![String::new(); x]; y];
    for cmd in &cfg.commands {
        let Ok((row, col)) = resolve_cell(cmd, cfg) else {
            continue; // reported at load time; rendering must never fail
        };
        if row >= 0 && row < cfg.y && col >= 0 && col < cfg.x {
            grid[row as usize][col as usize] = cmd.name.clone();
        }
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(name: &str, row: i64, col: &str) -> Command {
        Command {
            name: name.into(),
            row,
            col: col.into(),
            ..Default::default()
        }
    }

    fn cfg(x: i64, y: i64, commands: Vec<Command>) -> Config {
        Config {
            x,
            y,
            commands,
            ..Default::default()
        }
    }

    #[test]
    fn letter_a_is_zero_and_y_is_24() {
        assert_eq!(letter_to_column("a").unwrap(), 0);
        assert_eq!(letter_to_column("y").unwrap(), 24);
        assert_eq!(letter_to_column("B").unwrap(), 1); // case-insensitive
    }

    #[test]
    fn letter_z_means_last_column() {
        assert_eq!(letter_to_column("z").unwrap(), -1);
    }

    #[test]
    fn letter_rejects_invalid() {
        assert!(letter_to_column("").is_err());
        assert!(letter_to_column("ab").is_err());
        assert!(letter_to_column("1").is_err());
        assert!(letter_to_column("!").is_err());
    }

    #[test]
    fn resolve_cell_maps_last_row_and_col() {
        let c = cfg(3, 4, vec![]);
        let (row, col) = resolve_cell(&cmd("x", -1, "z"), &c).unwrap();
        assert_eq!((row, col), (3, 2));
    }

    #[test]
    fn validate_rejects_out_of_bounds() {
        let c = cfg(2, 2, vec![cmd("far", 5, "a")]);
        let err = validate_config(&c).unwrap_err();
        assert!(err.contains("far"), "error should name the command: {err}");
        assert!(validate_config(&cfg(2, 2, vec![cmd("ok", 1, "b")])).is_ok());
    }

    #[test]
    fn build_grid_places_and_skips() {
        let c = cfg(
            2,
            2,
            vec![cmd("tl", 0, "a"), cmd("br", -1, "z"), cmd("bad", 9, "a"), cmd("nocol", 0, "")],
        );
        let grid = build_grid(&c);
        assert_eq!(grid.len(), 2);
        assert_eq!(grid[0], vec!["tl".to_string(), String::new()]);
        assert_eq!(grid[1], vec![String::new(), "br".to_string()]);
    }
}
