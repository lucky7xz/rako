//! tmux launch plans for batch mode. Plan constructs — it never executes,
//! touches the filesystem, or reads process state. The risky parts of batch
//! launching (quoting, nested-tmux, layout) all live here where they are
//! table-testable. Mirrors drako's internal/multiplex.

use std::collections::BTreeMap;
use std::path::Path;

/// Mirrors the 1-9 idiom (quick-nav, Alt+1-9).
pub const MAX_COMMANDS: usize = 9;

/// One grid cell to launch.
#[derive(Debug, Clone)]
pub struct Command {
    pub name: String,      // cell name — becomes the window name and script name
    pub script: String,    // the resolved command string, verbatim from the profile
    pub shell: String,     // the profile's shell, invoked like single-run (-lc)
    pub keep_open: bool,   // auto_close_execution = false: pause before the pane closes
}

/// A complete, inert launch plan: the scripts to write and the tmux
/// invocations to run, in order.
#[derive(Debug, Default)]
pub struct Session {
    pub name: String,
    pub scripts: BTreeMap<String, String>, // filename (inside script dir) → content
    pub steps: Vec<Vec<String>>,           // argv slices, executed in order
    pub attach: bool,                      // the last step attaches: hand it the terminal
}

/// Lay out the tmux session: up to four commands share one window as tiled
/// panes; more get one named window each. `inside_tmux` means rako already
/// runs inside a session ($TMUX set): commands join the current session and
/// there is no attach step.
pub fn plan(session: &str, cmds: &[Command], inside_tmux: bool, script_dir: &Path) -> Result<Session, String> {
    if cmds.is_empty() {
        return Err("nothing to launch".into());
    }
    if cmds.len() > MAX_COMMANDS {
        return Err(format!("at most {MAX_COMMANDS} commands per batch (got {})", cmds.len()));
    }

    let mut s = Session { name: session.to_string(), ..Default::default() };

    let mut paths = Vec::with_capacity(cmds.len());
    for (i, c) in cmds.iter().enumerate() {
        let filename = format!("{:02}-{}.sh", i + 1, sanitize_name(&c.name));
        paths.push(script_dir.join(&filename).to_string_lossy().into_owned());
        s.scripts.insert(filename, build_script(c));
    }

    let panes = cmds.len() <= 4;
    let arg = |s: &str| s.to_string();

    for (i, c) in cmds.iter().enumerate() {
        let step: Vec<String> = if inside_tmux && panes {
            vec![arg("tmux"), arg("split-window"), paths[i].clone()]
        } else if inside_tmux {
            vec![arg("tmux"), arg("new-window"), arg("-n"), c.name.clone(), paths[i].clone()]
        } else if i == 0 && panes {
            vec![arg("tmux"), arg("new-session"), arg("-d"), arg("-s"), arg(session), paths[i].clone()]
        } else if i == 0 {
            vec![arg("tmux"), arg("new-session"), arg("-d"), arg("-s"), arg(session), arg("-n"), c.name.clone(), paths[i].clone()]
        } else if panes {
            vec![arg("tmux"), arg("split-window"), arg("-t"), arg(session), paths[i].clone()]
        } else {
            vec![arg("tmux"), arg("new-window"), arg("-t"), arg(session), arg("-n"), c.name.clone(), paths[i].clone()]
        };
        s.steps.push(step);
    }

    if panes && cmds.len() > 1 {
        let mut layout = vec![arg("tmux"), arg("select-layout")];
        if !inside_tmux {
            layout.extend([arg("-t"), arg(session)]);
        }
        layout.push(arg("tiled"));
        s.steps.push(layout);
    }

    if !inside_tmux {
        s.steps.push(vec![arg("tmux"), arg("attach-session"), arg("-t"), arg(session)]);
        s.attach = true;
    }
    Ok(s)
}

/// Wrap one command for its pane: plain sh runs `<shell> -lc '<cmd>'` with
/// the command single-quote-escaped — never interpolated into a tmux
/// argument, which is the classic batch footgun.
fn build_script(c: &Command) -> String {
    let mut b = String::from("#!/bin/sh\n");
    b.push_str(&format!("# rako batch cell: {}\n", c.name.replace('\n', " ")));
    b.push_str(&format!("{} -lc {}\n", shell_binary(&c.shell), posix_single_quote(&c.script)));
    if c.keep_open {
        b.push_str("status=$?\n");
        b.push_str("printf '\\n--- Command Finished (exit %s) ---\\nPress Enter to close.' \"$status\"\n");
        b.push_str("read _\n");
    }
    b
}

/// Map a configured shell to the binary invoked with -lc (tmux implies a
/// unix host; unknown values fall back to bash).
fn shell_binary(shell: &str) -> &str {
    match shell {
        "bash" | "sh" | "zsh" | "fish" => shell,
        _ => "bash",
    }
}

