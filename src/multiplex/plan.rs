use std::path::{Path, PathBuf};

use super::herdr::{Split, split_tree};
use super::layout::PANES_PER_TAB;

/// Mirrors rako's 1-9 idiom (quick-nav, Alt+1-9).
pub const MAX_COMMANDS: usize = 9;

/// One grid cell to launch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Command {
    /// The cell name: becomes the window name and script name.
    pub name: String,
    /// The command line, as a single run would use it (launch::shell_argv).
    pub argv: Vec<String>,
    /// Pause after success too (auto_close_execution = false, debug_execution).
    pub keep_open: bool,
    /// The active deck, exported as RAKO_PROFILE like a single run.
    pub profile: String,
}

/// An inert tmux launch plan: the invocations to run, in order. Nothing has
/// happened yet when plan returns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    /// Argument lists, executed in order.
    pub steps: Vec<Vec<String>>,
    /// The last step attaches: hand it the terminal.
    pub attach: bool,
}

/// Lays out the tmux session for cmds. tabs says how many cells each tab
/// holds, in order; paths[i] is the already-written script for cmds[i]. The
/// layout is decided before plan is called, not derived from the cell count
/// here. inside_tmux means rako already runs inside a session ($TMUX set):
/// then the tabs join the current session and there is no attach step.
pub fn plan(session: &str, cmds: &[Command], tabs: &[usize], paths: &[PathBuf], inside_tmux: bool) -> Result<Session, String> {
    check_tabs(tabs, cmds.len())?;
    if paths.len() != cmds.len() {
        return Err(format!("got {} scripts for {} cells", paths.len(), cmds.len()));
    }
    let mut s = Session { name: session.to_string(), ..Session::default() };
    let words = |list: &[&str]| -> Vec<String> { list.iter().map(|w| w.to_string()).collect() };
    // Outside tmux every step names the session we are building; inside it,
    // nothing is targeted and the steps land in the session rako is in.
    let target = if inside_tmux { Vec::new() } else { words(&["-t", session]) };

    // A tab is one tmux call, its commands joined by ";": tmux runs them
    // without interleaving input, so a window switch mid-setup cannot
    // redirect the splits.
    let mut cell = 0;
    for (t, &panes) in tabs.iter().enumerate() {
        let group = &cmds[cell..cell + panes];
        let mut step = if !inside_tmux && t == 0 {
            words(&["tmux", "new-session", "-d", "-s", session])
        } else {
            [words(&["tmux", "new-window"]), target.clone()].concat()
        };
        step.extend(["-n".to_string(), tmux_name(&tab_label(group))]);
        step.extend(run_script(&paths[cell]));
        for (i, sp) in split_tree(panes).iter().enumerate() {
            step.push(";".to_string());
            step.extend(tmux_split(session, inside_tmux, sp));
            step.extend(run_script(&paths[cell + 1 + i]));
        }
        s.steps.push(step);
        cell += panes;
    }
    if !inside_tmux {
        // Every new window took focus; open on the first tab, as herdr does.
        if tabs.len() > 1 {
            s.steps.push(words(&["tmux", "select-window", "-t", &format!("{session}:{{start}}")]));
        }
        s.steps.push(words(&["tmux", "attach-session", "-t", session]));
        s.attach = true;
    }
    Ok(s)
}

/// Rejects a vector that would drop or invent panes, or overfill a tab. The
/// ceiling is what lets a backend assume a layout exists for every tab it is
/// handed.
pub(super) fn check_tabs(tabs: &[usize], cells: usize) -> Result<(), String> {
    if tabs.contains(&0) {
        return Err(format!("a tab must hold at least one cell (got {tabs:?})"));
    }
    if tabs.iter().any(|&p| p > PANES_PER_TAB) {
        return Err(format!("a tab holds at most {PANES_PER_TAB} cells (got {tabs:?})"));
    }
    let total: usize = tabs.iter().sum();
    if total != cells {
        return Err(format!("tabs {tabs:?} lay out {total} cells, want {cells}"));
    }
    Ok(())
}

/// Keeps a joined label from swamping the tab bar.
const MAX_TAB_LABEL: usize = 40;

