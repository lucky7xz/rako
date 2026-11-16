use std::collections::{HashMap, HashSet};

use super::lint::{Finding, errorf, warnf};
use super::{Command, File};
use crate::text::quote;

/// Translates a column letter ('a'-'y') to its zero-based index. 'z' means
/// "last column" and comes back as None, resolved against the grid width by
/// the caller.
fn letter_to_column(s: &str) -> Result<Option<usize>, String> {
    if s.len() != 1 {
        return Err("column must be a single letter".to_string());
    }
    match s.as_bytes()[0].to_ascii_lowercase() {
        b'z' => Ok(None),
        c @ b'a'..=b'y' => Ok(Some((c - b'a') as usize)),
        _ => Err("column must be a letter from 'a' to 'y', or 'z' for the last column".to_string()),
    }
}

impl Command {
    /// The cell's address for rako ls, explain and run: column and row as the
    /// deck writes them, e.g. "A0".
    pub fn address(&self) -> String {
        format!("{}{}", self.col.to_uppercase(), self.row)
    }

    /// Addresses item n (1-based) of the cell's dropdown, e.g. "C2.6".
    pub fn item_address(&self, n: usize) -> String {
        format!("{}.{n}", self.address())
    }
}

/// The index of the command at addr, ignoring case. Like build_grid, the last
/// command placed at an address is the one that counts.
pub fn find_cell(cmds: &[Command], addr: &str) -> Option<usize> {
    cmds.iter().rposition(|c| c.address().to_lowercase() == addr.to_lowercase())
}

/// The index of the command the grid shows on the square of command i instead
/// of it, or None when command i is visible.
pub fn covered_by(p: &File, i: usize) -> Option<usize> {
    let square = place(p.commands.get(i)?, p.x, p.y).ok()?;
    (i + 1..p.commands.len()).rev().find(|&j| place(&p.commands[j], p.x, p.y).ok() == Some(square))
}

/// Says which square (row, column) of a grid of x columns and y rows a
/// command stands on, or why it stands on none. A row of -1 or column 'z'
/// means "last". This is the one place that decides it: the grid, the cursor,
/// rako check and rako run all ask here.
fn place(cmd: &Command, x: i64, y: i64) -> Result<(usize, usize), String> {
    if cmd.col.is_empty() {
        return Err("has no col".to_string());
    }
    let col = letter_to_column(&cmd.col).map_err(|e| format!("has invalid col {}: {e}", quote(&cmd.col)))?;
    if cmd.row < -1 {
        return Err(format!("has invalid row {} (rows start at 0; -1 is the last)", cmd.row));
    }
    let row = if cmd.row == -1 { y - 1 } else { cmd.row };
    let col = col.map_or(x - 1, |c| c as i64);
    if col >= x || col < 0 {
        return Err(format!("sits in column {} but the grid is only {x} wide (x = {x})", quote(&cmd.col)));
    }
    if row >= y || row < 0 {
        return Err(format!("sits in row {} but the grid is only {y} tall (y = {y})", cmd.row));
    }
    Ok((row as usize, col as usize))
}

/// Reports why c stands on no square of p's grid.
pub fn placed(p: &File, c: &Command) -> Result<(), String> {
    place(c, p.x, p.y).map(|_| ())
}

/// The index of the command the grid shows on the square at row and col (both
/// from 0), or None when the square is empty. The last command placed on a
/// square is the one that counts.
pub fn shown_at(cmds: &[Command], x: i64, y: i64, row: usize, col: usize) -> Option<usize> {
    cmds.iter().rposition(|c| place(c, x, y).ok() == Some((row, col)))
}

/// Places command names into a y-by-x grid of cells. A command that stands on
/// no square is left out; flaws names it.
pub fn build_grid(x: i64, y: i64, cmds: &[Command]) -> Vec<Vec<String>> {
    let mut grid = vec![vec![String::new(); x.max(0) as usize]; y.max(0) as usize];
    for cmd in cmds {
        if let Ok((row, col)) = place(cmd, x, y) {
            grid[row][col] = cmd.name.clone();
        }
    }
    grid
}

