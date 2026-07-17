//! rako explain: zoom into one grid cell — the CLI twin of the TUI's 'e'
//! popup. Addresses use the exact scheme rako ls prints (A0, work:B2,
//! work:A1.2), so the two commands can never disagree.

use std::fmt::Write as _;

use crate::config::{Command, ConfigBundle, ProfileInfo};
use crate::profiles::normalize_name;

use super::ls::cell_address;
use super::one_line;

pub fn handle(args: &[String]) -> i32 {
    let refs = &args[2.min(args.len())..];
    if refs.is_empty() {
        eprint!(
            "Usage: rako explain [profile:]<addr> ...\n\
             Examples: rako explain A0 | rako explain work:B2 | rako explain A1.2\n"
        );
        return 1;
    }

    let bundle = match crate::config::load::load_config(None) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rako: {e}");
            return 1;
        }
    };

    let mut code = 0;
    let mut printed = false;
    for r in refs {
        match explain_cell(&bundle, r) {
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

/// Resolve one [profile:]address reference against the equipped profiles
/// and return its key-value block.
pub fn explain_cell(bundle: &ConfigBundle, r: &str) -> Result<String, String> {
    let (profile_name, addr, item_idx) = parse_cell_ref(r)?;
    let p = pick_profile(bundle, &profile_name)?;

    let cmd: &Command = p
        .profile
        .commands
        .iter()
        .find(|c| cell_address(c).eq_ignore_ascii_case(&addr))
        .ok_or_else(|| format!("no cell {addr} in profile {}", p.name))?;

    let mut out = String::new();
    let mut kv = |key: &str, value: &str| {
        let _ = writeln!(out, "{:<12} {}", format!("{key}:"), value);
    };

    if item_idx > 0 {
        if cmd.items.is_empty() {
            return Err(format!("cell {addr} ({}) has no items", cmd.name));
        }
        if item_idx > cmd.items.len() {
            return Err(format!("no item {item_idx} in cell {addr} ({} items)", cmd.items.len()));
        }
        let item = &cmd.items[item_idx - 1];
        kv("profile", &p.name);
        kv("cell", &format!("{addr}.{item_idx}"));
        kv("name", &item.name);
        kv("command", command_or_none(&item.command));
        if !item.description.is_empty() {
            kv("description", &item.description);
        }
        kv("auto_close", &auto_close_value(item.auto_close_execution));
        return Ok(out);
    }

    kv("profile", &p.name);
    kv("cell", &addr);
    kv("name", &cmd.name);
    // A pure folder (items, no own command) has nothing to run directly.
    let runnable = !cmd.command.is_empty() || cmd.items.is_empty();
    if runnable {
        kv("command", command_or_none(&cmd.command));
    }
    if !cmd.description.is_empty() {
        kv("description", &cmd.description);
    }
    if runnable {
        kv("auto_close", &auto_close_value(cmd.auto_close_execution));
    }
    if !cmd.items.is_empty() {
        let _ = writeln!(out, "items:");
        for (k, item) in cmd.items.iter().enumerate() {
            let mut line = format!("  {addr}.{:<3} {}", k + 1, item.name);
            if !item.command.is_empty() {
                // Summary line only — `explain A1.2` shows the full command.
                let _ = write!(line, " — {}", one_line(&item.command, 60));
            }
            let _ = writeln!(out, "{line}");
        }
    }
    Ok(out)
}

/// Select the active profile ("" qualifier) or match an equipped one by
/// normalized name.
fn pick_profile<'a>(bundle: &'a ConfigBundle, name: &str) -> Result<&'a ProfileInfo, String> {
    if bundle.profiles.is_empty() {
        return Err("no equipped profiles".into());
    }
    if name.is_empty() {
        let idx = if bundle.active_index < bundle.profiles.len() { bundle.active_index } else { 0 };
        return Ok(&bundle.profiles[idx]);
    }
    let target = normalize_name(name);
    bundle
        .profiles
        .iter()
        .find(|p| normalize_name(&p.name) == target)
        .ok_or_else(|| {
            let names: Vec<&str> = bundle.profiles.iter().map(|p| p.name.as_str()).collect();
            format!("no equipped profile {name:?} (equipped: {})", names.join(", "))
        })
}

