use std::fmt;
use std::io::{BufRead, Write};
use std::path::Path;

use super::spec::unlock_if_locked;
use super::table::table;
use super::{confirm_action, quiet_logs};
use crate::equip::{Location, PROFILE_SUFFIX, normalize_name};
use crate::lair;

/// Why a purge did not run.
#[derive(Debug, PartialEq, Eq)]
pub enum PurgeError {
    /// The user declined or picked nothing.
    Cancelled,
    /// No flag named anything to purge.
    NoTarget,
    Failed(String),
}

impl fmt::Display for PurgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PurgeError::Cancelled => f.write_str("purge cancelled"),
            PurgeError::NoTarget => f.write_str("no target specified"),
            PurgeError::Failed(msg) => f.write_str(msg),
        }
    }
}

fn failed(msg: impl fmt::Display) -> PurgeError {
    PurgeError::Failed(msg.to_string())
}

/// The scope of the purge operation.
#[derive(Debug, Default, PartialEq, Eq)]
struct PurgeOptions {
    /// Remove ~/.config/rako entirely.
    destroy_everything: bool,
    /// Files to trash, relative to the config dir (see purge_file).
    target_profiles: Vec<String>,
    /// Reset config.toml.
    target_config: bool,
    /// Purge logs (history.log and rako.log).
    target_logs: bool,
}

/// Writes a fresh config.toml and restores the core deck if it is gone. It
/// must not leave config.toml missing: that is a first run, restoring every
/// deck.
fn reset_core(config_dir: &Path) -> Vec<String> {
    let mut failed = Vec::new();
    match lair::write_settings_template(config_dir) {
        Ok(_) => println!("  ✓ Wrote a fresh {}", lair::CONFIG_FILE_NAME),
        Err(e) => failed.push(format!("could not write a fresh {}: {e}", lair::CONFIG_FILE_NAME)),
    }
    match lair::restore_core_profile(config_dir) {
        Ok(true) => println!("  ✓ Restored core.profile.toml"),
        Ok(false) => {}
        Err(e) => failed.push(format!("could not restore core.profile.toml: {e}")),
    }
    failed
}

fn shown(target: &Option<std::path::PathBuf>) -> Option<String> {
    target.as_ref().map(|t| t.display().to_string())
}

/// Executes the purge operation based on the options. It moves files to
/// ~/.config/rako/trash/ instead of deleting them, unless destroy_everything
/// is set.
fn purge_config(config_dir: &Path, opts: &PurgeOptions) -> Result<(), String> {
    if opts.destroy_everything {
        log::info!("Starting FULL purge (destroy everything) for: {}", config_dir.display());
        if lair::dir_link_target(config_dir).is_none() {
            println!("\n💀 DESTROYING EVERYTHING in {}", config_dir.display());
        }
        // The caller has asked for confirmation.
        return lair::destroy(config_dir).map_err(|e| format!("failed to destroy config directory: {e}"));
    }
    if opts.target_profiles.is_empty() && !opts.target_config && !opts.target_logs {
        // Caught by the caller, but good to be safe.
        return Err("no target specified (use --target, --config, --logs, or --destroyeverything)".to_string());
    }

    let mut failed = Vec::new();

    // Case 1: reset the core config (config.toml).
    if opts.target_config {
        log::info!("Purging Core config (config.toml)");
        let target = shown(&lair::link_target(config_dir, lair::CONFIG_FILE_NAME));
        match lair::move_to_trash(config_dir, lair::CONFIG_FILE_NAME) {
            Err(e) => failed.push(format!("could not move {} to trash: {e}", lair::CONFIG_FILE_NAME)),
            Ok(()) => {
                println!("{}", trashed_line(lair::CONFIG_FILE_NAME, target.as_deref()));
                failed.extend(reset_core(config_dir));
            }
        }
    }

    // Case 2: purge logs.
    if opts.target_logs {
        log::info!("Purging Logs (Permanent Delete)");
        let targets: Vec<Option<String>> =
            lair::LOG_FILE_NAMES.iter().map(|name| shown(&lair::link_target(config_dir, name))).collect();
        let (deleted, result) = lair::delete_logs(config_dir);
        for name in deleted {
            let at = lair::LOG_FILE_NAMES.iter().position(|n| *n == name).unwrap_or(0);
            println!("{}", deleted_line(name, targets[at].as_deref()));
        }
        if let Err(e) = result {
            failed.push(e.to_string());
        }
    }

    // Case 3: specific profiles.
    for file in &opts.target_profiles {
        log::info!("Purging Profile: {file}");
        let target = shown(&lair::link_target(config_dir, file));
        match lair::move_to_trash(config_dir, file) {
            Err(e) => failed.push(format!("could not move {file} to trash: {e}")),
            Ok(()) => {
                println!("{}", trashed_line(file, target.as_deref()));
                // A purged profile is no longer equipped, so an anchor still
                // aimed at it would drop the next launch into rescue. Covers
                // --interactive too: it appends into this same target list.
                unlock_if_locked(config_dir, file);
            }
        }
    }

    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
}

