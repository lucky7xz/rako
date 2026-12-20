//! The commands: argument parsing and printing for each subcommand. The only
//! module that loads the Lua interpreter.

mod check;
mod explain;
mod ls;
mod open;
mod purge;
mod refresh;
mod run;
mod runlua;
mod spec;
mod summon;
mod table;

use std::io::{BufRead, Write};

pub use open::{handle_open_command, open_path};
pub use purge::{PurgeError, execute_purge};

use crate::host::{self, ColorProfile};
use crate::lair::{self, ConfigBundle, Lair};
use crate::version;
use table::table;

/// Checks if the program was invoked with CLI arguments (not TUI mode). None
/// means proceed to the TUI; otherwise the value is the process exit code,
/// which app::run carries back to the sole exit in main.
pub fn handle_cli(args: &[String]) -> Option<i32> {
    let command = args.get(1)?.as_str();

    // A command that works in rako's folder starts only on a layout rako
    // supports: one check, before anything is read or written.
    if works_in_folder(args)
        && let Ok(config_dir) = lair::config_dir()
        && let Err(e) = lair::check_layout(&config_dir)
    {
        eprintln!("{e}");
        return Some(1);
    }

    Some(match command {
        "ls" | "list" => ls::handle_ls_command(args),
        "summon" | "--summon" => handle_summon_command(args),
        "purge" | "--purge" => purge::handle_purge_command(args),
        "spec" | "--spec" => spec::handle_spec_command(args),
        "stash" | "--stash" => spec::handle_stash_command(args),
        "strip" | "--strip" => spec::handle_strip_command(args),
        // restore-core is the legacy alias.
        "restore-bootstrap" | "--restore-bootstrap" | "restore-core" | "--restore-core" => {
            handle_restore_bootstrap_command()
        }
        "refresh-bootstrap" => refresh::handle_refresh_bootstrap_command(),
        "explain" | "--explain" => explain::handle_explain_command(args),
        "run" => run::handle_run_command(args),
        "run-lua" => runlua::handle_run_lua_command(args),
        "agents" => handle_agents_command(args),
        "check" | "--check" => check::handle_check_command(args),
        "check-terminal" | "--check-terminal" => handle_check_terminal_command(),
        "open" | "--open" => open::handle_open_cli(args),
        "version" | "--version" | "-v" => {
            println!("{} {}", version::APP_NAME, version::string());
            0
        }
        "help" | "--help" | "-h" => {
            print_usage();
            0
        }
        _ => {
            // An argument that isn't a known command is an error.
            println!("Unknown command or argument: '{command}'\n");
            print_usage();
            1
        }
    })
}

/// Names the commands, aliases included, that always work in rako's folder.
/// The others (version, help, open, check-terminal, agents, run-lua) do not
/// need it.
const FOLDER_COMMANDS: &[&str] = &[
    "ls",
    "list",
    "summon",
    "--summon",
    "purge",
    "--purge",
    "spec",
    "--spec",
    "stash",
    "--stash",
    "strip",
    "--strip",
    "restore-bootstrap",
    "--restore-bootstrap",
    "restore-core",
    "--restore-core",
    "refresh-bootstrap",
    "explain",
    "--explain",
    "run",
];

/// Reports whether the command in args reads or writes rako's folder. check
/// does only when given no paths; with paths it lints just those, so deck
/// authors can run it anywhere.
fn works_in_folder(args: &[String]) -> bool {
    match args[1].as_str() {
        "check" | "--check" => args.len() == 2,
        command => FOLDER_COMMANDS.contains(&command),
    }
}

fn rows(list: &[[&str; 2]]) -> Vec<Vec<String>> {
    list.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect()
}

