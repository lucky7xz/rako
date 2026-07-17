//! Command execution: selection resolution, shell construction, run modes.
//! Mirrors drako's internal/core/commands.go and execplan.go.

use std::io::Write;

use crate::config::{Command, CommandItem, Config};

/// What run_command should do with a selection.
#[derive(Debug, Clone, PartialEq)]
pub enum ExecPlan {
    /// Run the command string through the configured shell.
    Shell { shell: String, command_str: String, auto_close: bool, debug: bool },
    /// Run a bare binary (no shell) — the PATH fallback for selections that
    /// match no configured cell.
    Direct { path: String },
    /// A configured cell with no command string (e.g. no variant for this
    /// platform); inform the user, never fall through to PATH.
    NoCommand,
    /// Matches nothing: no cell, no binary in PATH.
    NotFound,
}

/// Find the matching top-level command or nested item by name. If an item
/// matches, the parent command is also returned.
pub fn find_command_by_name<'a>(
    cfg: &'a Config,
    name: &str,
) -> Option<(&'a Command, Option<&'a CommandItem>)> {
    for c in &cfg.commands {
        if c.name == name {
            return Some((c, None));
        }
        for item in &c.items {
            if item.name == name {
                return Some((c, Some(item)));
            }
        }
    }
    None
}

/// Resolve `selected` against the config: a top-level command or dropdown
/// item runs via the shell with its own flag overrides; a matched cell
/// without a command string is a dead end by design; anything unmatched
/// falls back to a PATH lookup (injected so resolution stays testable).
pub fn build_exec_plan(
    cfg: &Config,
    selected: &str,
    look_path: impl Fn(&str) -> Option<String>,
) -> ExecPlan {
    if let Some((parent, item)) = find_command_by_name(cfg, selected) {
        let (command_str, auto_close, debug) = match item {
            Some(item) => (&item.command, item.auto_close_execution, item.debug_execution),
            None => (&parent.command, parent.auto_close_execution, parent.debug_execution),
        };
        if command_str.is_empty() {
            return ExecPlan::NoCommand;
        }
        return ExecPlan::Shell {
            shell: cfg.default_shell.clone(),
            command_str: command_str.clone(),
            auto_close: auto_close.unwrap_or(true),
            debug: debug.unwrap_or(false),
        };
    }
    match look_path(selected) {
        Some(path) => ExecPlan::Direct { path },
        None => ExecPlan::NotFound,
    }
}

/// The (program, args) invocation for a shell and command string. The whole
/// command string is passed as ONE argument; the shell parses it. bash/zsh
/// run as login shells.
pub fn shell_invocation(shell: &str, command_str: &str) -> (String, Vec<String>) {
    let s = command_str.to_string();
    match shell {
        "bash" => ("bash".into(), vec!["-lc".into(), s]),
        "sh" => ("sh".into(), vec!["-c".into(), s]),
        "zsh" => ("zsh".into(), vec!["-lc".into(), s]),
        "fish" => ("fish".into(), vec!["-c".into(), s]),
        "pwsh" => ("pwsh".into(), vec!["-NoLogo".into(), "-NoProfile".into(), "-Command".into(), s]),
        // powershell.exe 5.1 ships with Windows; pwsh (7+) must be installed.
        "powershell" | "powershell.exe" => {
            ("powershell".into(), vec!["-NoLogo".into(), "-NoProfile".into(), "-Command".into(), s])
        }
        "cmd" | "cmd.exe" => ("cmd".into(), vec!["/C".into(), s]),
        _ => shell_invocation(fallback_shell(), command_str),
    }
}

/// The shell for unknown/empty shell settings.
pub fn fallback_shell() -> &'static str {
    if cfg!(target_os = "windows") { "powershell" } else { "bash" }
}

/// Whether `name` resolves to an executable on PATH.
pub fn look_path(name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path.metadata().map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    path.is_file()
}

