//! rako explain zooms into one grid cell: the CLI twin of the TUI's 'e'
//! popup. Addresses use the same scheme rako ls prints (A0, work:B2,
//! work:A1.2 for dropdown items), so the two commands can never disagree.

use super::ls::{LS_DESCRIPTION_WIDTH, one_line};
use super::table::safe_text;
use super::{load_config, quiet_logs};
use crate::equip::normalize_name;
use crate::lair::{ConfigBundle, ProfileInfo};
use crate::profile::{self, Command, CommandItem};
use crate::text::quote;

/// Processes 'rako explain [profile:]<addr> ...'. Returns the process exit
/// code: 0 when every address resolved, 1 otherwise (grep-style partial
/// success: hits print, misses go to stderr).
pub(super) fn handle_explain_command(args: &[String]) -> i32 {
    let refs = &args[2..];
    if refs.is_empty() {
        eprint!(
            "Usage: rako explain [profile:]<addr> ...\nExamples: rako explain A0 | rako explain work:B2 | rako explain A1.2\n"
        );
        return 1;
    }
    quiet_logs();
    let bundle = match load_config() {
        Ok(bundle) => bundle,
        Err(e) => {
            eprintln!("rako: {e}");
            return 1;
        }
    };

    let (mut code, mut printed) = (0, false);
    for reference in refs {
        match explain_cell(&bundle, reference) {
            Err(e) => {
                eprintln!("rako explain: {e}");
                code = 1;
            }
            Ok(block) => {
                if printed {
                    println!();
                }
                print!("{block}");
                printed = true;
            }
        }
    }
    code
}

/// What a [profile:]<addr>[.item] reference points at.
pub(super) struct CellTarget<'a> {
    pub p: &'a ProfileInfo,
    pub cmd: &'a Command,
    /// None unless the reference names an item.
    pub item: Option<&'a CommandItem>,
    /// The cell's address, or the item's.
    pub addr: String,
    /// A danger folder covers its items.
    pub danger: bool,
}

impl CellTarget<'_> {
    pub fn name(&self) -> &str {
        self.item.map_or(&self.cmd.name, |i| &i.name)
    }

    pub fn command(&self) -> &str {
        self.item.map_or(&self.cmd.command, |i| &i.command)
    }
}

/// Resolves a reference against the equipped profiles; explain and run both
/// go through it so they agree on what an address means.
pub(super) fn lookup_cell<'a>(bundle: &'a ConfigBundle, reference: &str) -> Result<CellTarget<'a>, String> {
    let (profile_name, addr, item_idx) = profile::parse_address(reference)?;
    let p = pick_profile(bundle, &profile_name)?;
    let cmds = &p.profile.commands;
    let at = profile::find_cell(cmds, &addr).ok_or(format!("no cell {addr} in profile {}", p.name))?;
    let cmd = &cmds[at];
    profile::placed(&p.profile, cmd).map_err(|e| format!("{addr} ({}) {e}; it is not on the grid", cmd.name))?;
    if let Some(over) = profile::covered_by(&p.profile, at).map(|j| &cmds[j]) {
        return Err(format!("{addr} ({}) is hidden on the grid behind {} ({})", cmd.name, over.address(), over.name));
    }

    let mut t = CellTarget { p, cmd, item: None, addr, danger: cmd.danger };
    if item_idx > 0 {
        let item = cmd
            .items
            .get(item_idx - 1)
            .ok_or(format!("no item {item_idx} in cell {} ({} items)", t.addr, cmd.items.len()))?;
        t.item = Some(item);
        t.addr = cmd.item_address(item_idx);
        t.danger = t.danger || item.danger;
    }
    Ok(t)
}