/// Lists what is wrong with a deck that still loads: cells and folder items
/// without a name, cells that stand on no square, cells sharing a square, and
/// names used twice. The loader keeps such a deck and passes these on; rako
/// check prints the same list.
pub fn flaws(p: &File) -> Vec<Finding> {
    let mut fs = Vec::new();
    let label = |i: usize| {
        let name = p.commands[i].name.trim();
        if name.is_empty() { format!("command #{}", i + 1) } else { format!("command {}", quote(name)) }
    };

    for (i, c) in p.commands.iter().enumerate() {
        if c.name.trim().is_empty() {
            fs.push(errorf(format!("{} has no name — it draws empty", label(i))));
        }
        for (j, item) in c.items.iter().enumerate() {
            if item.name.trim().is_empty() {
                fs.push(errorf(format!("{}, item #{} has no name — it draws empty", label(i), j + 1)));
            }
        }
    }

    let mut seen_names = HashSet::new();
    for c in &p.commands {
        let name = c.name.trim();
        if !name.is_empty() && seen_names.contains(name) {
            fs.push(warnf(format!(
                "duplicate command name {} — the cells look the same on the grid and in the history",
                quote(name)
            )));
        }
        seen_names.insert(name);
    }

    if p.x < 1 || p.y < 1 {
        return fs; // no grid to stand on; the loader has refused the deck for it
    }
    let mut first: HashMap<(usize, usize), usize> = HashMap::new(); // square -> first command on it
    for (i, c) in p.commands.iter().enumerate() {
        match place(c, p.x, p.y) {
            Err(e) => fs.push(errorf(format!("{} {e} — it is not on the grid and cannot be run", label(i)))),
            Ok((row, col)) => match first.get(&(row, col)) {
                Some(&j) => fs.push(errorf(format!(
                    "{} and {} share cell {}{row} — only the last one placed is visible",
                    label(i),
                    label(j),
                    (b'A' + col as u8) as char
                ))),
                None => {
                    first.insert((row, col), i);
                }
            },
        }
    }
    fs
}

/// Splits "[profile:]COLROW[.ITEM]" into its parts. The profile qualifier may
/// be empty (active profile); the address is normalized to upper case; item
/// is 1-based, 0 when absent.
pub fn parse_address(reference: &str) -> Result<(String, String, usize), String> {
    let bad = || format!("bad cell address {} (expected e.g. A0, work:B2, A1.2)", quote(reference));

    let (name, rest) = reference.split_once(':').unwrap_or(("", reference));
    let (cell, item) = match rest.split_once('.') {
        None => (rest, 0),
        Some((cell, item_part)) => {
            // Digits only, no leading zero: "A1.2.3", "A1.2x" and "A1.02" are refused.
            let item: usize = item_part.parse().map_err(|_| bad())?;
            if item < 1 || item.to_string() != item_part {
                return Err(bad());
            }
            (cell, item)
        }
    };

    let bytes = cell.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() {
        return Err(bad());
    }
    // row = -1 (last row) is addressed as written, e.g. A-1.
    let row_start = if bytes[1] == b'-' { 2 } else { 1 };
    if row_start == bytes.len() || !bytes[row_start..].iter().all(u8::is_ascii_digit) {
        return Err(bad());
    }
    Ok((name.to_string(), cell.to_uppercase(), item))
}

#[cfg(test)]
mod tests {
    use super::super::{CommandItem, Level, lint};
    use super::*;

    fn cell(name: &str, col: &str, row: i64) -> Command {
        Command { name: name.into(), command: "true".into(), col: col.into(), row, ..Command::default() }
    }

    // The one rule for where a cell stands, including "-1 / 'z' means last"
    // and every way of standing nowhere.
    #[test]
    fn place_rule() {
        let (x, y) = (3, 4); // columns a,b,c ; rows 0..3
        for (name, col, row, want) in [
            ("plain letter+row", "a", 0, Ok((0, 0))),
            ("last letter", "c", 2, Ok((2, 2))),
            ("'z' resolves to last column", "z", 1, Ok((1, 2))),
            ("row -1 resolves to last row", "a", -1, Ok((3, 0))),
            ("unparseable column", "9", 0, Err("invalid col")),
            ("no column", "", 0, Err("no col")),
            ("row below -1", "a", -2, Err("invalid row -2")),
            ("column past the grid", "d", 0, Err("only 3 wide")),
            ("row past the grid", "a", 4, Err("only 4 tall")),
        ] {
            let got = place(&cell("c", col, row), x, y);
            match want {
                Ok(square) => assert_eq!(got, Ok(square), "{name}"),
                Err(part) => assert!(got.as_ref().is_err_and(|e| e.contains(part)), "{name}: {got:?}"),
            }
        }
    }

    // The grid leaves out a cell that stands nowhere, and never panics on it.
    #[test]
    fn build_grid_skips_unplaced_cells() {
        let cmds = [cell("good", "a", 0), cell("bad", "!", 0), cell("far", "a", 7), cell("deep", "b", -2)];
        assert_eq!(build_grid(2, 1, &cmds), vec![vec!["good".to_string(), String::new()]]);
    }

