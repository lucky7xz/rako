//! CLI dispatch and shared rendering helpers.
//! Mirrors drako's internal/cli package.

pub mod check;
pub mod explain;
pub mod ls;
pub mod open;
pub mod purge;
pub mod spec;

use std::io::Write;

use unicode_width::UnicodeWidthStr;

pub const APP_NAME: &str = "lucky7xz/rako";

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Dispatch CLI arguments. None means proceed to the TUI; otherwise the
/// process exit code.
pub fn handle_cli(args: &[String]) -> Option<i32> {
    let command = args.get(1)?;
    Some(match command.as_str() {
        "ls" | "list" => ls::handle(args),
        "summon" | "--summon" => crate::summon::handle(args),
        "purge" | "--purge" => purge::handle(args),
        "spec" | "--spec" => spec::handle_spec(args),
        "stash" | "--stash" => spec::handle_stash(args),
        "strip" | "--strip" => spec::handle_strip(args),
        "restore-bootstrap" | "--restore-bootstrap" | "restore-core" | "--restore-core" => {
            handle_restore_bootstrap()
        }
        "explain" | "--explain" => explain::handle(args),
        "check" | "--check" => check::handle(args),
        "open" | "--open" => open::handle(args),
        "version" | "--version" | "-v" => {
            println!("{APP_NAME} {}", version());
            0
        }
        "help" | "--help" | "-h" => {
            print_usage();
            0
        }
        other => {
            println!("Unknown command or argument: '{other}'\n");
            print_usage();
            1
        }
    })
}

pub fn print_usage() {
    println!("{APP_NAME} {}", version());
    println!("Usage: rako <command> [arguments]\n");
    let mut out = std::io::stdout();
    table(
        &mut out,
        &["Command", "Description"],
        &[
            vec!["ls".into(), "List equipped decks and their cell addresses".into()],
            vec!["explain [profile:]<addr>".into(), "Show one cell's command, description, flags".into()],
            vec!["check [path ...]".into(), "Validate profile files for authoring errors".into()],
            vec!["summon <url>".into(), "Summon profile(s) from a URL".into()],
            vec!["spec list".into(), "Show available specs".into()],
            vec!["spec <name>".into(), "Equip a spec's profiles; stash the rest".into()],
            vec!["stash <name>".into(), "Stash a spec's profiles to the inventory".into()],
            vec!["strip".into(), "Move all equipped profiles to the inventory".into()],
            vec!["restore-bootstrap".into(), "Restore any missing bootstrap files".into()],
            vec!["purge <name>".into(), "Remove profiles or config (try 'purge -i')".into()],
            vec!["version".into(), "Show version information".into()],
            vec!["help".into(), "Show this help message".into()],
            vec!["open <path/url>".into(), "Open a file, dir, or URL with the OS default".into()],
        ],
    );
}

/// Restore every embedded bootstrap file missing from the config dir,
/// without ever overwriting an existing file.
fn handle_restore_bootstrap() -> i32 {
    let config_dir = match crate::paths::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    match crate::config::bootstrap::restore_bootstrap(&config_dir) {
        Err(e) => {
            eprintln!("restore-bootstrap failed: {e}");
            1
        }
        Ok(restored) if restored.is_empty() => {
            println!("All bootstrap files present — nothing to restore.");
            0
        }
        Ok(restored) => {
            println!("✓ Restored {} file(s) to {}:", restored.len(), config_dir.display());
            for f in restored {
                println!("  {f}");
            }
            0
        }
    }
}

/// Prompt the user to confirm an action; only "y"/"yes" confirm.
pub fn confirm_action(prompt: &str) -> bool {
    print!("{prompt} [y/N]: ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Write headers and rows as a box-drawing grid. Columns are left-aligned
/// and sized to the widest cell, measured in terminal cells so emoji and
/// CJK content align. Rows shorter than the header are padded; extra cells
/// are ignored.
pub fn table(out: &mut dyn Write, headers: &[&str], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.width()).collect();
    for r in rows {
        for (i, w) in widths.iter_mut().enumerate() {
            if let Some(cell) = r.get(i) {
                *w = (*w).max(cell.as_str().width());
            }
        }
    }

    let bar = |out: &mut dyn Write, left: &str, mid: &str, right: &str| {
        let mut b = String::from(left);
        for (i, w) in widths.iter().enumerate() {
            if i > 0 {
                b.push_str(mid);
            }
            b.push_str(&"─".repeat(w + 2));
        }
        b.push_str(right);
        let _ = writeln!(out, "{b}");
    };
    let row = |out: &mut dyn Write, cells: &[String]| {
        let mut b = String::from("│");
        for (i, w) in widths.iter().enumerate() {
            let cell = cells.get(i).map(String::as_str).unwrap_or("");
            let pad = w.saturating_sub(cell.width());
            b.push_str(&format!(" {cell}{} │", " ".repeat(pad)));
        }
        let _ = writeln!(out, "{b}");
    };

    bar(out, "┌", "┬", "┐");
    row(out, &headers.iter().map(|h| h.to_string()).collect::<Vec<_>>());
    bar(out, "├", "┼", "┤");
    for r in rows {
        row(out, r);
    }
    bar(out, "└", "┴", "┘");
}

/// Truncate to `width` terminal cells, appending `tail` when truncated
/// (tail width counts against the budget).
pub fn truncate_width(s: &str, width: usize, tail: &str) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let budget = width.saturating_sub(tail.width());
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > budget {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push_str(tail);
    out
}

/// Truncate a description to a single readable line measured in terminal
/// cells.
pub fn one_line(s: &str, width: usize) -> String {
    let s = s.trim();
    let s = s.split('\n').next().unwrap_or("");
    truncate_width(s, width, "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_drako_box_drawing() {
        let mut buf = Vec::new();
        table(
            &mut buf,
            &["A", "Bee"],
            &[vec!["1".into(), "x".into()], vec!["22".into(), "🎴".into()]],
        );
        let got = String::from_utf8(buf).unwrap();
        let want = "\
┌────┬─────┐
│ A  │ Bee │
├────┼─────┤
│ 1  │ x   │
│ 22 │ 🎴  │
└────┴─────┘
";
        assert_eq!(got, want);
    }

    #[test]
    fn truncation_is_width_aware() {
        assert_eq!(one_line("short", 10), "short");
        assert_eq!(one_line("multi\nline", 10), "multi");
        assert_eq!(one_line("abcdefghij", 5), "abcd…");
        assert_eq!(one_line("🎴🎴🎴", 5), "🎴🎴…"); // emoji are 2 cells
    }
}
