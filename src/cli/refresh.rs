//! rako refresh-bootstrap: offer to replace each shipped file the user has in
//! another version; theirs goes to the trash first.

use std::io::{BufRead, Write};
use std::path::Path;

use super::{confirm_with, quiet_logs};
use crate::lair;

/// Asks, file by file, whether to replace what differs from the shipped
/// version. Returns the process exit code.
pub(super) fn handle_refresh_bootstrap_command() -> i32 {
    quiet_logs(); // keep the internal bootstrap log lines out of the user's terminal
    let config_dir = match lair::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    refresh_bootstrap(&config_dir, &mut std::io::stdin().lock(), &mut std::io::stdout())
}

fn refresh_bootstrap(config_dir: &Path, input: &mut dyn BufRead, out: &mut dyn Write) -> i32 {
    let (differ, links) = match lair::differing_bootstrap(config_dir) {
        Ok(found) => found,
        Err(e) if e.is_not_found() => {
            let _ = writeln!(out, "No rako folder yet — nothing to refresh.");
            return 0;
        }
        Err(e) => {
            eprintln!("refresh-bootstrap failed: {e}");
            return 1;
        }
    };
    for f in links {
        let _ = writeln!(out, "{f} is a link, left alone.");
    }
    if differ.is_empty() {
        let _ = writeln!(out, "Every shipped file you have matches this rako — nothing to refresh.");
        return 0;
    }
    let (mut replaced, mut kept) = (0, 0);
    for f in differ {
        if !confirm_with(input, out, &format!("{f} differs from the shipped one. Replace it?")) {
            kept += 1;
            continue;
        }
        if let Err(e) = lair::refresh_bootstrap_file(config_dir, &f) {
            eprintln!("refresh-bootstrap failed: {e}");
            return 1;
        }
        replaced += 1;
    }
    let _ = if replaced > 0 {
        writeln!(out, "replaced {replaced} (yours are in {}), kept {kept}", lair::trash_dir(config_dir).display())
    } else {
        writeln!(out, "replaced 0, kept {kept}")
    };
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::TestDir;

    fn run(dir: &Path, input: &str) -> (i32, String) {
        let mut out = Vec::new();
        let code = refresh_bootstrap(dir, &mut input.as_bytes(), &mut out);
        (code, String::from_utf8(out).unwrap())
    }

    fn fresh() -> (TestDir, std::path::PathBuf) {
        let xdg = TestDir::new();
        let dir = xdg.join("rako");
        lair::restore_bootstrap(&dir).1.unwrap();
        (xdg, dir)
    }

    // One question per file that differs: y replaces it (the user's copy to
    // the trash), anything else keeps it.
    #[test]
    fn asks_per_file() {
        let (_xdg, dir) = fresh();
        let (ssh, tmux) = (dir.join("inventory/ssh-101.profile.toml"), dir.join("inventory/tmux-101.profile.toml"));
        std::fs::write(&ssh, "# mine\n").unwrap();
        std::fs::write(&tmux, "# mine too\n").unwrap();
        let (code, out) = run(&dir, "y\nn\n");
        assert_eq!(code, 0, "{out}");
        for want in [
            "inventory/ssh-101.profile.toml differs from the shipped one. Replace it? [y/N]".to_string(),
            "inventory/tmux-101.profile.toml differs from the shipped one. Replace it? [y/N]".to_string(),
            format!("replaced 1 (yours are in {}), kept 1", dir.join("trash").display()),
        ] {
            assert!(out.contains(&want), "output lacks {want:?}:\n{out}");
        }
        assert_ne!(std::fs::read_to_string(&ssh).unwrap(), "# mine\n", "ssh-101 was not replaced");
        assert_eq!(std::fs::read_to_string(&tmux).unwrap(), "# mine too\n", "tmux-101 was replaced although the answer was n");
    }

    // Nothing differs: one line, no questions.
    #[test]
    fn nothing_to_do() {
        let (_xdg, dir) = fresh();
        let (code, out) = run(&dir, "");
        assert!(code == 0 && out.contains("nothing to refresh") && !out.contains("[y/N]"), "exit {code}, output:\n{out}");
    }

    // Before rako's first run there is no folder: nothing to refresh, no error.
    #[test]
    fn before_first_run() {
        let xdg = TestDir::new();
        let (code, out) = run(&xdg.join("rako"), "");
        assert!(code == 0 && out.contains("No rako folder yet"), "exit {code}, output:\n{out}");
    }
}