/// Says that file went to trash; target is what it linked to, None for an
/// ordinary file.
fn trashed_line(file: &str, target: Option<&str>) -> String {
    match target {
        Some(target) => format!("  ✓ Moved the link {file} to trash ({target} is untouched)"),
        None => format!("  ✓ Moved {file} to trash"),
    }
}

/// trashed_line for a file that is deleted for good.
fn deleted_line(name: &str, target: Option<&str>) -> String {
    match target {
        Some(target) => format!("  💀 Removed the link {name} ({target} is untouched)"),
        None => format!("  💀 Deleted {name}"),
    }
}

/// Says the config folder is gone; target is what it linked to, None for an
/// ordinary folder.
fn destroyed_line(config_dir: &Path, target: Option<&str>) -> String {
    match target {
        Some(target) => {
            format!("✓ Removed the link {} ({target} and its files are untouched)", config_dir.display())
        }
        None => format!("✓ Full destruction completed - {} has been deleted", config_dir.display()),
    }
}

/// Processes the 'rako purge' command from args. Returns the process exit code.
pub(super) fn handle_purge_command(args: &[String]) -> i32 {
    match execute_purge(&args[2..]) {
        Ok(()) => return 0,
        Err(PurgeError::Cancelled) => println!("Purge cancelled."),
        Err(e) => {
            eprintln!("Error: {e}");
            if e == PurgeError::NoTarget {
                print_purge_usage();
            }
        }
    }
    1
}

/// Parses flags and executes the purge logic: Ok once the purge ran,
/// Cancelled when the user declined. Public so rako's own cells can call it
/// without starting another process.
pub fn execute_purge(args: &[String]) -> Result<(), PurgeError> {
    let (mut opts, interactive) = parse_purge_flags(args).map_err(failed)?;
    let config_dir = lair::config_dir().map_err(|e| failed(format!("could not get config dir: {e}")))?;
    // Resolved before the prompt, so it names the real file and a typo never asks.
    for target in &mut opts.target_profiles {
        *target = purge_file(&config_dir, target).map_err(failed)?;
    }

    // Flag scopes get one confirmation; profiles picked with -i are confirmed one by one.
    let confirm_msg = purge_confirm_message(&config_dir, &opts);

    if interactive {
        let stdin = std::io::stdin();
        run_interactive_purge_selection(&config_dir, &mut opts, &mut stdin.lock(), &mut std::io::stdout())
            .map_err(failed)?;
    }

    if !opts.destroy_everything && !opts.target_config && !opts.target_logs && opts.target_profiles.is_empty() {
        return Err(if interactive { PurgeError::Cancelled } else { PurgeError::NoTarget });
    }

    // A full nuke must not hold the log file open inside the dir it deletes.
    if !opts.destroy_everything {
        quiet_logs();
    }
    log::info!("Purge command invoked: {opts:?}");

    if !confirm_msg.is_empty() && !confirm_action(&confirm_msg) {
        log::info!("Purge cancelled by user");
        return Err(PurgeError::Cancelled);
    }

    let dir_target = shown(&lair::dir_link_target(&config_dir)); // asked while the folder is still there
    if let Err(e) = purge_config(&config_dir, &opts) {
        log::warn!("Purge failed: {e}");
        return Err(failed(e));
    }

    if opts.destroy_everything {
        println!("\n{}", destroyed_line(&config_dir, dir_target.as_deref()));
    } else {
        println!("\n✓ Purge completed successfully");
        println!("  Items moved to {}/trash/", config_dir.display());
    }
    Ok(())
}

