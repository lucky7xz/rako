use super::{Backend, Herdr, Tmux};
use crate::proc::{self, Tool};

// The names the backends answer to, and the binaries they need on PATH.
pub(super) const TMUX_MUX: &str = "tmux";
pub(super) const HERDR_MUX: &str = "herdr";

/// What rako can see about the terminal it was started in. It is a value
/// rather than direct environment reads so the whole decision can be
/// exercised without setting environment variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    /// $TMUX: set inside a tmux session.
    pub tmux: String,
    /// $HERDR_ENV: "1" inside a herdr pane, per herdr's own check.
    pub herdr: String,
    /// rako's terminal is a tmux pane, so inside both multiplexers tmux is
    /// the nearer one. os_env only asks tmux when both are set.
    pub in_tmux_pane: bool,
    /// tmux and herdr are on PATH.
    pub has_tmux: bool,
    pub has_herdr: bool,
}

impl Env {
    fn inside_tmux(&self) -> bool {
        !self.tmux.is_empty()
    }

    fn inside_herdr(&self) -> bool {
        self.herdr == "1"
    }
}

/// Reads what resolve needs from the process environment. The variable names
/// live here and nowhere else.
pub fn os_env() -> Env {
    let mut e = Env {
        tmux: std::env::var("TMUX").unwrap_or_default(),
        herdr: std::env::var("HERDR_ENV").unwrap_or_default(),
        in_tmux_pane: false,
        has_tmux: proc::look_path(TMUX_MUX).is_some(),
        has_herdr: proc::look_path(HERDR_MUX).is_some(),
    };
    if e.inside_tmux() && e.inside_herdr() {
        e.in_tmux_pane = tty_is_tmux_pane();
    }
    e
}

/// Reports whether rako's terminal is one of tmux's panes.
#[cfg(unix)]
fn tty_is_tmux_pane() -> bool {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;

    let own = |m: std::fs::Metadata| (m.dev(), m.ino());
    let Ok(stdin) = std::io::stdin().as_fd().try_clone_to_owned() else { return false };
    let Ok(this) = std::fs::File::from(stdin).metadata().map(own) else { return false };
    let Ok(out) = Tool::TMUX.command(["list-panes", "-a", "-F", "#{pane_tty}"]).output() else {
        return false;
    };
    out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .any(|tty| std::fs::metadata(tty).map(own).is_ok_and(|pane| pane == this))
}

#[cfg(not(unix))]
fn tty_is_tmux_pane() -> bool {
    let _ = Tool::TMUX;
    false
}

/// Picks the backend for a batch. By default that is whichever multiplexer
/// rako already runs inside (inside both, the nearer one), so a batch never
/// nests one in the other; and outside both only tmux is reachable, because
/// tmux can build a session from nothing and herdr cannot.
///
/// force_tmux is the one override worth having: from inside herdr, run
/// batches through tmux anyway. Every other preference either matches the
/// default or cannot work at all, which is why this is a bool and not a
/// multiplexer name.
///
/// The error is the message the user sees, so it says what to do about it.
pub fn resolve(force_tmux: bool, env: &Env) -> Result<Box<dyn Backend>, String> {
    if force_tmux {
        if !env.has_tmux {
            return Err("Batch needs tmux installed".to_string());
        }
        return Ok(Box::new(Tmux::new(env.inside_tmux())));
    }
    if env.inside_herdr() && !env.in_tmux_pane && env.has_herdr {
        return Ok(Box::new(Herdr::new()));
    }
    if env.has_tmux {
        return Ok(Box::new(Tmux::new(env.inside_tmux())));
    }
    if env.has_herdr {
        // The binary is there; it is the position that is wrong.
        return Err("Batch needs tmux, or rako running inside herdr".to_string());
    }
    Err("Batch needs tmux or herdr installed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(tmux: &str, herdr: &str, in_tmux_pane: bool, has_tmux: bool, has_herdr: bool) -> Env {
        Env { tmux: tmux.into(), herdr: herdr.into(), in_tmux_pane, has_tmux, has_herdr }
    }

    fn pick(force: bool, e: &Env) -> Result<&'static str, String> {
        resolve(force, e).map(|b| b.name())
    }

    #[test]
    fn resolve_picks_the_multiplexer_rako_is_inside() {
        let s = "/tmp/tmux-1000/default,1,0";
        for (name, force, e, want) in [
            ("outside both: tmux", false, env("", "", false, true, true), Ok("tmux")),
            ("inside herdr: herdr", false, env("", "1", false, true, true), Ok("herdr")),
            ("inside tmux: tmux", false, env(s, "", false, true, true), Ok("tmux")),
            ("inside both, herdr nearer", false, env(s, "1", false, true, true), Ok("herdr")),
            ("inside both, tmux nearer", false, env(s, "1", true, true, true), Ok("tmux")),
            ("inside herdr, forced", true, env("", "1", false, true, true), Ok("tmux")),
            ("forced without tmux", true, env("", "1", false, false, true), Err("Batch needs tmux installed")),
            ("herdr env but no binary", false, env("", "1", false, true, false), Ok("tmux")),
            ("HERDR_ENV other than 1", false, env("", "yes", false, true, true), Ok("tmux")),
            ("nothing installed", false, env("", "", false, false, false), Err("Batch needs tmux or herdr installed")),
            // herdr cannot create a session from outside itself, so the
            // refusal says that rather than "not installed".
            (
                "herdr only, outside it",
                false,
                env("", "", false, false, true),
                Err("Batch needs tmux, or rako running inside herdr"),
            ),
        ] {
            assert_eq!(pick(force, &e), want.map_err(str::to_string), "{name}");
        }
    }
}