pub fn print_usage() {
    let mut out = std::io::stdout();
    println!("{} {}", version::APP_NAME, version::string());
    println!("Usage: rako <command> [arguments]\n");
    table(
        &mut out,
        &["Command", "Description"],
        &rows(&[
            ["ls", "List equipped profiles and their cell addresses"],
            ["explain [profile:]<addr>", "Show one cell's command, description, flags"],
            ["run [profile:]<addr>", "Run one cell; exits with its exit code"],
            ["run-lua <script.lua> [args...]", "Run a Lua script (Lua 5.1)"],
            ["agents", "Brief an AI agent on driving rako (ls, explain, run)"],
            ["check [path ...]", "Validate profile files for authoring errors"],
            ["check-terminal", "Show the color profile rako will render with"],
            ["summon <url>", "Summon profile(s) from a URL"],
            ["spec list", "Show available specs"],
            ["spec <name>", "Equip a spec's profiles; stash the rest"],
            ["stash <name>", "Stash a spec's profiles to the inventory"],
            ["strip", "Move all equipped profiles to the inventory"],
            ["restore-bootstrap", "Restore any missing bootstrap files"],
            ["refresh-bootstrap", "Offer to replace shipped files that differ (yours to trash/)"],
            ["purge <name>", "Remove profiles or config (try 'purge -i')"],
            ["version", "Show version information"],
            ["help", "Show this help message"],
            ["open <path/url>", "Open a file, dir, or URL with the OS default"],
        ]),
    );
    // Flags that launch the TUI rather than name a command, so they have no
    // row above.
    println!("\nFlags: rako [flags]\n");
    table(
        &mut out,
        &["Flag", "Description"],
        &rows(&[
            ["--glassroot", "Kiosk mode: only the equipped profiles, nothing else"],
            ["--cwd-file <path>", "Write the directory rako ends in to <path>, a cwd.* file in rako's folder"],
        ]),
    );
}

/// Keeps stdout a pure listing for pipes and AI agents: log output goes to
/// the usual log file, or nowhere. The file stays open for the rest of this
/// short-lived CLI process.
fn quiet_logs() {
    let Ok(config_dir) = lair::config_dir() else { return };
    // Never creates the directory; the log file outlives the handle.
    if let Ok(file) = Lair::open(&config_dir).and_then(|home| home.open_log()) {
        lair::log_to(file);
    }
}

/// Loads rako's configuration for a CLI command: from the config folder, for
/// this machine, with the profile RAKO_PROFILE asks for.
fn load_config() -> Result<ConfigBundle, String> {
    let config_dir = lair::config_dir().map_err(|e| format!("could not resolve a config directory: {e}"))?;
    let wanted = std::env::var("RAKO_PROFILE").unwrap_or_default();
    lair::load_config(&config_dir, host::targets(), &wanted).map_err(|e| e.to_string())
}

/// Asks the user to confirm an action.
pub(crate) fn confirm_action(prompt: &str) -> bool {
    confirm_with(&mut std::io::stdin().lock(), &mut std::io::stdout(), prompt)
}

