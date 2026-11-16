use std::path::PathBuf;
use std::process::Stdio;

use super::plan::{Command, plan};
use super::{Backend, resolve::TMUX_MUX};
use crate::proc::Tool;

/// Runs one tmux invocation; the bool says the step attaches and is handed
/// the terminal.
type ExecStep = Box<dyn Fn(&[String], bool) -> Result<(), String>>;

/// Launches a batch through tmux. Its plan is built whole before anything
/// runs (see plan): tmux takes the command as an argument to the call that
/// creates the pane, and every target is a name rako chose, so nothing has to
/// be read back.
pub struct Tmux {
    /// rako already runs in a tmux session ($TMUX set): the tabs join it and
    /// there is no attach step.
    pub inside: bool,
    exec: ExecStep,
}

impl Tmux {
    pub fn new(inside: bool) -> Tmux {
        Tmux { inside, exec: Box::new(exec_step) }
    }

    #[cfg(test)]
    fn with_exec(inside: bool, exec: ExecStep) -> Tmux {
        Tmux { inside, exec }
    }
}

impl Backend for Tmux {
    fn name(&self) -> &'static str {
        TMUX_MUX
    }

    fn makes_own_session(&self) -> bool {
        !self.inside
    }

    fn launch(&self, session: &str, cmds: &[Command], tabs: &[usize], paths: &[PathBuf]) -> Result<(), String> {
        let plan = plan(session, cmds, tabs, paths, self.inside)?;
        for (i, step) in plan.steps.iter().enumerate() {
            let attach = plan.attach && i == plan.steps.len() - 1;
            (self.exec)(step, attach).map_err(|e| format!("{} failed: {e}", describe_step(step)))?;
        }
        Ok(())
    }
}

/// Names the commands in one tmux call, e.g. "new-window; split-window".
fn describe_step(step: &[String]) -> String {
    let mut verbs = vec![step[1].as_str()];
    for (i, a) in step.iter().enumerate() {
        if a == ";" && i + 1 < step.len() {
            verbs.push(&step[i + 1]);
        }
    }
    verbs.join("; ")
}

/// Runs one tmux invocation. Every step shares rako's environment, so attach
/// finds the server the setup steps started.
fn exec_step(argv: &[String], attach: bool) -> Result<(), String> {
    let mut cmd = Tool::TMUX.command(&argv[1..]); // argv[0] is always tmux: plan writes every step
    if attach {
        return match cmd.status() {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(status.to_string()),
            Err(e) => Err(e.to_string()),
        };
    }
    match cmd.stdin(Stdio::null()).output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!(
            "{}: {}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::super::testing::cells;
    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("/tmp/b/{i}.sh"))).collect()
    }

    type Calls = Rc<RefCell<Vec<(String, bool)>>>;

    fn recording(fail_on: Option<&'static str>) -> (Calls, ExecStep) {
        let calls: Calls = Rc::default();
        let seen = calls.clone();
        let exec: ExecStep = Box::new(move |argv, attach| {
            seen.borrow_mut().push((argv[1].clone(), attach));
            match fail_on {
                Some(verb) if argv[1] == verb => Err("exit status 1: no server".to_string()),
                _ => Ok(()),
            }
        });
        (calls, exec)
    }

    #[test]
    fn runs_every_planned_step_in_order_and_the_last_attaches() {
        let (calls, exec) = recording(None);
        Tmux::with_exec(false, exec).launch("s", &cells(5), &[4, 1], &paths(5)).unwrap();
        assert_eq!(
            *calls.borrow(),
            [
                ("new-session".to_string(), false),
                ("new-window".to_string(), false),
                ("select-window".to_string(), false),
                ("attach-session".to_string(), true)
            ]
        );

        let (calls, exec) = recording(None);
        Tmux::with_exec(true, exec).launch("s", &cells(2), &[2], &paths(2)).unwrap();
        assert_eq!(*calls.borrow(), [("new-window".to_string(), false)], "inside tmux nothing attaches");
    }

    // A step that fails names the tmux verb that failed, not just "exit 1".
    #[test]
    fn reports_which_verb_failed() {
        let (calls, exec) = recording(Some("new-window"));
        let err = Tmux::with_exec(true, exec).launch("s", &cells(4), &[2, 2], &paths(4)).unwrap_err();
        assert_eq!(err, "new-window; split-window; select-layout failed: exit status 1: no server");
        assert_eq!(calls.borrow().len(), 1, "nothing runs after a failed step");
    }
}
