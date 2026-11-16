use std::path::PathBuf;
use std::process::Stdio;

use crate::host;
use crate::proc::Tool;

/// Expands the path and opens it using the OS default application.
pub fn open_path(target: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("empty path".to_string());
    }
    // Expand the home directory if present.
    let rest = target.strip_prefix("~/").or_else(|| if cfg!(windows) { target.strip_prefix("~\\") } else { None });
    let target = match (rest, host::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(target),
    };
    open_native(&target.to_string_lossy())
}

/// Opens the URL, file, or directory using the OS default application.
fn open_native(target: &str) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        // 'start' via cmd /c is reliable on Windows.
        Tool::CMD.command(["/c", "start", "", target])
    } else if cfg!(target_os = "macos") {
        Tool::OPEN.command([target])
    } else {
        Tool::XDG_OPEN.command([target])
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| format!("failed to open '{target}': {e}"))
}

/// Executes the "open" operation from an internal command string, of the
/// form "rako open <path>"; everything after the prefix is the path.
pub fn handle_open_command(command: &str) {
    let Some(target) = command.strip_prefix("rako open ") else { return };
    if let Err(e) = open_path(target) {
        println!("Error opening '{}': {e}", target.trim());
    }
}

/// Processes the 'rako open <path>' command from the shell. Returns the
/// process exit code.
pub(super) fn handle_open_cli(args: &[String]) -> i32 {
    let Some(path) = args.get(2) else {
        eprintln!("Usage: rako open <path>");
        return 1;
    };
    match open_path(path) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error opening '{path}': {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_path_is_refused() {
        assert_eq!(open_path("   ").unwrap_err(), "empty path");
    }
}