/// confirm_action on the given input and output: y or yes, in any case, is
/// yes; anything else, a failed read or the end of the input is no.
pub(crate) fn confirm_with(input: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> bool {
    let _ = write!(out, "{prompt} [y/N]: ");
    let _ = out.flush();
    let mut response = String::new();
    if input.read_line(&mut response).is_err() {
        return false;
    }
    matches!(response.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Processes the 'rako summon <url>' command. Returns the process exit code.
fn handle_summon_command(args: &[String]) -> i32 {
    if args.len() < 3 {
        print_summon_usage();
        return 1;
    }
    let config_dir = match lair::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    quiet_logs();

    let (rest, show) = take_flag(&args[2..], "--show");
    let pins = match parse_summon_args(&rest) {
        Ok(pins) => pins,
        Err(e) => {
            eprintln!("Error: {e}\n");
            print_summon_usage();
            return 1;
        }
    };
    log::info!("Attempting to summon profile from: {}", pins.source);

    let mut summoner = summon::Summoner::new(&config_dir);
    summoner.sha256 = pins.sha;
    summoner.rev = pins.rev;
    summoner.show = show;
    if let Err(e) = summoner.summon(&pins.source) {
        log::warn!("Summon failed: {e}");
        eprintln!("Summon failed: {e}");
        return 1;
    }
    println!("\n✓ Summon complete");
    0
}

/// Removes every plain occurrence of flag from args and reports whether
/// there was one.
fn take_flag(args: &[String], flag: &str) -> (Vec<String>, bool) {
    let rest: Vec<String> = args.iter().filter(|a| *a != flag).cloned().collect();
    let found = rest.len() != args.len();
    (rest, found)
}

/// What followed "rako summon": the source and the optional verification pins.
#[derive(Debug, Default, PartialEq, Eq)]
struct SummonArgs {
    source: String,
    sha: String,
    rev: String,
}

/// Extracts the source URL and the optional verification pins from
/// everything after "rako summon". Flags may appear before or after the URL,
/// in --flag value or --flag=value form.
fn parse_summon_args(args: &[String]) -> Result<SummonArgs, String> {
    let mut out = SummonArgs::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut flag_value = |name: &str| -> Option<Result<String, String>> {
            if a == name {
                i += 1;
                return Some(args.get(i).cloned().ok_or(format!("{name} requires a value")));
            }
            a.strip_prefix(&format!("{name}=")).map(|v| Ok(v.to_string()))
        };
        if let Some(v) = flag_value("--sha256") {
            out.sha = v?;
        } else if let Some(v) = flag_value("--rev") {
            out.rev = v?;
        } else if a.starts_with('-') {
            return Err(format!("unknown flag: {a}"));
        } else if !out.source.is_empty() {
            return Err(format!(
                "more than one source URL given ({} and {})",
                crate::text::quote(&out.source),
                crate::text::quote(a)
            ));
        } else {
            out.source = a.clone();
        }
        i += 1;
    }
    if out.source.is_empty() {
        return Err("no source URL given".to_string());
    }
    // Only full-length pins verify anything: a truncated hash weakens the
    // check, and branch/tag names are mutable. Reject both loudly.
    if !out.sha.is_empty() && !crate::summon::is_hex_string(&out.sha, 64) {
        return Err(format!(
            "--sha256 must be the full 64-character hex digest (got {} characters)",
            out.sha.len()
        ));
    }
    if !out.rev.is_empty() && !crate::summon::is_hex_string(&out.rev, 40) {
        return Err(
            "--rev must be a full 40-character commit hash; branch and tag names are mutable and verify nothing"
                .to_string(),
        );
    }
    Ok(out)
}

fn print_summon_usage() {
    eprint!(
        "Usage: rako summon <url|folder> [--sha256 <hex64> | --rev <commit40>] [--show]

A summoned profile replaces the copy you have, equipped or in the inventory;
a new one is equipped, or goes to ~/.config/rako/inventory/ once 9 are.
Only files at the top level of the folder or repo are summoned.
Pins verify that what arrived is what the author published;
without one, rako warns and proceeds unverified. An unencrypted
address (http://, git://) must be pinned.
--show lists every command a profile holds before you confirm it.

Examples:
  # Summon a single profile file (pin with its sha256):
  rako summon https://example.com/deck.profile.toml --sha256 9f2a...

  # Summon from a git repository (pin with a full commit hash):
  rako summon git@github.com:user/repo.git --rev 3f81c2d...
  rako summon https://github.com/user/repo.git

  # Summon the profiles you're writing, with their assets (no pins):
  rako summon .
"
    );
}

/// Restores every embedded bootstrap file that is missing from the config
/// dir (the core deck, starter decks like ssh-101, themes, and specs) without
/// ever overwriting an existing file. It is the way back after files have
/// been stashed or deleted; the rescue grid offers it as a cell. Returns the
/// process exit code.
fn handle_restore_bootstrap_command() -> i32 {
    quiet_logs(); // keep the internal bootstrap log lines out of the user's terminal
    let config_dir = match lair::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    let (restored, result) = lair::restore_bootstrap(&config_dir);
    if let Err(e) = result {
        eprintln!("restore-bootstrap failed: {e}");
        return 1;
    }
    if restored.is_empty() {
        println!("All bootstrap files present — nothing to restore.");
        return 0;
    }
    println!("✓ Restored {} file(s) to {}:", restored.len(), config_dir.display());
    for f in restored {
        println!("  {f}");
    }
    0
}

/// rako agents prints a brief for AI agents and scripts: how to drive the
/// deck through ls, explain and run. Static, so it can live in AGENTS.md.
const AGENTS_BRIEF: &str = include_str!("agents_brief.md");

fn handle_agents_command(args: &[String]) -> i32 {
    if args.len() > 2 {
        eprintln!("Usage: rako agents");
        return 1;
    }
    print!("{AGENTS_BRIEF}");
    0
}

/// Processes 'rako check-terminal': reports the color profile rako will
/// render with.
fn handle_check_terminal_command() -> i32 {
    let profile = host::color_profile();
    println!("Detected color profile: {}", profile.name());
    if profile == ColorProfile::TrueColor {
        println!("✓ Full color — rako's theme colors render as authored.");
    } else {
        println!("⚠ Not truecolor — rako's hex theme colors are being");
        println!("  approximated to the nearest color this terminal supports.");
    }
    let env_or_unset = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or("(not set)".into());
    println!("\n  TERM={}", env_or_unset("TERM"));
    println!("  COLORTERM={}", env_or_unset("COLORTERM"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_arguments_means_the_tui() {
        assert_eq!(handle_cli(&args(&["rako"])), None);
    }

    // check works in rako's folder only when given no paths.
    #[test]
    fn works_in_folder_rule() {
        assert!(works_in_folder(&args(&["rako", "ls"])));
        assert!(works_in_folder(&args(&["rako", "check"])));
        assert!(!works_in_folder(&args(&["rako", "check", "deck.profile.toml"])));
        for free in ["version", "help", "open", "check-terminal", "agents", "run-lua"] {
            assert!(!works_in_folder(&args(&["rako", free])), "{free}");
        }
    }

    #[test]
    fn summon_args() {
        let sha = "a".repeat(64);
        let rev = "b".repeat(40);
        let parse = |list: &[&str]| parse_summon_args(&args(list));
        assert_eq!(parse(&["url"]).unwrap(), SummonArgs { source: "url".into(), ..Default::default() });
        assert_eq!(
            parse(&["--sha256", &sha, "url"]).unwrap(),
            SummonArgs { source: "url".into(), sha: sha.clone(), rev: String::new() }
        );
        assert_eq!(parse(&["url", &format!("--rev={rev}")]).unwrap().rev, rev);
        for (list, want) in [
            (vec![], "no source URL given"),
            (vec!["a", "b"], "more than one source URL given (\"a\" and \"b\")"),
            (vec!["url", "--sha256"], "--sha256 requires a value"),
            (vec!["url", "--frob"], "unknown flag: --frob"),
            (vec!["url", "--sha256", "abc"], "--sha256 must be the full 64-character hex digest (got 3 characters)"),
            (vec!["url", "--rev", "main"], "--rev must be a full 40-character commit hash"),
        ] {
            let err = parse(&list).unwrap_err();
            assert!(err.contains(want), "{list:?}: {err}");
        }
        assert_eq!(take_flag(&args(&["a", "--show", "b"]), "--show"), (args(&["a", "b"]), true));
        assert_eq!(take_flag(&args(&["a"]), "--show"), (args(&["a"]), false));
    }

    #[test]
    fn the_brief_names_rako() {
        assert!(AGENTS_BRIEF.starts_with("## rako: this machine's command deck"));
        assert!(!AGENTS_BRIEF.contains("drako"));
    }
}
