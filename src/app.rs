//! Starting rako and acting on what the TUI asks for: the lap loop and the
//! start-up wiring.

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::mpsc;

use crate::host;
use crate::lair::{self, Lair};
use crate::launch::Plan;
use crate::multiplex::{self, Command};
use crate::proc::{self, RunError, Tool};
use crate::tui::{self, Action, DetailState, Msg, Outcome, Session, Setup};
use crate::{cli, text::quote};

/// Wires everything together. It keeps the program running so that after a
/// command finishes we jump back into the TUI without losing state or the
/// screen layout. It returns the process exit code; main is the only caller
/// of exit.
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    // TUI-specific flags short-circuit the CLI handler entirely.
    let glassroot = args.iter().any(|a| a == "--glassroot");
    // A child cannot change its parent's directory; a shell wrapper reads
    // this file and cds. The caller owns the file, so two rakos never share
    // one.
    let cwd_file = cwd_file_arg(&args);

    // If not in TUI mode, try to handle as a CLI command.
    if !glassroot
        && cwd_file.is_none()
        && let Some(code) = cli::handle_cli(&args)
    {
        return code;
    }
    let Some(arg) = cwd_file else { return run_tui(glassroot) };
    let config_dir = match lair::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    // The file is written in rako's folder only, so a wrong name is refused
    // now, not after a session.
    let name = match lair::cwd_name(&config_dir, &arg) {
        Ok(name) => name,
        Err(e) => {
            eprintln!("rako: {e}");
            return 1;
        }
    };
    let code = run_tui(glassroot);
    write_cwd_file(&config_dir, &name);
    code
}

fn run_tui(glassroot: bool) -> i32 {
    let config_dir = match lair::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    // The TUI starts only on a layout rako supports, like every command that
    // works in rako's folder.
    if let Err(e) = lair::check_layout(&config_dir) {
        eprintln!("{e}");
        return 1;
    }
    // One handle on the config directory for the whole process.
    let home = match Lair::create(&config_dir) {
        Ok(home) => home,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };

    // Each lap throws the model away so a launched command gets a clean
    // terminal, so where the cursor was has to be handed forward explicitly.
    // The default restores nothing, which is what the first lap wants.
    let mut session = Session::default();

    // A log that cannot be opened is no reason to lock the user out: run
    // without one, as the CLI does, and say so on screen.
    match home.open_log() {
        Ok(file) => lair::log_to(file),
        Err(e) => session.notices.push(no_log_notice(&lair::log_file(&config_dir), &e.to_string())),
    }
    proc::watch_signals();

    // What the TUI is told at each lap; it looks none of it up for itself.
    let setup = Setup {
        config_dir: config_dir.clone(),
        targets: host::targets().to_vec(),
        profile: std::env::var("RAKO_PROFILE").unwrap_or_default(),
        glassroot,
    };

    // One watcher for the process; between laps the config is re-read anyway.
    let (changed, changes) = mpsc::channel();
    let mut watcher = None;

    loop {
        let mut model = tui::initial_model(setup.clone(), session);
        let out = model.outcome();
        if out.action == Action::Quit {
            // e.g. glassroot with a broken profile: fail before the TUI starts
            if !out.message.is_empty() {
                eprintln!("{}", out.message);
            }
            return out.exit_code;
        }

        // Watch only after the first model: on a first launch it writes the
        // bootstrap files, and rako's own writes are no reason to reload.
        if watcher.is_none() {
            let tx = changed.clone();
            watcher = match lair::watch(&config_dir, move |path| {
                let _ = tx.send(Msg::ConfigChanged(path));
            }) {
                Ok(w) => Some(Some(w)),
                Err(e) => {
                    log::warn!("Failed to watch config directory: {e}");
                    Some(None)
                }
            };
        }
        // A change that landed between laps has been read already.
        while changes.try_recv().is_ok() {}

        if let Err(e) = tui::run(&mut model, &changes) {
            if !std::io::stdin().is_terminal() {
                eprintln!("rako needs a terminal for its screen. Without one, use: rako ls, rako run <cell>.");
            } else {
                eprintln!("Alas, there's been an error: {e}");
            }
            return 1;
        }

        session = model.session();
        let out = model.outcome();
        match out.action {
            Action::Quit => return out.exit_code,
            Action::Batch => {
                run_batch(&home, &out);
                clear_screen();
            }
            Action::Run => {
                // Internal "rako …" cells are dispatched here, at the layer
                // that may wire cli and proc together; everything else is an
                // ordinary run.
                let Some(plan) = out.plans.first() else { continue };
                if plan.name.starts_with("rako purge") {
                    if run_internal_purge(&plan.name) {
                        return 0; // a successful purge ends the session
                    }
                } else if plan.name.starts_with("rako open") {
                    cli::handle_open_command(&plan.name);
                } else if let Some(code) = run_plan(&home, plan, pause) {
                    return code;
                }
                clear_screen();
            }
            Action::Resume => {}
        }
    }
}

