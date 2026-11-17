//! Launches rako's batch mode through a terminal multiplexer. Everything a
//! batch risks (quoting, the script per cell, how the cells split into tabs)
//! is decided here, table-testable, before any backend is called. A Backend
//! only has to put the finished scripts on screen, which is the one part that
//! differs between multiplexers.

mod herdr;
mod layout;
mod plan;
mod resolve;
mod tmux;

use std::io::Write;
use std::path::{Path, PathBuf};

pub use herdr::Herdr;
pub use layout::{PANES_PER_TAB, distribute, min_tabs, shift};
pub use plan::{Command, MAX_COMMANDS, Session, plan};
pub use resolve::{Env, os_env, resolve};
pub use tmux::Tmux;

use plan::{build_script, check_tabs, sanitize_name};

/// One multiplexer. Everything risky and shared (quoting, the script per
/// cell, the tab vector) is settled before it is called; a backend only has
/// to put each script on screen.
pub trait Backend {
    /// What config.toml calls this backend.
    fn name(&self) -> &'static str;
    /// Reports whether a launch makes a session of its own that outlives a
    /// detach: tmux, started from outside tmux.
    fn makes_own_session(&self) -> bool {
        false
    }
    /// Runs paths[i] for cmds[i], grouped into tabs.
    fn launch(&self, session: &str, cmds: &[Command], tabs: &[usize], paths: &[PathBuf]) -> Result<(), String>;
}

/// Launches a batch. multiplex owns the scripts from start to end: it makes a
/// private folder for them, names the session after the folder (its random
/// suffix keeps two batches started together apart), and launches. The
/// session comes back even when the launch fails, so the caller can still
/// look for one left running; the folder does not outlive a failed launch.
pub fn start(b: &dyn Backend, cmds: &[Command], tabs: &[usize]) -> (String, Result<(), String>) {
    let (dir, suffix) = match private_dir() {
        Ok(made) => made,
        Err(e) => return (String::new(), Err(format!("could not create script dir: {e}"))),
    };
    let session = format!("rako-{suffix}");
    let result = launch_in(b, &session, cmds, tabs, &dir);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    (session, result)
}