/// Finds the file a --target means, relative to config_dir: the file it names
/// (bare names get .profile.toml) if that exists, else the deck it names.
fn purge_file(config_dir: &Path, target: &str) -> Result<String, String> {
    let file = if target.ends_with(".toml") { target.to_string() } else { format!("{target}{PROFILE_SUFFIX}") };
    if lair::exists(config_dir, &file) {
        return Ok(file);
    }
    for (loc, prefix) in [(Location::Equipped, ""), (Location::Inventory, "inventory/")] {
        let entries = lair::list(config_dir, loc).map_err(|e| e.to_string())?;
        if let Some(e) = entries.iter().find(|e| e.norm == normalize_name(target)) {
            return Ok(format!("{prefix}{}", e.file));
        }
    }
    Err(format!("no profile named {target}"))
}

/// Names every scope the flags selected; "" when none did.
fn purge_confirm_message(config_dir: &Path, opts: &PurgeOptions) -> String {
    let dir = config_dir.display();
    if opts.destroy_everything {
        if let Some(target) = shown(&lair::dir_link_target(config_dir)) {
            return format!(
                "💀 {dir} is a link to {target}.\n   This removes the link only. Everything in {target} stays.\n   Proceed?"
            );
        }
        let links = match lair::count_links(config_dir) {
            0 => String::new(),
            1 => "   1 file in it is a link: it loses only the link, the file it points to stays.\n".to_string(),
            n => format!("   {n} files in it are links: those lose only the link, the files they point to stay.\n"),
        };
        return format!(
            "💀 This will DESTROY EVERYTHING in {dir}.\n   NO UNDO. NO TRASH.\n{links}   Are you absolutely sure?"
        );
    }
    // A link gets its own line: what goes is the link, and the file stays.
    let mut lines = Vec::new();
    if opts.target_config {
        let name = lair::CONFIG_FILE_NAME;
        match shown(&lair::link_target(config_dir, name)) {
            Some(target) => lines.extend([
                "⚠️  reset your Core Configuration".to_string(),
                format!("    {name} is a link to {target}."),
                format!("    The link goes to trash and a fresh {name} takes its place."),
                "    The linked file stays as it is; rako stops reading it.".to_string(),
            ]),
            None => lines.push("⚠️  reset your Core Configuration (config.toml goes to trash)".to_string()),
        }
    }
    if opts.target_logs {
        lines.push("💀 PERMANENTLY DELETE your log files (history.log, rako.log)".to_string());
        for name in lair::LOG_FILE_NAMES {
            if let Some(target) = shown(&lair::link_target(config_dir, name)) {
                lines.push(format!("    {name} is a link: only the link is removed, {target} stays"));
            }
        }
    }
    if !opts.target_profiles.is_empty() {
        lines.push(format!(
            "⚠️  move {} profile(s) to trash: {}",
            opts.target_profiles.len(),
            opts.target_profiles.join(", ")
        ));
        for file in &opts.target_profiles {
            if let Some(target) = shown(&lair::link_target(config_dir, file)) {
                lines.push(format!("    {file} is a link: the link goes to trash, {target} stays"));
            }
        }
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("This will:\n   {}\nProceed?", lines.join("\n   "))
}

/// Usage goes to stderr, so stdout stays clean for pipes.
fn print_purge_usage() {
    eprintln!("Purge Usage:");
    eprintln!("To purge a specific profile, use:    `rako purge --target <name>`");
    eprintln!("To purge Core config, use:           `rako purge --config`");
    eprintln!("To select interactively, use:        `rako purge --interactive`");
    eprintln!("Destroy ~/.config/rako directory:    `rako purge --destroyeverything`");
}

/// Lists the profiles, reads a selection ("1", "1,3", "1-3", "1, 3-5") and
/// confirms each picked profile on its own.
fn run_interactive_purge_selection(
    config_dir: &Path,
    opts: &mut PurgeOptions,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<(), String> {
    macro_rules! say {
        ($($arg:tt)*) => { let _ = write!(output, $($arg)*); };
    }
    // name, location, path relative to the config dir
    let mut found: Vec<(String, &str, String)> = Vec::new();
    for (loc, location, prefix) in [(Location::Equipped, "Equipped", ""), (Location::Inventory, "Inventory", "inventory/")] {
        for e in lair::list(config_dir, loc).unwrap_or_default() {
            found.push((e.name, location, format!("{prefix}{}", e.file)));
        }
    }
    if found.is_empty() {
        say!("(No profiles found)\n");
        return Ok(());
    }

    say!("Select profile(s) to purge:\n");
    let rows: Vec<Vec<String>> = found
        .iter()
        .enumerate()
        .map(|(i, (name, location, _))| vec![(i + 1).to_string(), name.clone(), location.to_string()])
        .collect();
    table(output, &["#", "Profile", "Location"], &rows);
    say!("\nEnter numbers (e.g. '1, 3', '1-5'): ");
    let _ = output.flush();

    let mut line = String::new();
    if !matches!(input.read_line(&mut line), Ok(n) if n > 0 && line.ends_with('\n')) {
        say!("\nInput cancelled.\n");
        return Ok(());
    }
    let line = line.trim();
    if line.is_empty() {
        return Err("no selection made".to_string());
    }

    let mut selected: Vec<i64> = Vec::new();
    for part in line.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if part.contains('-') {
            let Some((a, b)) = part.split_once('-').filter(|(_, b)| !b.contains('-')) else {
                say!("Invalid range format: {part}\n");
                continue;
            };
            let (Ok(a), Ok(b)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) else {
                say!("Invalid numbers in range: {part}\n");
                continue;
            };
            let (mut start, mut end) = (a.min(b), a.max(b));
            // Clamp before expanding: a huge range must not allocate.
            if start < 1 || end > found.len() as i64 {
                say!("Warning: {part} reaches outside 1-{}\n", found.len());
                (start, end) = (start.max(1), end.min(found.len() as i64));
            }
            selected.extend(start..=end);
        } else {
            match part.parse::<i64>() {
                Ok(n) => selected.push(n),
                Err(_) => {
                    say!("Invalid number: {part}\n");
                }
            }
        }
    }

    let mut count = 0;
    let mut seen = Vec::new();
    for idx in selected {
        if seen.contains(&idx) {
            continue;
        }
        seen.push(idx);
        if idx < 1 || idx > found.len() as i64 {
            say!("Warning: {idx} is out of range (1-{})\n", found.len());
            continue;
        }
        let (name, location, rel) = &found[idx as usize - 1];
        if let Some(target) = shown(&lair::link_target(config_dir, rel)) {
            say!("{rel} is a link: the link goes to trash, {target} stays\n");
        }
        say!("Delete {name} ({location})? [y/N]: ");
        let _ = output.flush();
        let mut answer = String::new();
        let _ = input.read_line(&mut answer);
        if matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            opts.target_profiles.push(rel.clone());
            count += 1;
        } else {
            say!("Skipped.\n");
        }
    }
    if count == 0 {
        say!("No profiles selected for deletion.\n");
    }
    Ok(())
}

