//! rako ls prints every equipped profile with its commands and their cell
//! addresses: the map a human or an AI works from before explaining or
//! running a cell. Inventory is quarantine and is never listed here.

use std::io::Write;

use super::table::{safe_text, table};
use super::{load_config, quiet_logs};
use crate::glyph::{truncate, width};
use crate::lair::ConfigBundle;
use crate::profile::Command;

/// Caps the description column even in wide terminals.
pub(super) const LS_DESCRIPTION_WIDTH: usize = 60;
/// The narrowest useful description column; below it the column is dropped
/// entirely rather than rendered as confetti.
const LS_MIN_DESCRIPTION: usize = 12;
/// Caps the name column so one long cell name can't starve the descriptions.
const LS_MAX_NAME_WIDTH: usize = 32;
/// Assumed when stdout is not a terminal (pipes, AI agents): stable output
/// regardless of the host window.
const LS_FALLBACK_WIDTH: usize = 80;

/// The terminal width to fit the listing into.
fn ls_width() -> usize {
    use std::io::IsTerminal;
    if std::io::stdout().is_terminal()
        && let Ok((w, _)) = crossterm::terminal::size()
        && w > 0
    {
        return w as usize;
    }
    LS_FALLBACK_WIDTH
}

/// Processes 'rako ls'. Returns the process exit code.
pub(super) fn handle_ls_command(args: &[String]) -> i32 {
    if args.len() > 2 {
        eprintln!("Usage: rako ls");
        return 1;
    }
    quiet_logs();
    match load_config() {
        Ok(bundle) => {
            render_ls(&mut std::io::stdout(), &bundle, ls_width());
            0
        }
        Err(e) => {
            eprintln!("rako: {e}");
            1
        }
    }
}

/// Sorts commands by column letter, then row.
fn deck_order(cmds: &[Command]) -> Vec<&Command> {
    let mut sorted: Vec<&Command> = cmds.iter().collect();
    sorted.sort_by(|a, b| a.col.to_lowercase().cmp(&b.col.to_lowercase()).then(a.row.cmp(&b.row)));
    sorted
}

/// Truncates a description to a single readable line, measured in terminal
/// cells so emoji-heavy text still fits its column.
pub(super) fn one_line(s: &str, max: usize) -> String {
    truncate(s.trim().lines().next().unwrap_or_default(), max, "…")
}