/// Makes the batch's own folder in the temp directory, for its owner only.
fn private_dir() -> std::io::Result<(PathBuf, String)> {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let suffix = format!("{:010}", std::collections::hash_map::RandomState::new().build_hasher().finish() % 10_000_000_000);
        let dir = std::env::temp_dir().join(format!("rako-batch-{suffix}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => return Ok((dir, suffix)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Writes one 0700 script per cell into script_dir (command text, like
/// history.log) and hands b the paths; each script deletes itself once it runs.
fn launch_in(b: &dyn Backend, session: &str, cmds: &[Command], tabs: &[usize], script_dir: &Path) -> Result<(), String> {
    if cmds.is_empty() {
        return Err("nothing to launch".to_string());
    }
    if cmds.len() > MAX_COMMANDS {
        return Err(format!("at most {MAX_COMMANDS} commands per batch (got {})", cmds.len()));
    }
    check_tabs(tabs, cmds.len())?;
    std::fs::create_dir_all(script_dir).map_err(|e| format!("could not create script dir: {e}"))?;
    let mut paths = Vec::with_capacity(cmds.len());
    for (i, c) in cmds.iter().enumerate() {
        let path = script_dir.join(script_name(i, c));
        if let Err(e) = write_script(&path, &build_script(c)) {
            let _ = std::fs::remove_dir_all(script_dir);
            return Err(format!("could not write {}: {e}", path.display()));
        }
        paths.push(path);
    }
    if let Err(e) = b.launch(session, cmds, tabs, &paths) {
        let _ = std::fs::remove_dir_all(script_dir); // the scripts of cells that never started
        return Err(format!("{}: {e}", b.name()));
    }
    Ok(())
}

fn write_script(path: &Path, script: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o700);
    options.open(path)?.write_all(script.as_bytes())
}

/// The filename for cell i: ordered, and safe as a path and as a shell word.
fn script_name(i: usize, c: &Command) -> String {
    format!("{:02}-{}.sh", i + 1, sanitize_name(&c.name))
}

#[cfg(test)]
pub(crate) mod testing {
    use std::cell::RefCell;

    use super::*;

    pub fn cell(name: &str, command: &str) -> Command {
        Command { name: name.into(), argv: vec!["bash".into(), "-lc".into(), command.into()], ..Command::default() }
    }

    pub fn cells(n: usize) -> Vec<Command> {
        (0..n).map(|i| cell(&format!("c{}", i + 1), &format!("echo {}", i + 1))).collect()
    }

    /// One launch a Recorder saw: the session, the panes, the folders.
    pub type Launch = (String, Vec<usize>, Vec<PathBuf>);

    /// A backend that records what it was handed, and fails when told to.
    #[derive(Default)]
    pub struct Recorder {
        pub fail: Option<String>,
        pub launches: RefCell<Vec<Launch>>,
    }

    impl Backend for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }

        fn launch(&self, session: &str, _: &[Command], tabs: &[usize], paths: &[PathBuf]) -> Result<(), String> {
            self.launches.borrow_mut().push((session.to_string(), tabs.to_vec(), paths.to_vec()));
            match &self.fail {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::testing::*;
    use super::*;

    #[test]
    fn writes_a_script_per_cell_and_hands_over_the_paths() {
        let b = Recorder::default();
        let (session, result) = start(&b, &cells(3), &[2, 1]);
        result.unwrap();
        let launches = b.launches.borrow();
        let (launched_session, tabs, paths) = &launches[0];
        assert_eq!((launched_session, tabs), (&session, &vec![2, 1]));
        assert!(session.starts_with("rako-") && session.len() > 5);

        let dir = paths[0].parent().unwrap();
        assert_eq!(dir.file_name().unwrap().to_string_lossy(), format!("rako-batch-{}", &session[5..]));
        assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
        let names: Vec<_> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["01-c1.sh", "02-c2.sh", "03-c3.sh"]);
        for (i, path) in paths.iter().enumerate() {
            // Panes may still be starting when a launch returns, so the
            // scripts of a launch that worked are left to delete themselves.
            let script = std::fs::read_to_string(path).unwrap();
            assert!(script.contains(&format!("bash -lc 'echo {}'", i + 1)), "{script}");
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o700);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_a_batch_the_backend_could_not_run() {
        let b = Recorder::default();
        assert_eq!(start(&b, &[], &[]).1.unwrap_err(), "nothing to launch");
        assert_eq!(start(&b, &cells(10), &[4, 4, 2]).1.unwrap_err(), "at most 9 commands per batch (got 10)");
        assert!(start(&b, &cells(3), &[2]).1.unwrap_err().contains("lay out 2 cells, want 3"));
        assert!(b.launches.borrow().is_empty());
    }

    // A launch that failed may have written scripts holding command text;
    // they must not be left in the temp dir. The session still comes back.
    #[test]
    fn removes_the_scripts_when_the_backend_fails() {
        let b = Recorder { fail: Some("split-window failed: boom".into()), ..Recorder::default() };
        let (session, result) = start(&b, &cells(2), &[2]);
        assert_eq!(result.unwrap_err(), "recorder: split-window failed: boom");
        assert!(session.starts_with("rako-"));
        let dir = b.launches.borrow()[0].2[0].parent().unwrap().to_path_buf();
        assert!(!dir.exists());
    }

    // A script deletes itself once sh has it open, and the last one its
    // directory, so no batch leaves command text in the temp dir.
    #[test]
    fn scripts_clean_up_after_themselves() {
        let b = Recorder::default();
        let cmds = vec![
            Command { name: "one".into(), argv: vec!["sh".into(), "-c".into(), "true".into()], ..Command::default() },
            Command { name: "two".into(), argv: vec!["sh".into(), "-c".into(), "true".into()], ..Command::default() },
        ];
        start(&b, &cmds, &[2]).1.unwrap();
        let paths = b.launches.borrow()[0].2.clone();
        let dir = paths[0].parent().unwrap().to_path_buf();
        for (i, path) in paths.iter().enumerate() {
            let status = std::process::Command::new("sh").arg(path).status().unwrap();
            assert!(status.success());
            assert!(!path.exists());
            assert_eq!(dir.exists(), i == 0, "the last script out takes the folder");
        }
    }

    // The filename is handed to a multiplexer as a bare word, so it must
    // survive both a path and a shell line.
    #[test]
    fn script_name_is_path_and_shell_safe() {
        let name = script_name(0, &cell("../../etc; rm -rf $HOME 'x' \"y\"", "true"));
        assert_eq!(name, "01-etc-rm--rf-HOME-x-y.sh");
        assert_eq!(script_name(8, &cell("🔥", "true")), "09-cell.sh");
        assert!(script_name(0, &cell(&"a".repeat(100), "true")).len() <= 3 + 40 + 3);
    }
}