/// Names a tab after the cells it holds: the identity a pane cannot carry,
/// since neither tmux nor herdr can name a pane at creation.
pub(super) fn tab_label(cmds: &[Command]) -> String {
    let names: Vec<String> = cmds.iter().map(|c| c.name.replace('\n', " ")).collect();
    names.join("·").chars().take(MAX_TAB_LABEL).collect()
}

/// One split of PANE_TREE as a tmux split-window, so a tmux tab is laid out
/// as a herdr tab is: ① ② side by side, then ③ beneath ① with ② still full
/// height on the right, then ④ beneath ②. The pane to cut is named by its
/// corner, which never moves: in PANE_TREE, pane 0 keeps the top-left and
/// pane 1 the top-right.
fn tmux_split(session: &str, inside_tmux: bool, sp: &Split) -> [String; 4] {
    let dir = if sp.dir == "right" { "-h" } else { "-v" };
    let corner = TMUX_CORNER[sp.parent];
    let pane = if inside_tmux { corner.to_string() } else { format!("{session}:.{corner}") };
    ["split-window".to_string(), dir.to_string(), "-t".to_string(), pane]
}

/// For each pane PANE_TREE splits, the corner it holds.
const TMUX_CORNER: [&str; 2] = ["{top-left}", "{top-right}"];

/// Keeps a window name literal: tmux expands formats in names (#(cmd) runs a
/// shell job) and ends a command at a trailing ";", so both are escaped.
fn tmux_name(s: &str) -> String {
    let s = s.replace('#', "##");
    match s.strip_suffix(';') {
        Some(rest) => format!("{rest}\\;"),
        None => s,
    }
}

/// Wraps one command for its pane. The script itself is plain sh; the user's
/// command runs under the profile's shell exactly like a single run (`bash
/// -lc '<cmd>'`), with the command single-quote-escaped: it is never
/// interpolated into a multiplexer argument, which is the classic batch
/// footgun.
pub(super) fn build_script(c: &Command) -> String {
    let mut b = String::from("#!/bin/sh\n");
    b.push_str(&format!("# rako batch cell: {}\n", c.name.replace('\n', " ")));
    // sh has the script open now, so it can go; the last one out takes the dir.
    b.push_str("rm -f -- \"$0\"; rmdir -- \"${0%/*}\" 2>/dev/null\n");
    if !c.profile.is_empty() {
        // The pane keeps its own environment; only the deck is added.
        b.push_str(&format!("export RAKO_PROFILE={}\n", posix_single_quote(&c.profile)));
    }
    if let Some((command, shell)) = c.argv.split_last() {
        // The shell and its flags are fixed words; the command is quoted.
        b.push_str(&format!("{} {}\n", shell.join(" "), posix_single_quote(command)));
    }
    // Like a single run, a failed cell waits so its error stays readable.
    b.push_str("status=$?\n");
    b.push_str("if [ \"$status\" -ne 0 ]; then printf '\\n--- Command Failed (exit %s) ---\\nPress Enter to close.' \"$status\"; read _\n");
    if c.keep_open {
        b.push_str("else printf '\\n--- Command Finished ---\\nPress Enter to close.'; read _\n");
    }
    b.push_str("fi\n");
    b
}

/// A pane's command as separate arguments, which tmux runs without a shell:
/// the path is never parsed, and sh reads a script on a noexec mount.
fn run_script(path: &Path) -> [String; 2] {
    ["sh".to_string(), path.to_string_lossy().into_owned()]
}

