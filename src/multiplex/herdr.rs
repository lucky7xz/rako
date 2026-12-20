use std::path::{Path, PathBuf};
use std::time::Duration;

use super::plan::{Command, posix_single_quote, tab_label};
use super::{Backend, resolve::HERDR_MUX};
use crate::proc::Tool;

// A pane's shell is still in its login profile when the pane appears, and may
// drop or queue what is typed at it; wait_for_shell gets past that.
const SEND_ATTEMPTS: usize = 5;
const PROBE_TIMEOUT: &str = "1000"; // ms herdr pane wait-output gives each probe
const CONFIRM_FOR: Duration = Duration::from_secs(1);
const CONFIRM_EVERY: Duration = Duration::from_millis(50);

/// Runs one herdr invocation and returns its stdout.
type Exec = Box<dyn Fn(&[String]) -> Result<Vec<u8>, String>>;

/// Launches a batch through herdr. Nothing that creates a pane there can also
/// run something in it, not in the CLI and not in the socket API, so each
/// pane is created, the id herdr's server minted is read from the reply, and
/// the script is then sent to that id. Every pane in a tab exists before
/// anything runs, so a split only ever carves up an idle shell.
///
/// herdr is only used from inside herdr (it has no detached-create
/// primitive), so a launch never hands over the terminal.
pub struct Herdr {
    exec: Exec,
    sleep: fn(Duration),
    /// Where panes start: where rako is (path mode moves it), whatever
    /// herdr's own new_cwd setting would pick.
    cwd: Option<PathBuf>,
}

impl Herdr {
    pub fn new() -> Herdr {
        Herdr { exec: Box::new(herdr_exec), sleep: std::thread::sleep, cwd: std::env::current_dir().ok() }
    }

    #[cfg(test)]
    fn with_exec(exec: Exec, cwd: Option<PathBuf>) -> Herdr {
        Herdr { exec, sleep: |_| {}, cwd }
    }

    fn call(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let argv: Vec<String> = std::iter::once("herdr").chain(args.iter().copied()).map(str::to_string).collect();
        (self.exec)(&argv)
    }

    /// Runs a herdr call that mints a pane and returns its id.
    fn create(&self, args: &[&str]) -> Result<String, String> {
        pane_id(&self.call(args)?)
    }

    /// Starts one cell in its pane. exec replaces the shell, so the pane
    /// closes when the cell does; it is sent once, as a resend would reach
    /// the cell.
    fn run_cell(&self, id: &str, path: &Path) -> Result<(), String> {
        let shown = path.to_string_lossy();
        self.wait_for_shell(id).map_err(|e| format!("{shown} did not start in pane {id}: {e}"))?;
        // Typed at the login shell, so the path is quoted; sh also reads a noexec mount.
        self.call(&["pane", "run", id, &typed(&format!("exec sh {}", posix_single_quote(&shown)))])?;
        if !self.confirm_cell(id, &shown)? {
            return Err(format!("{shown} did not start in pane {id}"));
        }
        Ok(())
    }

    /// Types a harmless probe until the shell runs one: a dropped probe is
    /// resent, a queued one runs later. Its output differs from its echoed text.
    fn wait_for_shell(&self, id: &str) -> Result<(), String> {
        let probe = typed(&format!("printf 'RAKO-%s\\n' '{id}'"));
        for _ in 0..SEND_ATTEMPTS {
            self.call(&["pane", "run", id, &probe])?;
            let wait = ["pane", "wait-output", "--match", &format!("RAKO-{id}"), "--timeout", PROBE_TIMEOUT, id];
            if self.call(&wait).is_ok() {
                return Ok(());
            }
        }
        Err("its shell never read input".to_string())
    }

    /// Waits for path to become the pane's foreground process. A pane herdr
    /// reports gone counts as started: the cell ran and closed it.
    fn confirm_cell(&self, id: &str, path: &str) -> Result<bool, String> {
        let mut last_err = None;
        let mut waited = Duration::ZERO;
        while waited < CONFIRM_FOR {
            match self.call(&["pane", "process-info", "--pane", id]) {
                Err(e) if e.contains("pane_not_found") => return Ok(true),
                Err(e) => last_err = Some(e), // a failed call proves nothing; keep looking
                Ok(out) => {
                    if foreground_has(&out, path)? {
                        return Ok(true);
                    }
                }
            }
            (self.sleep)(CONFIRM_EVERY);
            waited += CONFIRM_EVERY;
        }
        match last_err {
            Some(e) => Err(e),
            None => Ok(false),
        }
    }
}

impl Default for Herdr {
    fn default() -> Self {
        Herdr::new()
    }
}

