//! rako purge: reset or remove configuration, trash-first.
//! Mirrors drako's cli/purge.go.

use std::io::{BufRead, Write};
use std::path::Path;

use crate::paths;
use crate::profiles::{self, PROFILE_SUFFIX};

use super::{confirm_action, table};

/// The scope of a purge operation.
#[derive(Debug, Default, PartialEq)]
pub struct PurgeOptions {
    pub destroy_everything: bool,
    pub target_profiles: Vec<String>,
    pub target_config: bool,
    pub target_logs: bool,
}

pub fn handle(args: &[String]) -> i32 {
    match execute_purge(&args[2.min(args.len())..]) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {e}");
            print_purge_usage();
            1
        }
    }
}

/// Parse flags and execute the purge logic. Exported so rescue-grid cells
/// can run it in-process without spawning a subprocess.
pub fn execute_purge(args: &[String]) -> Result<(), String> {
    let (mut opts, interactive) = parse_purge_flags(args)?;
    let config_dir = paths::config_dir()?;

    if interactive {
        let stdin = std::io::stdin();
        run_interactive_selection(&config_dir, &mut opts, &mut stdin.lock(), &mut std::io::stdout())?;
    }

    log::info!("purge command invoked: {opts:?}");

    let confirm_msg = if opts.destroy_everything {
        format!(
            "💀 This will DESTROY EVERYTHING in {}.\n   NO UNDO. NO TRASH.\n   Are you absolutely sure?",
            config_dir.display()
        )
    } else if opts.target_config {
        "⚠️  This will reset your Core Configuration (config.toml). Proceed?".into()
    } else if opts.target_logs {
        "💀 This will PERMANENTLY DELETE your log files (history.log, rako.log). Proceed?".into()
    } else if !opts.target_profiles.is_empty() {
        format!(
            "⚠️  This will remove {} profile(s): {}. Proceed?",
            opts.target_profiles.len(),
            opts.target_profiles.join(", ")
        )
    } else {
        String::new()
    };

    if !opts.destroy_everything && !opts.target_config && !opts.target_logs && opts.target_profiles.is_empty() {
        print_purge_usage();
        return Err("no target specified".into());
    }

    // Interactive mode confirms per item; flag-driven runs confirm once here.
    if !interactive && !confirm_action(&confirm_msg) {
        log::info!("purge cancelled by user");
        return Ok(());
    }

    purge_config(&config_dir, &opts)?;

    if opts.destroy_everything {
        println!("\n✓ Full destruction completed - {} has been deleted", config_dir.display());
    } else {
        println!("\n✓ Purge completed successfully");
        println!("  Items moved to {}/trash/", config_dir.display());
    }
    Ok(())
}

/// Execute the purge described by opts: trash-first for config and profiles,
/// permanent delete for logs, RemoveAll for destroy-everything.
pub fn purge_config(config_dir: &Path, opts: &PurgeOptions) -> Result<(), String> {
    if opts.destroy_everything {
        if !config_dir.exists() {
            return Err(format!("config directory does not exist: {}", config_dir.display()));
        }
        println!("\n💀 DESTROYING EVERYTHING in {}", config_dir.display());
        return std::fs::remove_dir_all(config_dir)
            .map_err(|e| format!("failed to destroy config directory: {e}"));
    }

    if opts.target_profiles.is_empty() && !opts.target_config && !opts.target_logs {
        return Err("no target specified (use --target, --config, --logs, or --destroyeverything)".into());
    }

    if opts.target_config {
        match profiles::move_to_trash(config_dir, paths::CONFIG_FILE_NAME) {
            Ok(()) => println!("  ✓ Moved {} to trash", paths::CONFIG_FILE_NAME),
            Err(e) => log::warn!("failed to purge config.toml: {e}"),
        }
    }

    if opts.target_logs {
        for path in paths::log_files(config_dir) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match std::fs::remove_file(&path) {
                Ok(()) => println!("  💀 Deleted {name}"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => log::warn!("failed to delete log {name}: {e}"),
            }
        }
    }

    for target in &opts.target_profiles {
        let filename = if target.ends_with(".toml") {
            target.clone()
        } else {
            format!("{target}{PROFILE_SUFFIX}")
        };
        match profiles::move_to_trash(config_dir, &filename) {
            Ok(()) => println!("  ✓ Moved {filename} to trash"),
            Err(e) => log::warn!("failed to purge {target}: {e}"),
        }
    }
    Ok(())
}

