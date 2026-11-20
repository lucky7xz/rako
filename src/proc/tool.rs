use std::fmt;
use std::path::PathBuf;
use std::process::Command;

/// A helper program rako starts for its own purposes. Only this module can
/// name one, so the constants below are the whole list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    name: &'static str,
}

impl Tool {
    // Summoning: git clones repositories, curl downloads single files.
    pub const GIT: Tool = Tool { name: "git" };
    pub const CURL: Tool = Tool { name: "curl" };
    // Batch launch.
    pub const TMUX: Tool = Tool { name: "tmux" };
    pub const HERDR: Tool = Tool { name: "herdr" };
    /// Clearing the screen between a finished command and the TUI.
    pub const CLEAR: Tool = Tool { name: "clear" };
    // Opening a path or URL with the desktop's default application.
    pub const XDG_OPEN: Tool = Tool { name: "xdg-open" };
    pub const OPEN: Tool = Tool { name: "open" };
    // Copying a command to the clipboard.
    pub const WL_COPY: Tool = Tool { name: "wl-copy" };
    pub const XCLIP: Tool = Tool { name: "xclip" };
    pub const XSEL: Tool = Tool { name: "xsel" };
    pub const PBCOPY: Tool = Tool { name: "pbcopy" };
    pub const CLIP_EXE: Tool = Tool { name: "clip.exe" };
    pub const POWERSHELL: Tool = Tool { name: "powershell.exe" };
    /// Windows only: cls to clear the screen, start to open a path.
    pub const CMD: Tool = Tool { name: "cmd" };

    /// Prepares the tool with args. Nothing runs until the caller runs it, so
    /// each caller wires input and output the way its job needs.
    pub fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let mut cmd = Command::new(self.name);
        cmd.args(args);
        cmd
    }

    /// Reports whether the tool is installed.
    pub fn found(&self) -> bool {
        look_path(self.name).is_some()
    }
}

/// The program's name, for messages and logs.
impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// Finds a program on PATH. It starts nothing.
pub fn look_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let candidates: Vec<String> = if cfg!(windows) && !name.contains('.') {
        ["", ".exe", ".cmd", ".bat", ".com"].iter().map(|ext| format!("{name}{ext}")).collect()
    } else {
        vec![name.to_string()]
    };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|dir| candidates.iter().map(move |c| dir.join(c))).find(|p| executable(p))
}

#[cfg(unix)]
fn executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &std::path::Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_command() {
        let cmd = Tool::GIT.command(["clone", "--", "url", "dir"]);
        assert_eq!(cmd.get_program(), "git");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["clone", "--", "url", "dir"]);
        assert_eq!(Tool::GIT.to_string(), "git");
    }

    #[test]
    fn look_path_finds_only_what_is_there() {
        assert!(look_path("").is_none(), "no name names no program");
        assert!(look_path("rako-test-no-such-program").is_none());
        #[cfg(unix)]
        assert!(look_path("sh").is_some());
    }
}