impl Backend for Herdr {
    fn name(&self) -> &'static str {
        HERDR_MUX
    }

    /// session goes unused: herdr has no named sessions to target.
    fn launch(&self, _session: &str, cmds: &[Command], tabs: &[usize], paths: &[PathBuf]) -> Result<(), String> {
        let cwd_text = self.cwd.as_ref().map(|d| d.to_string_lossy().into_owned());
        let cwd: Vec<&str> = match &cwd_text {
            Some(dir) => vec!["--cwd", dir],
            None => Vec::new(),
        };
        let mut cell = 0;
        for (t, &panes) in tabs.iter().enumerate() {
            // The batch is worth looking at, but only once: the rest of the
            // tabs are built behind the first.
            let focus = if t == 0 { "--focus" } else { "--no-focus" };
            let label = tab_label(&cmds[cell..cell + panes]);
            let root = self.create(&[&["tab", "create", "--label", &label][..], &cwd, &[focus]].concat())?;
            let mut ids = vec![root];
            for s in split_tree(panes) {
                let parent = ids[s.parent].clone();
                let args = [&["pane", "split", "--pane", &parent, "--direction", s.dir][..], &cwd, &["--no-focus"]].concat();
                ids.push(self.create(&args)?);
            }
            for (i, id) in ids.iter().enumerate() {
                self.run_cell(id, &paths[cell + i])?;
            }
            cell += panes;
        }
        Ok(())
    }
}

/// A line as rako types it into a pane's shell: led by a space, which bash
/// (HISTCONTROL=ignorespace) and zsh (HIST_IGNORE_SPACE) take as "keep this
/// out of history". A shell not set that way runs it all the same.
fn typed(line: &str) -> String {
    format!(" {line}")
}

/// Reports whether path is among the pane's foreground processes.
fn foreground_has(out: &[u8], path: &str) -> Result<bool, String> {
    let reply: serde_json::Value =
        serde_json::from_slice(out).map_err(|e| format!("could not read herdr's reply: {e}"))?;
    let processes = reply["result"]["process_info"]["foreground_processes"].as_array();
    Ok(processes.is_some_and(|ps| ps.iter().any(|p| p["cmdline"].as_str().is_some_and(|c| c.contains(path)))))
}