fn print_purge_usage() {
    eprintln!("Purge Usage:");
    eprintln!("To purge a specific profile, use:    `rako purge --target <name>`");
    eprintln!("To purge Core config, use:           `rako purge --config`");
    eprintln!("To select interactively, use:        `rako purge --interactive`");
    eprintln!("Destroy ~/.config/rako directory:    `rako purge --destroyeverything`");
}

/// Numbered profile selection with per-item confirmation; supports "1",
/// "1,3", "1-5" input forms.
fn run_interactive_selection(
    config_dir: &Path,
    opts: &mut PurgeOptions,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<(), String> {
    struct Candidate {
        name: String,
        location: &'static str,
        relative_path: String,
    }
    let mut candidates = Vec::new();
    if let Ok(entries) = profiles::list(config_dir) {
        for e in entries {
            candidates.push(Candidate { name: e.name, location: "Equipped", relative_path: e.file });
        }
    }
    if let Ok(entries) = profiles::list(&paths::inventory_dir(config_dir)) {
        for e in entries {
            candidates.push(Candidate {
                name: e.name,
                location: "Inventory",
                relative_path: format!("inventory/{}", e.file),
            });
        }
    }

    if candidates.is_empty() {
        let _ = writeln!(output, "(No profiles found)");
        return Ok(());
    }

    let _ = writeln!(output, "Select profile(s) to purge:");
    let rows: Vec<Vec<String>> = candidates
        .iter()
        .enumerate()
        .map(|(i, p)| vec![(i + 1).to_string(), p.name.clone(), p.location.to_string()])
        .collect();
    table(output, &["#", "Profile", "Location"], &rows);
    let _ = write!(output, "\nEnter numbers (e.g. '1, 3', '1-5'): ");
    let _ = output.flush();

    let mut line = String::new();
    if input.read_line(&mut line).is_err() {
        let _ = writeln!(output, "\nInput cancelled.");
        return Ok(());
    }
    let line = line.trim();
    if line.is_empty() {
        return Err("no selection made".into());
    }

    let indices = parse_selection(line, output);

    let mut count = 0;
    let mut seen = Vec::new();
    for idx in indices {
        if seen.contains(&idx) {
            continue;
        }
        seen.push(idx);
        if idx < 1 || idx > candidates.len() {
            let _ = writeln!(output, "Warning: {idx} is out of range (1-{})", candidates.len());
            continue;
        }
        let p = &candidates[idx - 1];
        let _ = write!(output, "Delete {} ({})? [y/N]: ", p.name, p.location);
        let _ = output.flush();
        let mut confirm = String::new();
        let _ = input.read_line(&mut confirm);
        if matches!(confirm.trim().to_lowercase().as_str(), "y" | "yes") {
            opts.target_profiles.push(p.relative_path.clone());
            count += 1;
        } else {
            let _ = writeln!(output, "Skipped.");
        }
    }
    if count == 0 {
        let _ = writeln!(output, "No profiles selected for deletion.");
    }
    Ok(())
}

/// Parse "1", "1,3", "1, 3-5" into indices; malformed parts warn and skip.
fn parse_selection(line: &str, output: &mut dyn Write) -> Vec<usize> {
    let mut out = Vec::new();
    for part in line.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            match (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                (Ok(mut start), Ok(mut end)) => {
                    if start > end {
                        std::mem::swap(&mut start, &mut end);
                    }
                    out.extend(start..=end);
                }
                _ => {
                    let _ = writeln!(output, "Invalid numbers in range: {part}");
                }
            }
        } else {
            match part.parse::<usize>() {
                Ok(n) => out.push(n),
                Err(_) => {
                    let _ = writeln!(output, "Invalid number: {part}");
                }
            }
        }
    }
    out
}

