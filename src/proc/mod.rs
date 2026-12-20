//! The only place rako starts another program. It starts three kinds: the
//! command a launch::Plan describes (run, capture, replace), the user's own
//! editor (editor), and the helper programs listed in tool.rs. The guard test
//! checks that no other module names std::process::Command.

mod editor;
mod relay;
mod replace;
mod tool;

use std::fmt;
use std::io::Read;
use std::process::{ExitStatus, Stdio};

pub use editor::editor;
pub use relay::{told_to_end, watch_signals};
pub use replace::replace;
pub use tool::{Tool, look_path};
/// What Tool::command builds; named here so its users need not reach for
/// std::process themselves.
pub use std::process::Command;

use crate::launch::{self, Plan};

/// Why a run did not end in success.
#[derive(Debug)]
pub enum RunError {
    /// The plan has no command. Callers ask plan.runnable first; this keeps a
    /// missed check from becoming a crash.
    NothingToRun,
    /// The command never started.
    Start(std::io::Error),
    /// The command ran and did not succeed.
    Exit(ExitStatus),
    /// rako itself was sent TERM or HUP while the command ran. The signal was
    /// passed on and the command has ended; rako is to end too, with code
    /// (128 + the signal's number, as a shell reports a death by signal), and
    /// not go back to the grid.
    ToldToEnd { code: i32 },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::NothingToRun => f.write_str("nothing to run"),
            RunError::Start(e) => write!(f, "{e}"),
            RunError::Exit(status) => write!(f, "{}", describe(*status)),
            RunError::ToldToEnd { .. } => f.write_str("rako was told to end"),
        }
    }
}

/// How a command ended, in words: "exit status 3", "signal: 15".
fn describe(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return format!("signal: {sig}");
        }
    }
    match status.code() {
        Some(code) => format!("exit status {code}"),
        None => "ended abnormally".to_string(),
    }
}

/// Runs plan's command as a child that owns rako's terminal, and waits for it
/// to end.
pub fn run(plan: &Plan) -> Result<(), RunError> {
    if !plan.runnable() {
        return Err(RunError::NothingToRun);
    }
    relay::run_relayed(&mut command(plan))
}

/// Runs plan's command with nothing on screen and returns what it printed,
/// stdout and stderr together, with how it ended. It is how debug_execution
/// runs.
pub fn capture(plan: &Plan) -> (Vec<u8>, Result<(), RunError>) {
    if !plan.runnable() {
        return (Vec::new(), Err(RunError::NothingToRun));
    }
    let (mut reader, writer) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(e) => return (Vec::new(), Err(RunError::Start(e))),
    };
    let mut cmd = command(plan);
    match writer.try_clone() {
        Ok(second) => cmd.stdout(writer).stderr(second),
        Err(e) => return (Vec::new(), Err(RunError::Start(e))),
    };
    cmd.stdin(Stdio::null());
    // The reader sees the end only once every writer is closed: the child's
    // own, and the copies cmd holds until it is dropped.
    let collected = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = reader.read_to_end(&mut output);
        output
    });
    let result = relay::run_relayed(&mut cmd);
    drop(cmd);
    (collected.join().unwrap_or_default(), result)
}

/// Turns a runnable plan into a command with the prepared child environment
/// attached: the same environment for every run mode, debug included.
fn command(plan: &Plan) -> Command {
    let mut cmd = Command::new(&plan.argv[0]);
    pass_args(&mut cmd, &plan.argv);
    cmd.env_clear().envs(launch::env(inherited_env(), &plan.profile));
    cmd
}

/// rako's own environment. A variable that is not valid Unicode cannot be
/// named in a deck and is left out.
fn inherited_env() -> Vec<(String, String)> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

#[cfg(not(windows))]
fn pass_args(cmd: &mut Command, argv: &[String]) {
    cmd.args(&argv[1..]);
}

/// Hands cmd.exe its command verbatim: it doesn't parse the quoting an
/// argument list gets, and /S strips exactly the outer quotes.
#[cfg(windows)]
fn pass_args(cmd: &mut Command, argv: &[String]) {
    use std::os::windows::process::CommandExt;
    if argv.len() == 3 && argv[0] == "cmd" && argv[1] == "/C" {
        cmd.raw_arg(format!("/S /C \"{}\"", argv[2]));
    } else {
        cmd.args(&argv[1..]);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::launch::plan_shell;

    #[test]
    fn command_carries_argv_and_env() {
        let plan = Plan { argv: vec!["sh".into(), "-c".into(), "echo hi".into()], profile: "work".into(), ..Plan::default() };
        let cmd = command(&plan);
        assert_eq!(cmd.get_program(), "sh");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["-c", "echo hi"]);
        assert!(cmd.get_envs().any(|(k, v)| k == "RAKO_PROFILE" && v == Some("work".as_ref())));
    }

    // A plan with nothing to run is refused, never handed to the system.
    #[test]
    fn nothing_to_run_is_refused() {
        let plan = plan_shell("sh", "blank", "   ", "");
        assert!(matches!(run(&plan), Err(RunError::NothingToRun)));
        let (out, result) = capture(&plan);
        assert!(out.is_empty() && matches!(result, Err(RunError::NothingToRun)));
    }

    // debug_execution: both streams come back, in order, and nothing is lost
    // when the command fails.
    #[test]
    fn capture_keeps_both_streams() {
        let _guard = relay::test_lock();
        let (out, result) = capture(&plan_shell("sh", "c", "echo out; echo err >&2; exit 3", "work"));
        assert!(matches!(result, Err(RunError::Exit(s)) if s.code() == Some(3)), "{result:?}");
        assert_eq!(String::from_utf8_lossy(&out), "out\nerr\n");
    }

    #[test]
    fn a_command_that_cannot_start_says_so() {
        let _guard = relay::test_lock();
        let plan = Plan { argv: vec!["/nonexistent/rako-test-program".into()], ..Plan::default() };
        assert!(matches!(run(&plan), Err(RunError::Start(_))));
    }
}