/// Wraps s in single quotes, escaping any it already contains the standard
/// POSIX way, so the string survives the sh line verbatim regardless of its
/// content.
pub(super) fn posix_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Reduces a cell name to a filename-safe slug.
pub(super) fn sanitize_name(name: &str) -> String {
    let slug: String = name
        .chars()
        .filter_map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => Some(c),
            ' ' => Some('-'),
            _ => None,
        })
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() { "cell".to_string() } else { slug.chars().take(40).collect() }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{cell, cells};
    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("/tmp/b/{:02}.sh", i + 1))).collect()
    }

    fn joined(steps: &[Vec<String>]) -> Vec<String> {
        steps.iter().map(|s| s.join(" ")).collect()
    }

    #[test]
    fn single_command() {
        let s = plan("rako-1", &cells(1), &[1], &paths(1), false).unwrap();
        assert_eq!(
            joined(&s.steps),
            ["tmux new-session -d -s rako-1 -n c1 sh /tmp/b/01.sh", "tmux attach-session -t rako-1"]
        );
        assert!(s.attach);
    }

    // One tab holding every cell: the session's first window, then a split
    // per extra cell.
    #[test]
    fn one_tab_of_four_panes() {
        let s = plan("rako-1", &cells(4), &[4], &paths(4), false).unwrap();
        assert_eq!(
            joined(&s.steps)[0],
            "tmux new-session -d -s rako-1 -n c1·c2·c3·c4 sh /tmp/b/01.sh ; split-window -h -t rako-1:.{top-left} sh /tmp/b/02.sh ; split-window -v -t rako-1:.{top-left} sh /tmp/b/03.sh ; split-window -v -t rako-1:.{top-right} sh /tmp/b/04.sh"
        );
        assert_eq!(s.steps.len(), 2);
    }

    // A tmux tab is split as a herdr tab is: ② to the right of ①, full height
    // until ④ goes beneath it; ③ beneath ①.
    #[test]
    fn splits_a_tab_as_herdr_does() {
        let want = [
            "split-window -h -t rako-1:.{top-left}",
            "split-window -v -t rako-1:.{top-left}",
            "split-window -v -t rako-1:.{top-right}",
        ];
        for n in 1..=PANES_PER_TAB {
            let step = &plan("rako-1", &cells(n), &[n], &paths(n), false).unwrap().steps[0];
            let got: Vec<String> =
                step.split(|w| w == ";").filter(|sub| sub[0] == "split-window").map(|sub| sub[..4].join(" ")).collect();
            assert_eq!(got, want[..n - 1], "a tab of {n} panes");
        }
    }

    // Every pane PANE_TREE splits must have a corner tmux can name it by.
    #[test]
    fn tmux_corner_names_every_split_pane() {
        for sp in super::super::herdr::PANE_TREE {
            assert!(sp.parent < TMUX_CORNER.len(), "PANE_TREE splits pane {}, which TMUX_CORNER cannot name", sp.parent);
        }
    }

    // The vector decides: [4 1] is two tabs, four side by side, then one.
    #[test]
    fn two_tabs_from_five_cells() {
        let s = plan("rako-1", &cells(5), &[4, 1], &paths(5), false).unwrap();
        let steps = joined(&s.steps);
        assert_eq!(steps.len(), 4);
        assert!(steps[0].starts_with("tmux new-session -d -s rako-1 -n c1·c2·c3·c4 "));
        assert_eq!(steps[1], "tmux new-window -t rako-1 -n c5 sh /tmp/b/05.sh");
        assert_eq!(steps[2], "tmux select-window -t rako-1:{start}", "open on the first tab");
        assert_eq!(steps[3], "tmux attach-session -t rako-1");
    }

    // Inside tmux the batch gets its own windows; rako's pane is never split,
    // no session is named (a split names only a corner of the window just
    // made) and nothing attaches.
    #[test]
    fn inside_tmux_makes_its_own_tabs() {
        let s = plan("rako-1", &cells(3), &[2, 1], &paths(3), true).unwrap();
        assert_eq!(
            joined(&s.steps),
            [
                "tmux new-window -n c1·c2 sh /tmp/b/01.sh ; split-window -h -t {top-left} sh /tmp/b/02.sh",
                "tmux new-window -n c3 sh /tmp/b/03.sh"
            ]
        );
        assert!(!s.attach);
    }

    // tmux ends a command at any argument ending in ";", and expands formats
    // in a window name (#(cmd) runs a shell job): both are escaped.
    #[test]
    fn escapes_tab_names() {
        let s = plan("s", &[cell("evil;", "true")], &[1], &paths(1), true).unwrap();
        assert_eq!(s.steps[0][3], "evil\\;");
        let s = plan("s", &[cell("#(touch /tmp/x) #W", "true")], &[1], &paths(1), true).unwrap();
        assert_eq!(s.steps[0][3], "##(touch /tmp/x) ##W");
        assert_eq!(tab_label(&[cell("two\nlines", "true"), cell(&"x".repeat(60), "true")]).chars().count(), 40);
    }

    // The vector and the cells must agree, or panes would be dropped or
    // invented; and a script per cell.
    #[test]
    fn rejects_mismatches() {
        assert!(plan("s", &cells(3), &[2], &paths(3), false).is_err());
        assert!(plan("s", &cells(3), &[2, 2], &paths(3), false).is_err());
        assert!(plan("s", &cells(3), &[3, 0], &paths(3), false).unwrap_err().contains("at least one cell"));
        assert!(plan("s", &cells(5), &[5], &paths(5), false).unwrap_err().contains("at most 4 cells"));
        assert_eq!(plan("s", &cells(2), &[2], &paths(1), false).unwrap_err(), "got 1 scripts for 2 cells");
    }

    // Panes run `sh <path>` as separate arguments, no shell line: an odd
    // TMPDIR stays inert.
    #[test]
    fn panes_run_the_script_through_sh_without_a_shell_line() {
        let odd = vec![PathBuf::from("/tmp/a b; $(x)/01.sh")];
        let s = plan("s", &cells(1), &[1], &odd, true).unwrap();
        assert_eq!(&s.steps[0][4..], ["sh", "/tmp/a b; $(x)/01.sh"]);
    }

    // The command is wrapped for the configured shell with POSIX single-quote
    // escaping; a cell runs exactly the command line a single run would.
    #[test]
    fn build_script_quotes_the_command() {
        let script = build_script(&cell("q", "echo 'it''s' \"$HOME\" `id`; exit 3"));
        assert!(script.contains("bash -lc 'echo '\\''it'\\'''\\''s'\\'' \"$HOME\" `id`; exit 3'\n"), "{script}");
        let fish = Command { name: "f".into(), argv: vec!["fish".into(), "-c".into(), "ls".into()], ..Command::default() };
        assert!(build_script(&fish).contains("\nfish -c 'ls'\n"));
        let pwsh = Command {
            name: "p".into(),
            argv: ["pwsh", "-NoLogo", "-NoProfile", "-Command", "ls"].iter().map(|s| s.to_string()).collect(),
            ..Command::default()
        };
        assert!(build_script(&pwsh).contains("\npwsh -NoLogo -NoProfile -Command 'ls'\n"));
    }

    // Like a single run, a failed cell waits so its error stays readable; a
    // keep-open cell waits after success too.
    #[test]
    fn build_script_pauses_on_failure_or_keep_open() {
        let plain = build_script(&cell("a", "true"));
        assert!(plain.contains("Command Failed") && !plain.contains("Command Finished"));
        let kept = build_script(&Command { keep_open: true, ..cell("a", "true") });
        assert!(kept.contains("Command Failed") && kept.contains("Command Finished"));
        assert!(plain.starts_with("#!/bin/sh\n# rako batch cell: a\nrm -f -- \"$0\"; rmdir -- \"${0%/*}\" 2>/dev/null\n"));
    }

    // The deck is the one variable a cell adds, and a deck name is file-name
    // text: it must reach the cell as data, never as shell.
    #[test]
    fn build_script_exports_the_profile_as_data() {
        assert!(!build_script(&cell("a", "true")).contains("RAKO_PROFILE"));
        let script = build_script(&Command { profile: "x'; touch /tmp/pwned; '".into(), ..cell("a", "true") });
        assert!(script.contains("export RAKO_PROFILE='x'\\''; touch /tmp/pwned; '\\'''\n"), "{script}");
    }

    #[cfg(unix)]
    #[test]
    fn the_script_runs_under_sh_and_reports_the_profile() {
        let dir = std::env::temp_dir().join(format!("rako-plan-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cell.sh");
        let c = Command {
            name: "n".into(),
            argv: vec!["sh".into(), "-c".into(), "printf '%s|%s' \"$RAKO_PROFILE\" 'it'\\''s'".into()],
            profile: "wo rk's".into(),
            ..Command::default()
        };
        std::fs::write(&path, build_script(&c)).unwrap();
        let out = std::process::Command::new("sh").arg(&path).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "wo rk's|it's");
        assert!(!dir.exists(), "the script took itself and its folder away");
    }
}