/// Resolves one [profile:]address reference against the equipped profiles
/// and writes its key-value block.
fn explain_cell(bundle: &ConfigBundle, reference: &str) -> Result<String, String> {
    let t = lookup_cell(bundle, reference)?;
    let mut out = String::new();
    let mut kv = |key: &str, value: &str| out.push_str(&format!("{:<12} {}\n", format!("{key}:"), safe_text(value)));

    kv("profile", &t.p.name);
    kv("cell", &t.addr);
    kv("name", t.name());

    if let Some(item) = t.item {
        kv("command", command_or_none(&item.command));
        if !item.description.is_empty() {
            kv("description", &item.description);
        }
        kv("auto_close", auto_close_value(item.auto_close_execution));
        if t.danger {
            kv("danger", "true");
        }
        return Ok(out);
    }

    let cmd = t.cmd;
    // A pure folder (items, no own command) has nothing to run directly.
    let runnable = !cmd.command.is_empty() || cmd.items.is_empty();
    if runnable {
        kv("command", command_or_none(&cmd.command));
    }
    if !cmd.description.is_empty() {
        kv("description", &cmd.description);
    }
    if runnable {
        kv("auto_close", auto_close_value(cmd.auto_close_execution));
    }
    if t.danger {
        kv("danger", "true");
    }
    if !cmd.items.is_empty() {
        out.push_str("items:\n");
        for (k, item) in cmd.items.iter().enumerate() {
            let mut line =
                format!("  {:<w$} {}", cmd.item_address(k + 1), safe_text(&item.name), w = t.addr.len() + 4);
            if !item.command.is_empty() {
                // Summary line only: `explain A1.2` shows the full command.
                line.push_str(&format!(" — {}", one_line(&safe_text(&item.command), LS_DESCRIPTION_WIDTH)));
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    Ok(out)
}

/// Selects the active profile ("" qualifier) or matches an equipped one by
/// normalized name: the same normalization the loader uses.
fn pick_profile<'a>(bundle: &'a ConfigBundle, name: &str) -> Result<&'a ProfileInfo, String> {
    if bundle.profiles.is_empty() {
        return Err("no equipped profiles".to_string());
    }
    if name.is_empty() {
        return Ok(bundle.profiles.get(bundle.active_index).unwrap_or(&bundle.profiles[0]));
    }
    let target = normalize_name(name);
    bundle.profiles.iter().find(|p| normalize_name(&p.name) == target).ok_or_else(|| {
        let names: Vec<&str> = bundle.profiles.iter().map(|p| p.name.as_str()).collect();
        format!("no equipped profile {} (equipped: {})", quote(name), names.join(", "))
    })
}

fn command_or_none(s: &str) -> &str {
    if s.is_empty() { "(none for this platform)" } else { s }
}

fn auto_close_value(flag: Option<bool>) -> &'static str {
    match flag {
        None => "true (default)",
        Some(true) => "true",
        Some(false) => "false",
    }
}

#[cfg(test)]
mod tests {
    use super::super::ls::tests::{bundle, cell, info};
    use super::*;

    #[test]
    fn explains_a_cell() {
        let b = bundle();
        assert_eq!(
            explain_cell(&b, "a0").unwrap(),
            "profile:     core\ncell:        A0\nname:        Hello\ncommand:     echo hi\ndescription: says hi\nsecond line\nauto_close:  true (default)\n"
        );
    }

    #[test]
    fn explains_a_folder_and_its_items() {
        let b = bundle();
        assert_eq!(
            explain_cell(&b, "work:B0").unwrap(),
            "profile:     work\ncell:        B0\nname:        Folder\ndescription: holds two\nitems:\n  B0.1   first — echo 1\n  B0.2   second\n"
        );
        assert_eq!(
            explain_cell(&b, "Work.profile.toml:b0.2").unwrap(),
            "profile:     work\ncell:        B0.2\nname:        second\ncommand:     (none for this platform)\nauto_close:  true (default)\n"
        );
    }

    #[test]
    fn says_why_an_address_does_not_resolve() {
        let mut b = bundle();
        b.profiles.push(info("odd", 1, 1, vec![cell("under", "x", "a", 0), cell("over", "x", "z", 0), cell("far", "x", "c", 3)]));
        for (reference, want) in [
            ("zz", "bad cell address \"zz\""),
            ("C9", "no cell C9 in profile core"),
            ("ghost:A0", "no equipped profile \"ghost\" (equipped: core, work, odd)"),
            ("work:B0.3", "no item 3 in cell B0 (2 items)"),
            ("odd:A0", "A0 (under) is hidden on the grid behind Z0 (over)"),
            ("odd:C3", "C3 (far) sits in column \"c\" but the grid is only 1 wide (x = 1); it is not on the grid"),
        ] {
            let err = explain_cell(&b, reference).unwrap_err();
            assert!(err.contains(want), "{reference}: {err}");
        }
        assert_eq!(explain_cell(&ConfigBundle::default(), "A0").unwrap_err(), "no equipped profiles");
    }

    #[test]
    fn danger_is_shown_and_a_folder_covers_its_items() {
        let mut b = bundle();
        b.profiles[1].profile.commands[0].danger = true;
        b.profiles[0].profile.commands[1].auto_close_execution = Some(false);
        assert!(explain_cell(&b, "work:B0").unwrap().contains("danger:      true\n"));
        assert!(explain_cell(&b, "work:B0.1").unwrap().contains("danger:      true\n"));
        assert!(explain_cell(&b, "A0").unwrap().contains("auto_close:  false\n"));
        assert!(!explain_cell(&b, "A0").unwrap().contains("danger"));
    }

    // Text from a deck cannot drive the terminal through explain.
    #[test]
    fn output_is_safe() {
        let mut b = bundle();
        b.profiles[0].profile.commands[1].command = "echo \x1b[2J".into();
        assert!(explain_cell(&b, "A0").unwrap().contains("command:     echo \\x1b[2J\n"));
    }
}