/// Reads the raw arguments into PurgeOptions and whether -i was given.
/// Flags take one or two dashes; a value follows its flag or an "=".
fn parse_purge_flags(args: &[String]) -> Result<(PurgeOptions, bool), String> {
    let mut opts = PurgeOptions::default();
    let mut interactive = false;
    let mut target = String::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let Some(flag) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')).filter(|f| !f.is_empty()) else {
            break; // the first argument that is not a flag ends them
        };
        i += 1;
        let (name, value) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (flag, None),
        };
        let switch = |value: Option<&str>| match value {
            None => Ok(true),
            Some(v) => v.parse::<bool>().map_err(|_| format!("invalid boolean value {v:?} for -{name}")),
        };
        match name {
            "target" | "t" => {
                target = match value {
                    Some(v) => v.to_string(),
                    None => {
                        i += 1;
                        args.get(i - 1).cloned().ok_or(format!("flag needs an argument: -{name}"))?
                    }
                }
            }
            "config" | "c" => opts.target_config = switch(value)?,
            "interactive" | "i" => interactive = switch(value)?,
            "logs" | "l" => opts.target_logs = switch(value)?,
            "destroyeverything" => opts.destroy_everything = switch(value)?,
            _ => return Err(format!("flag provided but not defined: -{name}")),
        }
    }
    if i < args.len() {
        return Err(format!("unrecognized arguments: [{}]", args[i..].join(" ")));
    }
    if !target.is_empty() {
        opts.target_profiles.push(target);
    }
    Ok((opts, interactive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::{DECK, TestDir};

    fn args(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags() {
        let parse = |l: &[&str]| parse_purge_flags(&args(l));
        let (opts, interactive) = parse(&["--target", "git", "-c", "--logs"]).unwrap();
        assert_eq!(opts.target_profiles, ["git"]);
        assert!(opts.target_config && opts.target_logs && !opts.destroy_everything && !interactive);
        let (opts, interactive) = parse(&["-t=work", "-i", "--destroyeverything"]).unwrap();
        assert!(opts.target_profiles == ["work"] && interactive && opts.destroy_everything);
        assert_eq!(parse(&[]).unwrap(), (PurgeOptions::default(), false));
        assert_eq!(parse(&["--frob"]).unwrap_err(), "flag provided but not defined: -frob");
        assert_eq!(parse(&["--target"]).unwrap_err(), "flag needs an argument: -target");
        assert_eq!(parse(&["-c", "git", "x"]).unwrap_err(), "unrecognized arguments: [git x]");
    }

    #[test]
    fn purge_file_finds_what_a_target_means() {
        let tmp = TestDir::new();
        tmp.write("Work.profile.toml", DECK);
        tmp.write("inventory/git.profile.toml", DECK);
        assert_eq!(purge_file(tmp.path(), "Work").unwrap(), "Work.profile.toml");
        assert_eq!(purge_file(tmp.path(), "work").unwrap(), "Work.profile.toml");
        assert_eq!(purge_file(tmp.path(), "git").unwrap(), "inventory/git.profile.toml");
        assert_eq!(purge_file(tmp.path(), "inventory/git.profile.toml").unwrap(), "inventory/git.profile.toml");
        assert_eq!(purge_file(tmp.path(), "ghost").unwrap_err(), "no profile named ghost");
    }

    #[test]
    fn profiles_go_to_trash_and_the_anchor_is_lifted() {
        let tmp = TestDir::new();
        tmp.write("work.profile.toml", DECK);
        tmp.write("keep.profile.toml", DECK);
        lair::write_pivot_locked(tmp.path(), "work").unwrap();
        let opts = PurgeOptions { target_profiles: vec!["work.profile.toml".into()], ..Default::default() };
        purge_config(tmp.path(), &opts).unwrap();
        assert!(!tmp.join("work.profile.toml").exists() && tmp.join("keep.profile.toml").exists());
        assert_eq!(std::fs::read_dir(tmp.join("trash")).unwrap().count(), 1);
        assert_eq!(lair::read_pivot_profile(tmp.path()).unwrap().locked, "");

        let err = purge_config(tmp.path(), &opts).unwrap_err();
        assert!(err.starts_with("could not move work.profile.toml to trash"), "{err}");
        assert!(purge_config(tmp.path(), &PurgeOptions::default()).unwrap_err().starts_with("no target specified"));
    }

    // Resetting must not leave config.toml missing: that would be a first
    // run, restoring every deck.
    #[test]
    fn config_reset_writes_a_fresh_one_and_restores_core() {
        let tmp = TestDir::new();
        tmp.write("config.toml", "mine");
        purge_config(tmp.path(), &PurgeOptions { target_config: true, ..Default::default() }).unwrap();
        assert!(tmp.read("config.toml").starts_with("# rako - global settings"));
        assert!(tmp.join("core.profile.toml").exists());
        assert!(!tmp.join("inventory").exists(), "no other deck is restored");
        assert_eq!(std::fs::read_dir(tmp.join("trash")).unwrap().count(), 1);
    }

    #[test]
    fn logs_are_deleted_and_everything_can_be_destroyed() {
        let tmp = TestDir::new();
        tmp.write("rako/rako.log", "x");
        tmp.write("rako/history.log", "x");
        tmp.write("rako/a.profile.toml", DECK);
        let cfg = tmp.join("rako");
        purge_config(&cfg, &PurgeOptions { target_logs: true, ..Default::default() }).unwrap();
        assert!(!cfg.join("rako.log").exists() && !cfg.join("history.log").exists() && cfg.join("a.profile.toml").exists());
        purge_config(&cfg, &PurgeOptions { destroy_everything: true, ..Default::default() }).unwrap();
        assert!(!cfg.exists());
    }

    #[test]
    fn the_prompt_names_every_scope_and_every_link() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("rako/a.profile.toml", DECK);
        let opts = PurgeOptions { target_config: true, target_logs: true, target_profiles: vec!["a.profile.toml".into()], ..Default::default() };
        assert_eq!(
            purge_confirm_message(&cfg, &opts),
            "This will:\n   ⚠️  reset your Core Configuration (config.toml goes to trash)\n   💀 PERMANENTLY DELETE your log files (history.log, rako.log)\n   ⚠️  move 1 profile(s) to trash: a.profile.toml\nProceed?"
        );
        assert_eq!(purge_confirm_message(&cfg, &PurgeOptions::default()), "");
        let all = PurgeOptions { destroy_everything: true, ..Default::default() };
        assert!(purge_confirm_message(&cfg, &all).contains("NO UNDO. NO TRASH.\n   Are you absolutely sure?"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dot = tmp.write("dot/b.profile.toml", DECK);
            symlink(&dot, cfg.join("b.profile.toml")).unwrap();
            let opts = PurgeOptions { target_profiles: vec!["b.profile.toml".into()], ..Default::default() };
            let msg = purge_confirm_message(&cfg, &opts);
            assert!(msg.contains(&format!("b.profile.toml is a link: the link goes to trash, {} stays", dot.display())), "{msg}");
            assert!(purge_confirm_message(&cfg, &all).contains("1 file in it is a link"));
            // Purging the link leaves the linked file where it is.
            purge_config(&cfg, &opts).unwrap();
            assert!(dot.exists());

            symlink(&cfg, tmp.join("alias")).unwrap();
            let msg = purge_confirm_message(&tmp.join("alias"), &all);
            assert!(msg.contains("This removes the link only."), "{msg}");
        }
    }

    fn select(tmp: &TestDir, typed: &str) -> (Vec<String>, String) {
        let mut opts = PurgeOptions::default();
        let mut out = Vec::new();
        run_interactive_purge_selection(tmp.path(), &mut opts, &mut typed.as_bytes(), &mut out).unwrap();
        (opts.target_profiles, String::from_utf8(out).unwrap())
    }

    #[test]
    fn interactive_selection() {
        let tmp = TestDir::new();
        tmp.write("a.profile.toml", DECK);
        tmp.write("b.profile.toml", DECK);
        tmp.write("inventory/c.profile.toml", DECK);

        let (picked, out) = select(&tmp, "1, 3\ny\nyes\n");
        assert_eq!(picked, ["a.profile.toml", "inventory/c.profile.toml"]);
        assert!(out.contains("│ 3 │ c       │ Inventory │") && out.contains("Delete c (Inventory)? [y/N]: "), "{out}");

        let (picked, out) = select(&tmp, "3-1, 2, 9, x, 1-2-3\ny\nn\ny\n");
        assert_eq!(picked, ["a.profile.toml", "inventory/c.profile.toml"], "each picked once, each confirmed");
        assert!(out.contains("Skipped.") && out.contains("Warning: 9 is out of range (1-3)"));
        assert!(out.contains("Invalid number: x") && out.contains("Invalid range format: 1-2-3"), "{out}");

        // A huge range is clamped, not expanded.
        let (picked, out) = select(&tmp, "1-999999999999\nn\nn\nn\n");
        assert!(picked.is_empty() && out.contains("reaches outside 1-3") && out.contains("No profiles selected for deletion."));

        let (picked, out) = select(&tmp, "");
        assert!(picked.is_empty() && out.contains("Input cancelled."));
        let mut opts = PurgeOptions::default();
        let err = run_interactive_purge_selection(tmp.path(), &mut opts, &mut "\n".as_bytes(), &mut Vec::new());
        assert_eq!(err.unwrap_err(), "no selection made");

        let empty = TestDir::new();
        assert!(select(&empty, "1\n").1.contains("(No profiles found)"));
    }
}