    // flaws is the list the loader carries and rako check prints: one home.
    #[test]
    fn flaws_lists_what_still_loads() {
        let p = File {
            x: 2,
            y: 2,
            commands: vec![
                cell("same", "a", 0),
                cell("same", "b", 0),
                cell("under", "a", 1),
                cell("over", "a", 1),
                cell("far", "d", 5),
            ],
            ..File::default()
        };
        let fs = flaws(&p);
        let want = [
            (Level::Warning, "duplicate command name \"same\""),
            (Level::Error, "command \"over\" and command \"under\" share cell A1"),
            (Level::Error, "command \"far\" sits in column \"d\""),
        ];
        assert_eq!(fs.len(), want.len(), "{fs:?}");
        for (f, (level, part)) in fs.iter().zip(want) {
            assert!(f.level == level && f.msg.contains(part), "want {level} holding {part}, got {f:?}");
        }
        let clean = File { x: 1, y: 1, commands: p.commands[..1].to_vec(), ..File::default() };
        assert!(flaws(&clean).is_empty());
    }

    #[test]
    fn cell_addresses() {
        let c = cell("x", "c", 2);
        assert_eq!(c.address(), "C2");
        assert_eq!(c.item_address(6), "C2.6");

        let cmds = [cell("shadowed", "a", 0), cell("last", "A", 0), cell("other", "b", 1)];
        assert_eq!(find_cell(&cmds, "a0"), Some(1), "the last claimant, as on the grid");
        assert_eq!(find_cell(&cmds, "B1"), Some(2));
        assert_eq!(find_cell(&cmds, "C9"), None);
    }

    #[test]
    fn covered_by_names_the_cell_on_top() {
        let p = File {
            x: 2,
            y: 1,
            commands: vec![cell("under", "b", 0), cell("a", "a", 0), cell("over", "z", 0), cell("off", "d", 4)],
            ..File::default()
        };
        assert_eq!(covered_by(&p, 0), Some(2));
        assert_eq!(covered_by(&p, 1), None);
        assert_eq!(covered_by(&p, 2), None);
        assert_eq!(covered_by(&p, 3), None);
    }

    #[test]
    fn parse_address_forms() {
        for (reference, want) in [
            ("A0", Some(("", "A0", 0))),
            ("b12", Some(("", "B12", 0))),
            ("work:A1.2", Some(("work", "A1", 2))),
            (":A0", Some(("", "A0", 0))),
            ("Work:B2", Some(("Work", "B2", 0))),
            ("a1.10", Some(("", "A1", 10))),
            ("a-1", Some(("", "A-1", 0))),
            ("work:C-1.2", Some(("work", "C-1", 2))),
            ("A", None),
            ("1A", None),
            ("A1.0", None),
            ("A1.2.3", None),
            ("work:", None),
            ("", None),
            ("AA1", None),
            ("A1.x", None),
            ("A-", None),
            ("A--1", None),
            ("A1.+2", None),
        ] {
            let got = parse_address(reference).ok();
            let want = want.map(|(n, a, i)| (n.to_string(), a.to_string(), i));
            assert_eq!(got, want, "parse_address({reference:?})");
        }
    }

    // The grid shows the last command placed on a square; shown_at names it.
    #[test]
    fn shown_at_names_the_last_placed() {
        // z: the last column, the same square as b
        let cmds = [cell("a", "a", 0), cell("under", "b", 0), cell("over", "z", 0), cell("outside", "d", 5)];
        for (row, col, want) in [(0, 0, Some(0)), (0, 1, Some(2)), (1, 0, None), (5, 3, None)] {
            assert_eq!(shown_at(&cmds, 2, 2, row, col), want, "row {row}, col {col}");
        }
    }

    // Everything a user can run has a name: a cell or a folder item without
    // one is a flaw, an error, and the deck still loads.
    #[test]
    fn flaws_nameless() {
        let p = File {
            x: 2,
            y: 1,
            commands: vec![
                cell("  ", "a", 0),
                Command {
                    name: "folder".into(),
                    col: "b".into(),
                    items: vec![
                        CommandItem { name: "ok".into(), command: "b".into(), ..CommandItem::default() },
                        CommandItem { command: "c".into(), ..CommandItem::default() },
                    ],
                    ..Command::default()
                },
            ],
            ..File::default()
        };
        let fs = flaws(&p);
        let want = ["command #1 has no name", "command \"folder\", item #2 has no name"];
        assert_eq!(fs.len(), want.len(), "{fs:?}");
        for (f, part) in fs.iter().zip(want) {
            assert!(f.level == Level::Error && f.msg.contains(part), "{f:?}");
        }
    }

    // rako check says it once, as the loader does.
    #[test]
    fn lint_nameless_once() {
        let src = b"x = 1\ny = 1\n[[commands]]\nname = \"\"\ncommand = \"a\"\ncol = \"a\"\nrow = 0\n";
        let hits: Vec<Finding> = lint(src).into_iter().filter(|f| f.msg.contains("has no name")).collect();
        assert!(hits.len() == 1 && hits[0].level == Level::Error, "{hits:?}");
    }
}
