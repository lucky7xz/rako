use std::process::{Command, Stdio};

use super::command;
use crate::launch::Plan;
use crate::text::quote;

/// Runs plan's command in rako's place, the way rako run needs it. Outside
/// Windows the command replaces the rako process, so every signal reaches it
/// and its exit status is rako's; replace returns only to say why the command
/// never started.
pub fn replace(plan: &Plan) -> Result<i32, String> {
    if !plan.runnable() {
        return Err(format!("could not run {}: nothing to run", quote(&plan.name)));
    }
    exec(command(plan), &plan.name)
}

#[cfg(unix)]
fn exec(mut cmd: Command, name: &str) -> Result<i32, String> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
    Err(format!("could not run {}: {}", quote(name), cmd.exec()))
}

/// Runs the command as a child, since Windows has no exec.
#[cfg(not(unix))]
fn exec(mut cmd: Command, name: &str) -> Result<i32, String> {
    cmd.stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
    match cmd.status() {
        Ok(status) => Ok(status.code().unwrap_or(1)),
        Err(e) => Err(format!("could not run {}: {e}", quote(name))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_run_is_an_error_naming_the_cell() {
        let err = replace(&Plan { name: "blank".into(), ..Plan::default() }).unwrap_err();
        assert_eq!(err, "could not run \"blank\": nothing to run");
    }
}
