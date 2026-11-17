use std::io::IsTerminal;

/// Says whether the terminal on stdin has gone away (its window closed, its
/// tmux server killed). A hung-up terminal reads as endless end-of-file, so
/// a screen waiting for keys must ask this rather than wait.
#[cfg(unix)]
pub fn hung_up() -> bool {
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use std::os::fd::AsFd;
    let stdin = std::io::stdin();
    let mut fds = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
    match poll(&mut fds, PollTimeout::ZERO) {
        Ok(_) => fds[0]
            .revents()
            .is_some_and(|r| r.intersects(PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL)),
        Err(_) => false,
    }
}

#[cfg(not(unix))]
pub fn hung_up() -> bool {
    false
}

/// How many colours the terminal shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorProfile {
    TrueColor,
    Ansi256,
    Ansi,
    NoColor,
}

impl ColorProfile {
    /// A short, human name for the profile.
    pub fn name(&self) -> &'static str {
        match self {
            ColorProfile::TrueColor => "truecolor",
            ColorProfile::Ansi256 => "256-color",
            ColorProfile::Ansi => "16-color",
            ColorProfile::NoColor => "no-color",
        }
    }
}

/// The colour profile rako renders with: what the terminal says about itself
/// through its environment. Output that is not a terminal has no colour.
pub fn color_profile() -> ColorProfile {
    if !std::io::stdout().is_terminal() {
        return ColorProfile::NoColor;
    }
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    profile_from(&var("TERM"), &var("COLORTERM"), std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()))
}

fn profile_from(term: &str, colorterm: &str, no_color: bool) -> ColorProfile {
    if no_color {
        return ColorProfile::NoColor;
    }
    let term = term.to_lowercase();
    match colorterm.to_lowercase().as_str() {
        "truecolor" | "24bit" => {
            // GNU screen passes COLORTERM through without passing true colour.
            if term.starts_with("screen") && !term.contains("tmux") {
                return ColorProfile::Ansi256;
            }
            return ColorProfile::TrueColor;
        }
        "yes" | "true" => return ColorProfile::Ansi256,
        _ => {}
    }
    match term.as_str() {
        "alacritty" | "contour" | "rio" | "wezterm" | "xterm-ghostty" | "xterm-kitty" => {
            return ColorProfile::TrueColor;
        }
        "linux" | "xterm" => return ColorProfile::Ansi,
        _ => {}
    }
    if term.contains("256color") {
        ColorProfile::Ansi256
    } else if term.contains("color") || term.contains("ansi") {
        ColorProfile::Ansi
    } else {
        ColorProfile::NoColor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_from_the_environment() {
        for (term, colorterm, no_color, want) in [
            ("xterm-256color", "truecolor", false, ColorProfile::TrueColor),
            ("xterm-256color", "24bit", false, ColorProfile::TrueColor),
            ("screen-256color", "truecolor", false, ColorProfile::Ansi256),
            ("tmux-256color", "truecolor", false, ColorProfile::TrueColor),
            ("xterm-256color", "", false, ColorProfile::Ansi256),
            ("xterm-kitty", "", false, ColorProfile::TrueColor),
            ("xterm", "", false, ColorProfile::Ansi),
            ("linux", "", false, ColorProfile::Ansi),
            ("dumb", "", false, ColorProfile::NoColor),
            ("xterm-256color", "truecolor", true, ColorProfile::NoColor),
        ] {
            assert_eq!(profile_from(term, colorterm, no_color), want, "TERM={term} COLORTERM={colorterm}");
        }
        assert_eq!(ColorProfile::Ansi256.name(), "256-color");
    }
}