fn command_or_none(s: &str) -> &str {
    if s.is_empty() { "(none for this platform)" } else { s }
}

fn auto_close_value(v: Option<bool>) -> String {
    match v {
        None => "true (default)".into(),
        Some(true) => "true".into(),
        Some(false) => "false".into(),
    }
}

/// Split "[profile:]COLROW[.ITEM]" into parts. The profile qualifier may be
/// empty (active profile); the address is upper-cased; item is 1-based, 0
/// when absent.
pub fn parse_cell_ref(r: &str) -> Result<(String, String, usize), String> {
    let bad = || format!("bad cell address {r:?} (expected e.g. A0, work:B2, A1.2)");

    let (profile, rest) = match r.find(':') {
        Some(i) => (&r[..i], &r[i + 1..]),
        None => ("", r),
    };

    let (cell, item) = match rest.find('.') {
        Some(i) => {
            let item_part = &rest[i + 1..];
            let item: usize = item_part.parse().map_err(|_| bad())?;
            if item < 1 || item.to_string() != item_part {
                return Err(bad());
            }
            (&rest[..i], item)
        }
        None => (rest, 0),
    };

    if cell.len() < 2 {
        return Err(bad());
    }
    let bytes = cell.as_bytes();
    if !bytes[0].is_ascii_alphabetic() || !bytes[1..].iter().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    Ok((profile.to_string(), cell.to_uppercase(), item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CommandItem, ProfileFile};

    #[test]
    fn cell_ref_grammar() {
        assert_eq!(parse_cell_ref("A0").unwrap(), ("".into(), "A0".into(), 0));
        assert_eq!(parse_cell_ref("work:b12").unwrap(), ("work".into(), "B12".into(), 0));
        assert_eq!(parse_cell_ref("A1.2").unwrap(), ("".into(), "A1".into(), 2));
        assert_eq!(parse_cell_ref("work:A1.2").unwrap(), ("work".into(), "A1".into(), 2));
        for bad in ["", "A", "1A", "A1.", "A1.0", "A1.2.3", "A1.2x", "Ax"] {
            assert!(parse_cell_ref(bad).is_err(), "{bad} should be rejected");
        }
    }

    fn bundle() -> ConfigBundle {
        let cmd = Command {
            name: "cell".into(),
            command: "run".into(),
            row: 0,
            col: "a".into(),
            description: "words".into(),
            items: vec![CommandItem {
                name: "item".into(),
                command: "sub".into(),
                auto_close_execution: Some(false),
                ..Default::default()
            }],
            ..Default::default()
        };
        ConfigBundle {
            base: Default::default(),
            config: Default::default(),
            profiles: vec![ProfileInfo {
                name: "demo".into(),
                path: String::new(),
                profile: ProfileFile { x: 1, y: 1, commands: vec![cmd], ..Default::default() },
            }],
            active_index: 0,
            config_dir: std::path::PathBuf::new(),
            locked_name: String::new(),
            broken: vec![],
            dropped_profile: String::new(),
        }
    }

    #[test]
    fn explains_cell_and_item() {
        let b = bundle();
        let block = explain_cell(&b, "A0").unwrap();
        assert!(block.contains("profile:     demo"), "{block}");
        assert!(block.contains("cell:        A0"), "{block}");
        assert!(block.contains("command:     run"), "{block}");
        assert!(block.contains("auto_close:  true (default)"), "{block}");
        assert!(block.contains("  A0.1   item — sub"), "{block}");

        let item = explain_cell(&b, "demo:A0.1").unwrap();
        assert!(item.contains("cell:        A0.1"), "{item}");
        assert!(item.contains("auto_close:  false"), "{item}");

        assert!(explain_cell(&b, "B9").is_err());
        assert!(explain_cell(&b, "ghost:A0").is_err());
        assert!(explain_cell(&b, "A0.5").is_err());
    }
}