/// What the user is told when rako runs without its log.
fn no_log_notice(path: &Path, err: &str) -> DetailState {
    DetailState {
        title: "Running without a log".into(),
        key_label: "Reason".into(),
        value: err.to_string(),
        description: "rako could not open its log file, so nothing is logged in this session. Everything else works as usual.\n\n\
A common cause: the log file is a link that leaves rako's folder. rako does not write through links.\n\n\
Press any key to dismiss."
            .into(),
        meta: vec![("Log file".into(), path.display().to_string())],
        ..DetailState::default()
    }
}

/// Resets the terminal between a finished command and the TUI's return.
/// Windows has no `clear`; `cls` is a cmd built-in.
fn clear_screen() {
    let mut cmd = if cfg!(windows) { Tool::CMD.command(["/c", "cls"]) } else { Tool::CLEAR.command([""; 0]) };
    let _ = cmd.status();
}

/// Launches every marked cell together in a multiplexer. The heavy lifting
/// (layout, quoting, which backend) lives in multiplex; this is resolution
/// and handoff, mirroring the single-run dispatch.
fn run_batch(home: &Lair, out: &Outcome) {
    // Neither multiplexer rako drives has a Windows build worth shipping on.
    if cfg!(windows) {
        println!("Batch launch needs tmux or herdr and is not available on Windows yet.");
        pause("\nPress any key to return to the application.");
        return;
    }
    let cmds = batch_commands(&out.plans);
    if cmds.is_empty() {
        return;
    }
    let backend = match multiplex::resolve(out.force_tmux, &multiplex::os_env()) {
        Ok(backend) => backend,
        Err(e) => {
            eprintln!("{e}");
            pause("\nPress any key to return to the application.");
            return;
        }
    };
    // The layout chosen in the dialog; the default when there was none (a
    // single cell) or a mark no longer resolved above.
    let tabs = if out.tabs.is_empty() || cmds.len() != out.plans.len() {
        multiplex::distribute(cmds.len(), multiplex::min_tabs(cmds.len()))
    } else {
        out.tabs.clone()
    };
    for c in &cmds {
        home.log_execution(&c.name, &format!("batch: {}", c.argv.join(" ")));
    }

    let (session, result) = multiplex::start(backend.as_ref(), &cmds, &tabs);
    if let Err(e) = &result {
        eprintln!("batch launch failed: {e}");
    }
    if session.is_empty() {
        // No folder, nothing launched.
        pause("\nPress any key to return to rako.");
        return;
    }
    // A session rako made outside tmux outlives a detach, and a launch that
    // broke after creating it; its cells may be running, so say how to get
    // back. "=": the exact name, no prefix match.
    let left = backend.makes_own_session()
        && Tool::TMUX
            .command(["has-session", "-t", &format!("={session}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    if left {
        println!("\nBatch session still running: tmux attach -t {session}");
    }
    if result.is_err() || left {
        pause("\nPress any key to return to rako.");
    }
}

/// Turns the marked entries' plans into cells to launch; one with nothing to
/// run (gone from the config, or no command) is logged and left out.
fn batch_commands(plans: &[Plan]) -> Vec<Command> {
    let mut cmds = Vec::new();
    for plan in plans {
        if !plan.runnable() {
            log::warn!("batch: skipping {} (nothing to run)", quote(&plan.name));
            continue;
        }
        cmds.push(Command {
            name: plan.name.clone(),
            argv: plan.argv.clone(),
            // A debug run always pauses; a pane already shows the output, so it just stays.
            keep_open: !plan.auto_close || plan.debug,
            profile: plan.profile.clone(),
        });
    }
    cmds
}

/// Runs a "rako purge …" cell in-process and reports whether the purge
/// succeeded (after which rako should exit rather than start the TUI again
/// on a config that may no longer exist).
fn run_internal_purge(command: &str) -> bool {
    // Strip "rako purge" to match what the command line would provide.
    let parts: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    if parts.len() < 2 {
        log::warn!("Invalid purge command: {command}");
        return false;
    }
    match cli::execute_purge(&parts[2..]) {
        Ok(()) => {
            print!("\npress any key to exit...");
            pause("");
            true
        }
        Err(e) => {
            if e == cli::PurgeError::Cancelled {
                println!("\nPurge cancelled.");
            } else {
                println!("\nInternal Purge Error: {e}");
            }
            pause("\nPress any key...");
            false
        }
    }
}

/// Accepts both "--cwd-file=PATH" and "--cwd-file PATH". An empty value, or
/// a bare flag at the end, is no flag.
fn cwd_file_arg(args: &[String]) -> Option<String> {
    args.iter()
        .enumerate()
        .find_map(|(i, a)| match a.strip_prefix("--cwd-file=") {
            Some(v) => Some(v.to_string()),
            None if a == "--cwd-file" => args.get(i + 1).cloned(),
            None => None,
        })
        .filter(|v| !v.is_empty())
}

/// Reports the directory rako is ending in, in name in rako's folder. The
/// shell owns the file, so a failure is reported, not fatal: the wrapper
/// then won't cd, so the user is told on stderr.
fn write_cwd_file(config_dir: &Path, name: &str) {
    if let Some(failure) = cwd_file_failure(config_dir, name) {
        eprintln!("{failure}");
    }
}

/// Writes the cwd file; what went wrong, if anything, as the user reads it.
fn cwd_file_failure(config_dir: &Path, name: &str) -> Option<String> {
    let cwd = match host::work_dir() {
        Ok(cwd) => cwd,
        Err(e) => return Some(format!("rako: could not resolve the working directory for --cwd-file: {e}")),
    };
    let err = lair::write_cwd(config_dir, name, &cwd.to_string_lossy()).err()?;
    Some(format!("rako: could not write --cwd-file {name}: {err}"))
}

/// Carries out plan in the terminal the TUI has just left, and pauses for a
/// keypress where the plan or the outcome calls for one.
///
/// The code comes back when rako was told to end (TERM, HUP) while the
/// command ran: the command has ended with it, and rako exits with that code
/// without a pause.
fn run_plan(home: &Lair, plan: &Plan, pause: fn(&str)) -> Option<i32> {
    const BACK: &str = "\nPress any key to return to the application.";
    let selected = &plan.name;
    if !plan.runnable() {
        log::info!("No command configured for: {selected}");
        println!("\n--- No Command Configured ---");
        println!("Command: '{selected}'");
        pause(BACK);
        return None;
    }
    // Log the execution to history.log; best-effort, never blocks the run.
    home.log_execution(selected, &plan.argv.join(" "));

    if plan.debug {
        // Debug: capture combined output and pause.
        let (output, result) = proc::capture(plan);
        if let Err(RunError::ToldToEnd { code }) = result {
            return Some(code);
        }
        println!("\n--- Command Output ---");
        println!("Command: '{selected}'\n");
        print!("{}", String::from_utf8_lossy(&output));
        if let Err(e) = result {
            print!("{}", failed_text(&e));
        }
        pause(BACK);
        return None;
    }

    // Live: the command owns the terminal until it ends.
    match proc::run(plan) {
        Err(RunError::ToldToEnd { code }) => return Some(code),
        Err(e) => {
            print!("{}", failed_text(&e));
            println!("Command: '{selected}'");
            pause(BACK);
        }
        // If we shouldn't auto-close after success, pause so the user can read output.
        Ok(()) if !plan.auto_close => {
            println!("\n--- Command Finished ---");
            println!("Command: '{selected}'");
            pause(BACK);
        }
        Ok(()) => {}
    }
    None
}

/// Says a command failed: with its exit code when it ended with one, as a
/// batch pane does, else with the reason (a signal, a missing shell).
fn failed_text(err: &RunError) -> String {
    match err {
        RunError::Exit(status) if status.code().is_some() => {
            format!("\n--- Command Failed (exit {}) ---\n", status.code().unwrap_or_default())
        }
        other => format!("\n--- Command Failed ---\nError: {other}\n"),
    }
}

/// Prints msg and blocks until any keypress: the "press any key" beat
/// between a finished command and the next TUI session.
fn pause(msg: &str) {
    if !msg.is_empty() {
        print!("{msg}");
    }
    let _ = std::io::stdout().flush();
    wait_for_any_key();
}

/// Waits for any single keypress in raw mode.
fn wait_for_any_key() {
    use crossterm::event::{Event, KeyEventKind, read};
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
    if enable_raw_mode().is_err() {
        // Without raw mode, wait for Enter.
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    // One event is a whole key, so an escape sequence (arrow, Alt+key) can't
    // leave bytes behind for the next TUI to read as keys.
    while let Ok(event) = read() {
        if matches!(event, Event::Key(k) if k.kind != KeyEventKind::Release) {
            break;
        }
    }
    let _ = disable_raw_mode();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::lair::testdir::TestDir;
    use crate::launch::plan_shell;

    fn args(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cwd_file_arg_cases() {
        for (name, list, want) in [
            ("absent", &["rako"][..], None),
            ("equals form", &["rako", "--cwd-file=/tmp/x"], Some("/tmp/x")),
            ("separate form", &["rako", "--cwd-file", "/tmp/x"], Some("/tmp/x")),
            ("alongside glassroot", &["rako", "--glassroot", "--cwd-file=/tmp/x"], Some("/tmp/x")),
            ("empty value is absent", &["rako", "--cwd-file="], None),
            // A trailing bare flag has nothing to consume; treat it as absent
            // rather than reading past the end of the arguments.
            ("trailing bare flag", &["rako", "--cwd-file"], None),
            // The wrapper quotes "$f", so a path with spaces arrives as one arg.
            ("path with spaces", &["rako", "--cwd-file", "/tmp/a b"], Some("/tmp/a b")),
        ] {
            assert_eq!(cwd_file_arg(&args(list)).as_deref(), want, "{name}");
        }
    }

    #[test]
    fn the_cwd_file_is_private_and_holds_the_working_directory() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TestDir::new();
        write_cwd_file(tmp.path(), "cwd.out");
        assert_eq!(tmp.read("cwd.out"), std::env::current_dir().unwrap().to_string_lossy());
        assert_eq!(std::fs::metadata(tmp.join("cwd.out")).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // The shell owns the file; rako refusing to exit over it would be worse
    // than a missing cd, but the failure must reach the user.
    #[test]
    fn an_unwritable_cwd_file_is_survivable_and_said() {
        let tmp = TestDir::new();
        let failure = cwd_file_failure(&tmp.join("no-such-dir"), "cwd.out").expect("a failure");
        assert!(failure.contains("--cwd-file"), "{failure}");
        write_cwd_file(&tmp.join("no-such-dir"), "cwd.out");
    }

    // A plan with nothing to run is logged and left out of a batch; a cell
    // that keeps its output open, or debugs, pauses in its pane.
    #[test]
    fn batch_commands_from_plans() {
        let mut keep = plan_shell("sh", "keep", "true", "work");
        keep.auto_close = false;
        let mut debug = plan_shell("sh", "debug", "true", "work");
        debug.debug = true;
        let plans = [plan_shell("sh", "plain", "echo hi", "work"), plan_shell("sh", "blank", " ", "work"), keep, debug];
        let cmds = batch_commands(&plans);
        assert_eq!(cmds.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["plain", "keep", "debug"]);
        assert_eq!(cmds.iter().map(|c| c.keep_open).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!((cmds[0].argv.join(" "), cmds[0].profile.as_str()), ("sh -c echo hi".to_string(), "work"));
    }

    #[test]
    fn a_failed_command_says_how_it_failed() {
        let exited = std::process::Command::new("sh").args(["-c", "exit 3"]).status().unwrap();
        assert_eq!(failed_text(&RunError::Exit(exited)), "\n--- Command Failed (exit 3) ---\n");
        let killed = std::process::Command::new("sh").args(["-c", "kill -9 $$"]).status().unwrap();
        assert_eq!(failed_text(&RunError::Exit(killed)), "\n--- Command Failed ---\nError: signal: 9\n");
    }

    // A run is written to history.log, and pauses only where it should.
    #[test]
    fn run_plan_logs_and_pauses_where_it_should() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static PAUSES: AtomicUsize = AtomicUsize::new(0);
        fn count(_: &str) {
            PAUSES.fetch_add(1, Ordering::SeqCst);
        }
        let tmp = TestDir::new();
        let home = Lair::open(tmp.path()).unwrap();

        assert_eq!(run_plan(&home, &plan_shell("sh", "ok", "true", ""), count), None);
        assert_eq!(PAUSES.load(Ordering::SeqCst), 0, "a quiet success returns without a pause");
        assert_eq!(run_plan(&home, &plan_shell("sh", "fails", "exit 2", ""), count), None);
        assert_eq!(PAUSES.load(Ordering::SeqCst), 1, "a failure waits so its error stays readable");
        assert_eq!(run_plan(&home, &plan_shell("sh", "blank", " ", ""), count), None);
        assert_eq!(PAUSES.load(Ordering::SeqCst), 2);

        let history = tmp.read("history.log");
        assert!(history.contains("] ok (exec: sh -c true)") && history.contains("] fails (exec: sh -c exit 2)"));
        assert!(!history.contains("blank"), "nothing ran, nothing is logged");
    }
}
