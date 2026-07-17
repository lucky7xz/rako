//! rako ls: every equipped profile with its commands and cell addresses.
//! Inventory is quarantine and is never listed. Mirrors drako's cli/ls.go.

use std::io::Write;

use unicode_width::UnicodeWidthStr;

use crate::config::{Command, ConfigBundle};

use super::{one_line, table, truncate_width};

/// Caps the description column even in wide terminals.
const LS_DESCRIPTION_WIDTH: usize = 60;
/// The narrowest useful description column; below it the column is dropped.
const LS_MIN_DESCRIPTION: usize = 12;
/// Caps the name column so one long cell name can't starve descriptions.
const LS_MAX_NAME_WIDTH: usize = 32;
/// Assumed when stdout is not a terminal (pipes, AI agents).
const LS_FALLBACK_WIDTH: usize = 80;

pub fn handle(args: &[String]) -> i32 {
    if args.len() > 2 {
        eprintln!("Usage: rako ls");
        return 1;
    }
    let bundle = match crate::config::load::load_config(None) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rako: {e}");
            return 1;
        }
    };
    render_ls(&mut std::io::stdout(), &bundle, ls_width());
    0
}

fn ls_width() -> usize {
    match crossterm::terminal::size() {
        Ok((w, _)) if w > 0 => w as usize,
        _ => LS_FALLBACK_WIDTH,
    }
}

/// A command's grid coordinate, e.g. "A0".
pub fn cell_address(c: &Command) -> String {
    format!("{}{}", c.col.to_uppercase(), c.row)
}

/// Commands sorted by column letter, then row.
pub fn deck_order(cmds: &[Command]) -> Vec<Command> {
    let mut sorted = cmds.to_vec();
    sorted.sort_by(|a, b| {
        let (ca, cb) = (a.col.to_lowercase(), b.col.to_lowercase());
        ca.cmp(&cb).then(a.row.cmp(&b.row))
    });
    sorted
}

/// Write the equipped-deck listing fitted to `width` terminal cells: the
/// description column shrinks to the remaining space and is dropped when a
/// useful width can't be met.
pub fn render_ls(out: &mut dyn Write, bundle: &ConfigBundle, width: usize) {
    if bundle.profiles.is_empty() {
        let _ = writeln!(out, "No equipped profiles.");
    }

    for (i, p) in bundle.profiles.iter().enumerate() {
        let marker = if i == bundle.active_index { " (active)" } else { "" };
        let _ = writeln!(out, "\n{}{} — {}x{}", p.name, marker, p.profile.x, p.profile.y);

        let cmds = deck_order(&p.profile.commands);
        if cmds.is_empty() {
            let _ = writeln!(out, "  (no commands)");
            continue;
        }

        struct Raw {
            addr: String,
            name: String,
            desc: String,
        }
        let mut raws = Vec::new();
        for c in &cmds {
            let addr = cell_address(c);
            raws.push(Raw { addr: addr.clone(), name: c.name.clone(), desc: c.description.clone() });
            for (k, item) in c.items.iter().enumerate() {
                raws.push(Raw {
                    addr: format!("{addr}.{}", k + 1),
                    name: format!("  {}", item.name),
                    desc: item.description.clone(),
                });
            }
        }

        // Fit: fixed ADDR column, capped NAME column, DESCRIPTION takes what
        // remains. Per column the table adds 3 chars of chrome, plus 1.
        let mut addr_w = "ADDR".width();
        let mut name_w = "NAME".width();
        for r in &raws {
            addr_w = addr_w.max(r.addr.as_str().width());
            name_w = name_w.max(r.name.as_str().width());
        }
        name_w = name_w.min(LS_MAX_NAME_WIDTH);

        let desc_w = LS_DESCRIPTION_WIDTH.min((width as i64 - addr_w as i64 - name_w as i64 - 10).max(0) as usize);
        let with_desc = desc_w >= LS_MIN_DESCRIPTION;
        if !with_desc {
            // Two columns: give the name what the terminal has left.
            name_w = name_w.min(((width as i64 - addr_w as i64 - 7).max(8)) as usize);
        }

        let rows: Vec<Vec<String>> = raws
            .iter()
            .map(|r| {
                // Names keep their leading indent (dropdown items), so
                // truncate without one_line's trim.
                let mut row = vec![r.addr.clone(), truncate_width(&r.name, name_w, "…")];
                if with_desc {
                    row.push(one_line(&r.desc, desc_w));
                }
                row
            })
            .collect();
        let headers: &[&str] =
            if with_desc { &["ADDR", "NAME", "DESCRIPTION"] } else { &["ADDR", "NAME"] };
        table(out, headers, &rows);
    }

    for b in &bundle.broken {
        let line =
            format!("⚠️  {} is broken and hidden: {}", b.name, one_line(&b.err, LS_DESCRIPTION_WIDTH));
        let _ = writeln!(out, "\n{}", truncate_width(&line, width, "…"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ProfileFile, ProfileInfo};

    fn cmd(name: &str, row: i64, col: &str, desc: &str) -> Command {
        Command {
            name: name.into(),
            command: "x".into(),
            row,
            col: col.into(),
            description: desc.into(),
            ..Default::default()
        }
    }

    #[test]
    fn addresses_and_order() {
        assert_eq!(cell_address(&cmd("n", 0, "a", "")), "A0");
        assert_eq!(cell_address(&cmd("n", 2, "z", "")), "Z2");
        let out = deck_order(&[cmd("late", 1, "b", ""), cmd("first", 1, "a", ""), cmd("top", 0, "a", "")]);
        let names: Vec<&str> = out.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["top", "first", "late"]);
    }

    #[test]
    fn render_shows_profiles_items_and_broken() {
        let mut c = cmd("cell", 0, "a", "does things");
        c.items.push(crate::config::CommandItem {
            name: "sub".into(),
            command: "y".into(),
            description: "an item".into(),
            ..Default::default()
        });
        let bundle = ConfigBundle {
            base: Default::default(),
            config: Default::default(),
            profiles: vec![ProfileInfo {
                name: "demo".into(),
                path: String::new(),
                profile: ProfileFile { x: 1, y: 1, commands: vec![c], ..Default::default() },
            }],
            active_index: 0,
            config_dir: std::path::PathBuf::new(),
            locked_name: String::new(),
            broken: vec![crate::config::ProfileParseError {
                name: "bad".into(),
                path: String::new(),
                err: "boom".into(),
            }],
            dropped_profile: String::new(),
        };
        let mut buf = Vec::new();
        render_ls(&mut buf, &bundle, 80);
        let got = String::from_utf8(buf).unwrap();
        assert!(got.contains("demo (active) — 1x1"), "{got}");
        assert!(got.contains("│ A0   │ cell  │ does things │"), "{got}");
        assert!(got.contains("│ A0.1 │   sub │ an item     │"), "{got}");
        assert!(got.contains("⚠️  bad is broken and hidden: boom"), "{got}");
    }
}