/// Wrap s in single quotes with the standard '\'' escape.
pub fn posix_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Reduce a cell name to a filename-safe slug.
fn sanitize_name(name: &str) -> String {
    let mut slug = String::new();
    for r in name.chars() {
        match r {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => slug.push(r),
            ' ' => slug.push('-'),
            _ => {}
        }
    }
    let mut slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        slug = "cell".into();
    }
    slug.truncate(40);
    slug
}

/// Execute a planned session: write the scripts (0700), run the steps in
/// order (the attach step gets raw stdio and the sanitized environment).
/// For an attached session the script dir is removed once control returns.
pub fn run(s: &Session, script_dir: &Path, env: &[(String, String)]) -> Result<(), String> {
    std::fs::create_dir_all(script_dir).map_err(|e| format!("could not create script dir: {e}"))?;
    for (name, content) in &s.scripts {
        let path = script_dir.join(name);
        std::fs::write(&path, content).map_err(|e| format!("could not write {name}: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
        }
    }

    for (i, step) in s.steps.iter().enumerate() {
        let attach = s.attach && i == s.steps.len() - 1;
        let mut cmd = std::process::Command::new(&step[0]);
        cmd.args(&step[1..]);
        let result = if attach {
            cmd.env_clear().envs(env.iter().cloned());
            cmd.status().map_err(|e| e.to_string()).and_then(|st| {
                if st.success() { Ok(()) } else { Err(st.to_string()) }
            })
        } else {
            cmd.output().map_err(|e| e.to_string()).and_then(|out| {
                if out.status.success() {
                    Ok(())
                } else {
                    Err(format!("{}: {}", out.status, String::from_utf8_lossy(&out.stderr)))
                }
            })
        };
        result.map_err(|e| format!("tmux {} failed: {e}", step[1]))?;
    }

    if s.attach {
        std::fs::remove_dir_all(script_dir).map_err(|e| format!("could not clean up scripts: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(name: &str, script: &str) -> Command {
        Command { name: name.into(), script: script.into(), shell: "bash".into(), keep_open: false }
    }

    #[test]
    fn quoting_survives_hostile_strings() {
        assert_eq!(posix_single_quote("plain"), "'plain'");
        assert_eq!(posix_single_quote("it's"), r"'it'\''s'");
        assert_eq!(posix_single_quote("$(rm -rf /); #"), "'$(rm -rf /); #'");
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_name("My Cell (v2)"), "My-Cell-v2");
        assert_eq!(sanitize_name("🚦🚦"), "cell");
        assert_eq!(sanitize_name(&"x".repeat(60)).len(), 40);
    }

    #[test]
    fn small_batch_plans_tiled_panes_with_attach() {
        let dir = Path::new("/tmp/scripts");
        let s = plan("rako-1", &[cmd("a", "echo a"), cmd("b", "echo b")], false, dir).unwrap();
        assert_eq!(s.scripts.len(), 2);
        assert!(s.scripts.contains_key("01-a.sh"), "{:?}", s.scripts.keys());
        assert_eq!(
            s.steps,
            [vec!["tmux", "new-session", "-d", "-s", "rako-1", "/tmp/scripts/01-a.sh"],
                vec!["tmux", "split-window", "-t", "rako-1", "/tmp/scripts/02-b.sh"],
                vec!["tmux", "select-layout", "-t", "rako-1", "tiled"],
                vec!["tmux", "attach-session", "-t", "rako-1"]]
            .iter()
            .map(|v| v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
        );
        assert!(s.attach);
    }

    #[test]
    fn large_batch_plans_windows() {
        let cmds: Vec<Command> = (0..5).map(|i| cmd(&format!("c{i}"), "true")).collect();
        let s = plan("rk", &cmds, false, Path::new("/d")).unwrap();
        assert!(s.steps[0].contains(&"-n".to_string())); // first window named
        assert!(s.steps.iter().filter(|st| st[1] == "new-window").count() == 4);
        assert!(!s.steps.iter().any(|st| st[1] == "select-layout"));
    }

    #[test]
    fn inside_tmux_joins_without_attach() {
        let s = plan("rk", &[cmd("a", "true")], true, Path::new("/d")).unwrap();
        assert_eq!(s.steps.len(), 1);
        assert_eq!(s.steps[0][1], "split-window");
        assert!(!s.attach);
    }

    #[test]
    fn limits_and_script_content() {
        assert!(plan("s", &[], false, Path::new("/d")).is_err());
        let too_many: Vec<Command> = (0..10).map(|i| cmd(&format!("c{i}"), "true")).collect();
        assert!(plan("s", &too_many, false, Path::new("/d")).is_err());

        let keep = Command { keep_open: true, ..cmd("k", "echo 'hi'") };
        let script = build_script(&keep);
        assert!(script.starts_with("#!/bin/sh\n"), "{script}");
        assert!(script.contains(r"bash -lc 'echo '\''hi'\'''"), "{script}");
        assert!(script.contains("read _"), "{script}");

        let plain_script = build_script(&cmd("p", "true"));
        assert!(!plain_script.contains("read _"));
    }
}
