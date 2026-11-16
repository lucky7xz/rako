/// Every shell name a deck or config.toml may ask for, sorted, with the
/// arguments that make it run one command. The single list: shell_argv runs
/// from it and rako check reads it (known_shell).
const SHELLS: &[(&str, &[&str])] = &[
    ("bash", &["bash", "-lc"]),
    ("cmd", &["cmd", "/C"]),
    ("cmd.exe", &["cmd", "/C"]),
    ("fish", &["fish", "-c"]),
    // powershell.exe 5.1 ships with Windows; pwsh (7+) must be installed.
    ("powershell", &["powershell", "-NoLogo", "-NoProfile", "-Command"]),
    ("powershell.exe", &["powershell", "-NoLogo", "-NoProfile", "-Command"]),
    ("pwsh", &["pwsh", "-NoLogo", "-NoProfile", "-Command"]),
    ("sh", &["sh", "-c"]),
    ("zsh", &["zsh", "-lc"]),
];

fn args_of(shell: &str) -> Option<&'static [&'static str]> {
    SHELLS.iter().find(|(name, _)| *name == shell).map(|(_, args)| *args)
}

/// The command line that runs command under the configured shell, for single
/// runs and batch cells alike; unknown names get the platform default.
pub fn shell_argv(shell: &str, command: &str) -> Vec<String> {
    let args = args_of(shell).or_else(|| args_of(fallback_shell())).unwrap_or(&["sh", "-c"]);
    args.iter().map(|a| a.to_string()).chain([command.to_string()]).collect()
}

/// Reports whether name is a shell rako can run cells in. Any other name runs
/// them in fallback_shell instead.
pub fn known_shell(name: &str) -> bool {
    args_of(name).is_some()
}

/// Every name known_shell accepts, sorted.
pub fn shell_names() -> Vec<&'static str> {
    SHELLS.iter().map(|(name, _)| *name).collect()
}

/// The shell an unknown name runs in on this platform.
pub fn fallback_shell() -> &'static str {
    fallback_for(cfg!(windows))
}

fn fallback_for(windows: bool) -> &'static str {
    if windows { "powershell" } else { "bash" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_per_shell() {
        for (shell, want) in [
            ("bash", vec!["bash", "-lc", "echo hi"]),
            ("sh", vec!["sh", "-c", "echo hi"]),
            ("zsh", vec!["zsh", "-lc", "echo hi"]),
            ("fish", vec!["fish", "-c", "echo hi"]),
            ("pwsh", vec!["pwsh", "-NoLogo", "-NoProfile", "-Command", "echo hi"]),
            ("powershell", vec!["powershell", "-NoLogo", "-NoProfile", "-Command", "echo hi"]),
            ("powershell.exe", vec!["powershell", "-NoLogo", "-NoProfile", "-Command", "echo hi"]),
            ("cmd", vec!["cmd", "/C", "echo hi"]),
        ] {
            assert_eq!(shell_argv(shell, "echo hi"), want, "{shell}");
        }
    }

    #[test]
    fn fallback() {
        assert_eq!(fallback_for(true), "powershell");
        assert_eq!(fallback_for(false), "bash");
        assert_eq!(shell_argv("zhs", "x")[0], fallback_shell(), "an unknown name runs in the fallback");
    }

    // One list: every shell check accepts is one shell_argv runs as itself.
    #[test]
    fn known_shells_run_as_themselves() {
        let names = shell_names();
        assert!(names.is_sorted());
        for name in names {
            let argv = shell_argv(name, "echo hi");
            assert!(known_shell(name) && argv.last().unwrap() == "echo hi" && name.starts_with(&argv[0]), "{argv:?}");
        }
        assert!(!known_shell("zhs"), "zhs is a typo, not a shell");
    }
}