/// Runs one herdr invocation and returns its stdout. herdr reports failures
/// as JSON on stderr with exit 1, so that is what a caller wants to see.
fn herdr_exec(argv: &[String]) -> Result<Vec<u8>, String> {
    let shown = argv[1..].join(" "); // argv[0] is always herdr
    match Tool::HERDR.command(&argv[1..]).stdin(std::process::Stdio::null()).output() {
        Ok(out) if out.status.success() => Ok(out.stdout),
        Ok(out) => Err(format!("{shown}: {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())),
        Err(e) => Err(format!("{shown}: {e}")),
    }
}

/// Reads the pane a create call minted: tab create names its root pane, pane
/// split names the new one.
fn pane_id(out: &[u8]) -> Result<String, String> {
    let reply: serde_json::Value =
        serde_json::from_slice(out).map_err(|e| format!("could not read herdr's reply: {e}"))?;
    for kind in ["pane", "root_pane"] {
        if let Some(id) = reply["result"][kind]["pane_id"].as_str().filter(|id| !id.is_empty()) {
            return Ok(id.to_string());
        }
    }
    Err(format!("herdr's reply named no pane: {}", String::from_utf8_lossy(out)))
}

/// Creates one pane by splitting an existing one. Split i creates pane i+1
/// within its tab, so parent is always a pane that already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Split {
    pub(super) parent: usize,     // index of the pane to split, within the tab
    pub(super) dir: &'static str, // "right" or "down", as herdr's --direction takes them
}

/// Every split a full tab needs, in order, for herdr and tmux alike. The
/// geometry is rako's to choose: split the root right, then each column down,
/// which leaves the panes in reading order: ① ② across the top, ③ ④ beneath;
/// with three, ② keeps the full height of the right column. Each smaller tab
/// is a prefix of this, so adding a pane never rearranges the ones already
/// placed.
pub(super) const PANE_TREE: [Split; 3] =
    [Split { parent: 0, dir: "right" }, Split { parent: 0, dir: "down" }, Split { parent: 1, dir: "down" }];

/// The splits that lay n panes out in one tab. Pane 0 is the tab's root and
/// already exists, so a tab of n panes takes n-1 splits. n is capped at
/// PANES_PER_TAB, which check_tabs guarantees.
pub(super) fn split_tree(n: usize) -> &'static [Split] {
    &PANE_TREE[..n.saturating_sub(1).min(PANE_TREE.len())]
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::super::testing::cells;
    use super::*;

    /// A herdr that answers like the real one. panes hold what their shell
    /// does with a typed line.
    #[derive(Default)]
    struct Fake {
        calls: Vec<Vec<String>>,
        next_pane: usize,
        /// How many typed lines each pane's shell drops before it reads.
        drops: usize,
        typed: Vec<(String, String)>, // pane, line
        probe_answers: bool,
        gone: bool,
        process_info_fails: bool,
        never_foreground: bool,
        fail_on: Option<&'static str>,
    }

    fn fake(configure: impl FnOnce(&mut Fake)) -> (Rc<RefCell<Fake>>, Herdr) {
        let mut state = Fake { probe_answers: true, ..Fake::default() };
        configure(&mut state);
        let state = Rc::new(RefCell::new(state));
        let shared = state.clone();
        let exec: Exec = Box::new(move |argv| {
            let mut f = shared.borrow_mut();
            f.calls.push(argv.to_vec());
            let verb = format!("{} {}", argv[1], argv[2]);
            if f.fail_on == Some(verb.as_str()) {
                return Err(format!("{}: exit status 1: {{\"error\":\"boom\"}}", argv[1..].join(" ")));
            }
            match verb.as_str() {
                "tab create" => {
                    f.next_pane += 1;
                    Ok(format!("{{\"result\":{{\"root_pane\":{{\"pane_id\":\"p{}\"}}}}}}", f.next_pane).into_bytes())
                }
                "pane split" => {
                    f.next_pane += 1;
                    Ok(format!("{{\"result\":{{\"pane\":{{\"pane_id\":\"p{}\"}}}}}}", f.next_pane).into_bytes())
                }
                "pane run" => {
                    let entry = (argv[3].clone(), argv[4].clone());
                    f.typed.push(entry);
                    Ok(Vec::new())
                }
                "pane wait-output" => {
                    let pane = argv.last().unwrap().clone();
                    let probes = f.typed.iter().filter(|(p, line)| *p == pane && line.contains("printf")).count();
                    if f.probe_answers && probes > f.drops { Ok(Vec::new()) } else { Err("timeout".to_string()) }
                }
                "pane process-info" => {
                    if f.gone {
                        return Err("pane process-info: exit status 1: {\"error\":\"pane_not_found\"}".to_string());
                    }
                    if f.process_info_fails {
                        return Err("pane process-info: exit status 1: socket closed".to_string());
                    }
                    let pane = argv[4].clone();
                    let running = f
                        .typed
                        .iter()
                        .find(|(p, line)| *p == pane && line.starts_with(" exec sh "))
                        .map(|(_, line)| line.trim_start_matches(" exec sh ").trim_matches('\'').to_string());
                    let cmdline = match running {
                        Some(path) if !f.never_foreground => format!("sh {path}"),
                        _ => "bash".to_string(),
                    };
                    Ok(format!(
                        "{{\"result\":{{\"process_info\":{{\"foreground_processes\":[{{\"cmdline\":\"{cmdline}\"}}]}}}}}}"
                    )
                    .into_bytes())
                }
                other => Err(format!("unexpected herdr call: {other}")),
            }
        });
        (state, Herdr::with_exec(exec, Some(PathBuf::from("/work/here"))))
    }

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("/tmp/b/{:02}.sh", i + 1))).collect()
    }

    fn verbs(f: &Fake) -> Vec<String> {
        f.calls.iter().map(|c| format!("{} {}", c[1], c[2])).collect()
    }

    // Every pane in a tab is created before anything runs in it: a split
    // carves up a shell, never a pane already busy with a cell.
    #[test]
    fn creates_every_pane_before_running_in_them() {
        let (state, herdr) = fake(|_| {});
        herdr.launch("s", &cells(3), &[3], &paths(3)).unwrap();
        let f = state.borrow();
        let v = verbs(&f);
        let first_run = v.iter().position(|c| c == "pane run").unwrap();
        let last_create = v.iter().rposition(|c| c == "tab create" || c == "pane split").unwrap();
        assert!(last_create < first_run, "{v:?}");
    }

    // A full tab splits per the tree, every split names an id the server
    // handed back, and every tab and pane starts where rako is.
    #[test]
    fn splits_a_full_tab_by_the_tree() {
        let (state, herdr) = fake(|_| {});
        herdr.launch("s", &cells(4), &[4], &paths(4)).unwrap();
        let f = state.borrow();
        assert_eq!(f.calls[0].join(" "), "herdr tab create --label c1·c2·c3·c4 --cwd /work/here --focus");
        let splits: Vec<String> = f.calls.iter().filter(|c| c[2] == "split").map(|c| c[3..].join(" ")).collect();
        assert_eq!(
            splits,
            [
                "--pane p1 --direction right --cwd /work/here --no-focus",
                "--pane p1 --direction down --cwd /work/here --no-focus",
                "--pane p2 --direction down --cwd /work/here --no-focus"
            ]
        );
    }

    // The batch is worth looking at, but only once: later tabs are built
    // behind it.
    #[test]
    fn only_the_first_tab_takes_focus() {
        let (state, herdr) = fake(|_| {});
        herdr.launch("s", &cells(3), &[1, 1, 1], &paths(3)).unwrap();
        let f = state.borrow();
        let focus: Vec<&str> =
            f.calls.iter().filter(|c| c[1] == "tab").map(|c| c.last().unwrap().as_str()).collect();
        assert_eq!(focus, ["--focus", "--no-focus", "--no-focus"]);
    }

    // A shell that is already reading costs one probe and one exec, nothing
    // more. exec replaces the pane's shell, so the pane closes when its cell
    // finishes. Every typed line leads with a space, to stay out of history.
    #[test]
    fn a_ready_shell_gets_one_probe_and_one_exec() {
        let (state, herdr) = fake(|_| {});
        herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap();
        let f = state.borrow();
        assert_eq!(
            f.typed,
            [
                ("p1".to_string(), " printf 'RAKO-%s\\n' 'p1'".to_string()),
                ("p1".to_string(), " exec sh '/tmp/b/01.sh'".to_string())
            ]
        );
        assert!(f.typed.iter().all(|(_, line)| line.starts_with(' ')));
    }

    // A profile that drops typed lines (a slow MOTD) still gets its cell
    // started, with exec sent exactly once: a resent start command would be
    // typed into the running cell.
    #[test]
    fn a_shell_that_drops_typing_still_starts_the_cell_once() {
        let (state, herdr) = fake(|f| f.drops = 2);
        herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap();
        let f = state.borrow();
        assert_eq!(f.typed.iter().filter(|(_, l)| l.contains("printf")).count(), 3);
        assert_eq!(f.typed.iter().filter(|(_, l)| l.contains("exec sh")).count(), 1);
    }

    // A shell that never reads is reported rather than retried forever.
    #[test]
    fn gives_up_and_says_so() {
        let (state, herdr) = fake(|f| f.probe_answers = false);
        let err = herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap_err();
        assert_eq!(err, "/tmp/b/01.sh did not start in pane p1: its shell never read input");
        let f = state.borrow();
        assert_eq!(f.typed.len(), SEND_ATTEMPTS);
        assert!(!f.typed.iter().any(|(_, l)| l.contains("exec sh")));
    }

    // A cell that finishes before we look closes its pane; that is success.
    // Only a pane that is gone counts: a herdr call that merely failed proves
    // nothing and must not be reported as a start.
    #[test]
    fn a_vanished_pane_is_started_a_failed_call_is_not() {
        let (_, herdr) = fake(|f| f.gone = true);
        herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap();

        let (_, herdr) = fake(|f| f.process_info_fails = true);
        let err = herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap_err();
        assert!(err.contains("socket closed"), "{err}");

        let (_, herdr) = fake(|f| f.never_foreground = true);
        let err = herdr.launch("s", &cells(1), &[1], &paths(1)).unwrap_err();
        assert_eq!(err, "/tmp/b/01.sh did not start in pane p1");
    }

    #[test]
    fn reports_a_failed_call() {
        let (_, herdr) = fake(|f| f.fail_on = Some("pane split"));
        let err = herdr.launch("s", &cells(2), &[2], &paths(2)).unwrap_err();
        assert!(err.starts_with("pane split --pane p1") && err.contains("boom"), "{err}");
    }

    // tab create names its root pane, pane split names the new one; one
    // reader handles both, and says so plainly when a reply names neither.
    #[test]
    fn pane_id_reads_both_reply_shapes() {
        assert_eq!(pane_id(br#"{"result":{"root_pane":{"pane_id":"a1"}}}"#).unwrap(), "a1");
        assert_eq!(pane_id(br#"{"result":{"pane":{"pane_id":"b2"}}}"#).unwrap(), "b2");
        assert!(pane_id(br#"{"result":{}}"#).unwrap_err().starts_with("herdr's reply named no pane"));
        assert!(pane_id(b"not json").unwrap_err().starts_with("could not read herdr's reply"));
    }

    // Split i creates pane i+1, so a tab of n panes needs n-1 splits and
    // every parent must already exist when its split runs. Each layout is the
    // previous one plus a split.
    #[test]
    fn split_tree_rules() {
        assert!(split_tree(0).is_empty() && split_tree(1).is_empty());
        for n in 2..=4 {
            let tree = split_tree(n);
            assert_eq!(tree.len(), n - 1);
            assert_eq!(tree[..n - 2], *split_tree(n - 1));
            for (i, s) in tree.iter().enumerate() {
                assert!(s.parent <= i, "split {i} splits pane {} before it exists", s.parent);
            }
        }
        let dirs: Vec<&str> = split_tree(4).iter().map(|s| s.dir).collect();
        assert_eq!(dirs, ["right", "down", "down"]);
    }
}
