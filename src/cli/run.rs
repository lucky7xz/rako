//! rako run executes one grid cell from the shell, addressed the way rako ls
//! prints it. Cells marked danger never run this way: only the grid runs them.

use super::explain::{CellTarget, lookup_cell};
use super::{load_config, quiet_logs};
use crate::lair::{self, ConfigBundle, Lair};
use crate::launch::{self, Plan};
use crate::settings::{self, Config};
use crate::{proc, text::quote};

/// rako run's own failure code, kept apart from the command's codes the way
/// timeout(1) and env(1) do it.
const EXIT_RUN_FAILED: i32 = 125;

/// Processes 'rako run [profile:]<addr>': the command's exit code when it
/// ran, EXIT_RUN_FAILED with a message on stderr when rako refused.
pub(super) fn handle_run_command(args: &[String]) -> i32 {
    let [reference] = &args[2..] else {
        eprint!(
            "rako run: usage: rako run [profile:]<addr>\nOne cell per run. rako ls lists addresses; rako explain shows a cell.\n"
        );
        return EXIT_RUN_FAILED;
    };
    quiet_logs();
    let refused = |e: String| {
        eprintln!("rako run: {e}");
        EXIT_RUN_FAILED
    };
    let bundle = match load_config() {
        Ok(bundle) => bundle,
        Err(e) => return refused(e),
    };
    let (t, cfg) = match resolve_run(&bundle, reference) {
        Ok(resolved) => resolved,
        Err(e) => return refused(e),
    };

    let plan = launch::plan_shell(&cfg.default_shell, t.name(), t.command(), &t.p.name);
    if !plan.runnable() {
        return refused(format!("{} has no command for this platform", quote(&plan.name)));
    }
    log_run(&plan);
    proc::replace(&plan).unwrap_or_else(refused)
}

/// Appends the run to history.log before the command takes over. Like every
/// history line it is best-effort: a failure is logged, never fatal.
fn log_run(plan: &Plan) {
    match lair::config_dir().and_then(|dir| Lair::create(&dir)) {
        Ok(home) => home.log_execution(&plan.name, &plan.argv.join(" ")),
        Err(e) => log::warn!("logging error: {e}"),
    }
}

/// Resolves a reference to its target and the config the TUI would run it
/// with, refusing anything that isn't a single runnable, safe target.
fn resolve_run<'a>(bundle: &'a ConfigBundle, reference: &str) -> Result<(CellTarget<'a>, Config), String> {
    let t = lookup_cell(bundle, reference)?;
    let mut cfg = settings::apply_profile_overlay(&bundle.base, &t.p.profile);
    cfg.apply_defaults();

    if t.item.is_none() && t.cmd.command.is_empty() && !t.cmd.items.is_empty() {
        return Err(format!("cell {0} is a folder; address one of its items (e.g. {0}.1)", t.addr));
    }
    if t.danger {
        return Err(format!("{} ({}) is marked danger; run it from the rako grid", t.addr, t.name()));
    }
    if t.command().is_empty() {
        return Err(format!("{} ({}) has no command for this platform", t.addr, t.name()));
    }
    Ok((t, cfg))
}

#[cfg(test)]
mod tests {
    use super::super::ls::tests::bundle;
    use super::*;

    fn err(bundle: &ConfigBundle, reference: &str) -> String {
        resolve_run(bundle, reference).err().expect(reference)
    }

    #[test]
    fn resolves_a_cell_with_the_config_the_grid_would_use() {
        let mut b = bundle();
        b.base.default_shell = "zsh".into();
        b.profiles[1].profile.shell = Some("fish".into());
        let (t, cfg) = resolve_run(&b, "A0").unwrap();
        assert_eq!((t.name(), t.command(), cfg.default_shell.as_str()), ("Hello", "echo hi", "zsh"));
        let (t, cfg) = resolve_run(&b, "work:B0.1").unwrap();
        assert_eq!((t.name(), t.command(), cfg.default_shell.as_str()), ("first", "echo 1", "fish"));
        assert_eq!(t.p.name, "work", "the cell's own profile is the one exported");
    }

    #[test]
    fn refuses_what_is_not_one_runnable_safe_target() {
        let mut b = bundle();
        assert_eq!(err(&b, "work:B0"), "cell B0 is a folder; address one of its items (e.g. B0.1)");
        assert_eq!(err(&b, "work:B0.2"), "B0.2 (second) has no command for this platform");
        assert!(err(&b, "Q9").contains("no cell Q9"));

        // Cells marked danger never run this way; a danger folder covers its items.
        b.profiles[0].profile.commands[1].danger = true;
        assert_eq!(err(&b, "A0"), "A0 (Hello) is marked danger; run it from the rako grid");
        b.profiles[1].profile.commands[0].danger = true;
        assert_eq!(err(&b, "work:B0.1"), "B0.1 (first) is marked danger; run it from the rako grid");
        b.profiles[1].profile.commands[0].danger = false;
        b.profiles[1].profile.commands[0].items[0].danger = true;
        assert!(err(&b, "work:B0.1").contains("is marked danger"));
    }
}