/// Process raw arguments into PurgeOptions plus the interactive flag.
pub fn parse_purge_flags(args: &[String]) -> Result<(PurgeOptions, bool), String> {
    let mut opts = PurgeOptions::default();
    let mut interactive = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        // Accept both single- and double-dash forms, like Go's flag package.
        match a.trim_start_matches('-') {
            "target" | "t" => {
                i += 1;
                let value = args.get(i).ok_or("flag needs an argument: --target")?;
                opts.target_profiles.push(value.clone());
            }
            "config" | "c" => opts.target_config = true,
            "interactive" | "i" => interactive = true,
            "logs" | "l" => opts.target_logs = true,
            "destroyeverything" => opts.destroy_everything = true,
            other if a.starts_with('-') && other.contains('=') => {
                let (name, value) = other.split_once('=').unwrap();
                match name {
                    "target" | "t" => opts.target_profiles.push(value.to_string()),
                    _ => return Err(format!("flag provided but not defined: -{name}")),
                }
            }
            _ if a.starts_with('-') => return Err(format!("flag provided but not defined: {a}")),
            _ => return Err(format!("unrecognized arguments: [{a}]")),
        }
        i += 1;
    }
    Ok((opts, interactive))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_parsing() {
        let (opts, i) = parse_purge_flags(&["--target".into(), "git".into()]).unwrap();
        assert_eq!(opts.target_profiles, vec!["git"]);
        assert!(!i);

        let (opts, _) = parse_purge_flags(&["-t=core".into(), "--config".into(), "-l".into()]).unwrap();
        assert_eq!(opts.target_profiles, vec!["core"]);
        assert!(opts.target_config && opts.target_logs);

        let (_, i) = parse_purge_flags(&["-i".into()]).unwrap();
        assert!(i);

        assert!(parse_purge_flags(&["--bogus".into()]).is_err());
        assert!(parse_purge_flags(&["loose".into()]).is_err());
        assert!(parse_purge_flags(&["--target".into()]).is_err());
    }

    #[test]
    fn selection_parsing() {
        let mut sink = Vec::new();
        assert_eq!(parse_selection("1", &mut sink), vec![1]);
        assert_eq!(parse_selection("1, 3", &mut sink), vec![1, 3]);
        assert_eq!(parse_selection("2-4", &mut sink), vec![2, 3, 4]);
        assert_eq!(parse_selection("4-2", &mut sink), vec![2, 3, 4]);
        assert_eq!(parse_selection("1, 3-4, x", &mut sink), vec![1, 3, 4]);
    }

    #[test]
    fn purge_moves_to_trash_and_deletes_logs() {
        let dir = std::env::temp_dir().join(format!("rako-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), "x").unwrap();
        std::fs::write(dir.join("git.profile.toml"), "x").unwrap();
        std::fs::write(dir.join("rako.log"), "x").unwrap();
        std::fs::write(dir.join("history.log"), "x").unwrap();

        let opts = PurgeOptions {
            target_config: true,
            target_logs: true,
            target_profiles: vec!["git".into()],
            ..Default::default()
        };
        purge_config(&dir, &opts).unwrap();
        assert!(!dir.join("config.toml").exists());
        assert!(!dir.join("git.profile.toml").exists());
        assert!(!dir.join("rako.log").exists());
        assert!(!dir.join("history.log").exists());
        let trashed = std::fs::read_dir(dir.join("trash")).unwrap().count();
        assert_eq!(trashed, 2); // config + profile; logs are permanent deletes

        assert!(purge_config(&dir, &PurgeOptions::default()).is_err());
    }
}