/// Print msg and block until any keypress (raw mode; falls back to a line
/// read). The "press any key" beat between TUI sessions.
pub fn pause(msg: &str) {
    if !msg.is_empty() {
        print!("{msg}");
        let _ = std::io::stdout().flush();
    }
    if crossterm::terminal::enable_raw_mode().is_ok() {
        let _ = crossterm::event::read();
        let _ = crossterm::terminal::disable_raw_mode();
    } else {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

/// Find the selected command in the config and execute it. `active_profile`
/// is exported to the child as RAKO_PROFILE.
pub fn run_command(cfg: &Config, selected: &str, active_profile: &str) {
    let plan = build_exec_plan(cfg, selected, look_path);

    match &plan {
        ExecPlan::NoCommand => {
            log::info!("No command configured for: {selected}");
            println!("\n--- No Command Configured ---");
            println!("Command: '{selected}'");
            pause("\nPress any key to return to the application.");
            return;
        }
        ExecPlan::NotFound => {
            log::info!("Executable not found in PATH: {selected}");
            return;
        }
        _ => {}
    }

    // Sanitize the child environment: the whitelist (if configured) restricts
    // what commands inherit; rako's own RAKO_PROFILE is always present.
    let base: Vec<(String, String)> = std::env::vars().collect();
    let env = super::env::command_env(&base, &cfg.env_whitelist, active_profile);

    let (program, args, auto_close, debug) = match plan {
        ExecPlan::Shell { shell, command_str, auto_close, debug } => {
            let (program, args) = shell_invocation(&shell, &command_str);
            (program, args, auto_close, debug)
        }
        ExecPlan::Direct { path } => (path, Vec::new(), true, false),
        _ => unreachable!(),
    };

    super::history::log_execution(
        selected,
        &std::iter::once(program.clone()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" "),
    );

    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args).env_clear().envs(env);

    if debug {
        // Debug: capture combined output and pause.
        println!("\n--- Command Output ---");
        println!("Command: '{selected}'\n");
        match cmd.output() {
            Ok(out) => {
                let mut stdout = std::io::stdout();
                let _ = stdout.write_all(&out.stdout);
                let _ = stdout.write_all(&out.stderr);
                if !out.status.success() {
                    println!("\n--- Command Failed ---");
                    println!("Error: {}", out.status);
                }
            }
            Err(e) => {
                println!("\n--- Command Failed ---");
                println!("Error: {e}");
            }
        }
        pause("\nPress any key to return to the application.");
        return;
    }

    // Live: stream I/O directly to the terminal.
    let failed = match cmd.status() {
        Ok(status) if status.success() => None,
        Ok(status) => Some(status.to_string()),
        Err(e) => Some(e.to_string()),
    };
    if let Some(err) = failed {
        println!("\n--- Command Failed ---");
        println!("Command: '{selected}'");
        println!("Error: {err}");
        pause("\nPress any key to return to the application.");
        return;
    }

    // If we shouldn't auto-close after success, pause so the user can read.
    if !auto_close {
        println!("\n--- Command Finished ---");
        println!("Command: '{selected}'");
        pause("\nPress any key to return to the application.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with(commands: Vec<Command>) -> Config {
        Config { default_shell: "bash".into(), commands, ..Default::default() }
    }

    fn no_path(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn shell_invocations_match_drako() {
        assert_eq!(shell_invocation("bash", "x"), ("bash".into(), vec!["-lc".into(), "x".into()]));
        assert_eq!(shell_invocation("sh", "x"), ("sh".into(), vec!["-c".into(), "x".into()]));
        assert_eq!(shell_invocation("zsh", "x"), ("zsh".into(), vec!["-lc".into(), "x".into()]));
        assert_eq!(shell_invocation("fish", "x"), ("fish".into(), vec!["-c".into(), "x".into()]));
        assert_eq!(
            shell_invocation("pwsh", "x"),
            ("pwsh".into(), vec!["-NoLogo".into(), "-NoProfile".into(), "-Command".into(), "x".into()])
        );
        assert_eq!(
            shell_invocation("powershell.exe", "x").0,
            "powershell".to_string()
        );
        assert_eq!(shell_invocation("cmd", "x"), ("cmd".into(), vec!["/C".into(), "x".into()]));
        // Unknown falls back to the platform shell.
        assert_eq!(shell_invocation("mystery", "x").0, fallback_shell().to_string());
    }

    #[test]
    fn plan_matches_cell_then_item_then_path_then_nothing() {
        let cfg = cfg_with(vec![Command {
            name: "cell".into(),
            command: "run-cell".into(),
            auto_close_execution: Some(false),
            items: vec![CommandItem {
                name: "item".into(),
                command: "run-item".into(),
                debug_execution: Some(true),
                ..Default::default()
            }],
            ..Default::default()
        }]);

        assert_eq!(
            build_exec_plan(&cfg, "cell", no_path),
            ExecPlan::Shell { shell: "bash".into(), command_str: "run-cell".into(), auto_close: false, debug: false }
        );
        // Item overrides parent flags; parent's auto_close=false is NOT inherited.
        assert_eq!(
            build_exec_plan(&cfg, "item", no_path),
            ExecPlan::Shell { shell: "bash".into(), command_str: "run-item".into(), auto_close: true, debug: true }
        );
        assert_eq!(
            build_exec_plan(&cfg, "elsewhere", |_| Some("/bin/elsewhere".into())),
            ExecPlan::Direct { path: "/bin/elsewhere".into() }
        );
        assert_eq!(build_exec_plan(&cfg, "ghost", no_path), ExecPlan::NotFound);
    }

    #[test]
    fn matched_cell_without_command_never_falls_through() {
        let cfg = cfg_with(vec![Command { name: "empty".into(), ..Default::default() }]);
        // Even with a PATH hit available, a matched empty cell is a dead end.
        assert_eq!(build_exec_plan(&cfg, "empty", |_| Some("/bin/empty".into())), ExecPlan::NoCommand);
    }
}
