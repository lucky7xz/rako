//! rako open: open a path or URL with the OS default application.
//! Mirrors drako's cli/open.go.

pub fn handle(args: &[String]) -> i32 {
    let Some(path) = args.get(2) else {
        eprintln!("Usage: rako open <path>");
        return 1;
    };
    if let Err(e) = open_path(path) {
        eprintln!("Error opening '{path}': {e}");
        return 1;
    }
    0
}

/// Expand ~ and open the target with the OS default application
/// (fire-and-forget: the child is not waited on).
pub fn open_path(target: &str) -> Result<(), String> {
    let mut target = target.trim().to_string();
    if target.is_empty() {
        return Err("empty path".into());
    }
    let tilde_prefix = if cfg!(windows) && target.starts_with("~\\") { Some("~\\") } else { None };
    let tilde_prefix = tilde_prefix.or(target.starts_with("~/").then_some("~/"));
    if let Some(prefix) = tilde_prefix
        && let Some(home) = dirs::home_dir()
    {
        target = home.join(&target[prefix.len()..]).to_string_lossy().into_owned();
    }
    open_native(&target)
}

fn open_native(target: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/c", "start", "", target]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(target);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| format!("failed to open '{target}': {e}"))
}

/// Execute the "open" operation from an internal command string of the form
/// "rako open <path>" (rescue-grid cells run this in-process).
pub fn handle_open_command(command: &str) {
    let Some(target) = command.strip_prefix("rako open ") else { return };
    let target = target.trim();
    if let Err(e) = open_path(target) {
        println!("Error opening '{target}': {e}");
    }
}