/// Writes the equipped-deck listing, fitted to width terminal cells: the
/// description column shrinks to the remaining space and is dropped entirely
/// when a useful width can't be met.
pub(super) fn render_ls(out: &mut dyn Write, bundle: &ConfigBundle, term_width: usize) {
    let mut text = String::new();
    if bundle.profiles.is_empty() {
        text.push_str("No equipped profiles.\n");
    }
    for (i, p) in bundle.profiles.iter().enumerate() {
        let marker = if i == bundle.active_index && !bundle.rescue { " (active)" } else { "" };
        text.push_str(&format!("\n{}{marker} — {}x{}\n", safe_text(&p.name), p.profile.x, p.profile.y));

        let cmds = deck_order(&p.profile.commands);
        if cmds.is_empty() {
            text.push_str("  (no commands)\n");
            continue;
        }

        let mut raws: Vec<(String, String, String)> = Vec::new(); // address, name, description
        for c in cmds {
            raws.push((c.address(), safe_text(&c.name), safe_text(&c.description)));
            for (k, item) in c.items.iter().enumerate() {
                raws.push((c.item_address(k + 1), format!("  {}", safe_text(&item.name)), safe_text(&item.description)));
            }
        }

        // Fit: fixed ADDR column, capped NAME column, DESCRIPTION takes what
        // remains. Per column the table adds 3 chars of chrome, plus 1.
        let addr_w = raws.iter().map(|r| width(&r.0)).max().unwrap_or(0).max(4);
        let mut name_w = raws.iter().map(|r| width(&r.1)).max().unwrap_or(0).max(4).min(LS_MAX_NAME_WIDTH);
        let desc_w = LS_DESCRIPTION_WIDTH.min(term_width.saturating_sub(addr_w + name_w + 10));
        let with_desc = desc_w >= LS_MIN_DESCRIPTION;
        if !with_desc {
            // Two columns: give the name what the terminal has left.
            name_w = name_w.min(term_width.saturating_sub(addr_w + 7).max(8));
        }

        let rows: Vec<Vec<String>> = raws
            .into_iter()
            .map(|(addr, name, desc)| {
                // Names keep their leading indent (dropdown items), so
                // truncate without one_line's trim.
                let mut row = vec![addr, truncate(&name, name_w, "…")];
                if with_desc {
                    row.push(one_line(&desc, desc_w));
                }
                row
            })
            .collect();
        let headers: &[&str] = if with_desc { &["ADDR", "NAME", "DESCRIPTION"] } else { &["ADDR", "NAME"] };
        let mut drawn = Vec::new();
        table(&mut drawn, headers, &rows);
        text.push_str(&String::from_utf8_lossy(&drawn));
        for f in &p.flaws {
            text.push_str(&truncate(&format!("⚠ {}", safe_text(&f.msg)), term_width, "…"));
            text.push('\n');
        }
    }
    for b in &bundle.broken {
        let line = format!(
            "⚠️  {} is broken and hidden: {}",
            safe_text(&b.name),
            one_line(&safe_text(&b.err), LS_DESCRIPTION_WIDTH)
        );
        text.push_str(&format!("\n{}\n", truncate(&line, term_width, "…")));
    }
    let _ = out.write_all(text.as_bytes());
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::lair::{ProfileInfo, ProfileParseError};
    use crate::profile::{self, CommandItem};

    pub fn cell(name: &str, command: &str, col: &str, row: i64) -> Command {
        Command { name: name.into(), command: command.into(), col: col.into(), row, ..Command::default() }
    }

    pub fn item(name: &str, command: &str) -> CommandItem {
        CommandItem { name: name.into(), command: command.into(), ..CommandItem::default() }
    }

    pub fn info(name: &str, x: i64, y: i64, commands: Vec<Command>) -> ProfileInfo {
        let pf = profile::File { x, y, commands, ..Default::default() };
        ProfileInfo { name: name.into(), flaws: profile::flaws(&pf), profile: pf, ..ProfileInfo::default() }
    }

    /// Two decks: core (active) and work, which has a folder at B0.
    pub fn bundle() -> ConfigBundle {
        let mut b0 = cell("Folder", "", "b", 0);
        b0.description = "holds two".into();
        b0.items = vec![item("first", "echo 1"), item("second", "")];
        let mut a0 = cell("Hello", "echo hi", "a", 0);
        a0.description = "says hi\nsecond line".into();
        ConfigBundle {
            profiles: vec![info("core", 2, 2, vec![cell("Later", "true", "b", 1), a0]), info("work", 2, 1, vec![b0])],
            ..ConfigBundle::default()
        }
    }

    fn render(bundle: &ConfigBundle, w: usize) -> String {
        let mut out = Vec::new();
        render_ls(&mut out, bundle, w);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn lists_every_equipped_deck_in_deck_order() {
        let got = render(&bundle(), 80);
        assert!(got.contains("\ncore (active) — 2x2\n") && got.contains("\nwork — 2x1\n"), "{got}");
        let hello = got.find("│ A0").unwrap();
        let later = got.find("│ B1").unwrap();
        assert!(hello < later, "sorted by column, then row");
        assert!(got.contains("│ A0   │ Hello │ says hi     │"), "one line of the description:\n{got}");
        assert!(got.contains("│ B0.1 │   first  │") && got.contains("│ B0.2 │   second │"), "{got}");
    }

    #[test]
    fn narrow_terminals_drop_the_description() {
        let got = render(&bundle(), 20);
        assert!(!got.contains("DESCRIPTION") && got.contains("NAME"), "{got}");
        assert!(got.lines().all(|l| width(l) <= 20 || l.contains('—')), "{got}");
    }

    #[test]
    fn says_what_is_missing_broken_or_flawed() {
        assert_eq!(render(&ConfigBundle::default(), 80), "No equipped profiles.\n");

        let mut b = bundle();
        b.rescue = true;
        b.profiles.push(info("empty", 1, 1, vec![]));
        b.profiles.push(info("flawed", 1, 1, vec![cell("far", "x", "d", 4)]));
        b.broken.push(ProfileParseError { name: "bad\x1b[2J".into(), err: "x is missing\nmore".into(), ..Default::default() });
        let got = render(&b, 80);
        assert!(!got.contains("(active)"), "rescue has no active deck");
        assert!(got.contains("\nempty — 1x1\n  (no commands)\n"));
        assert!(got.contains("⚠ command \"far\" sits in column"), "{got}");
        assert!(got.contains("⚠️  bad\\x1b[2J is broken and hidden: x is missing\n"), "{got}");
        assert!(!got.contains('\x1b'));
    }
}
