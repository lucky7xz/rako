use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::table::table;
use crate::equip::{PROFILE_SUFFIX, normalize_name};
use crate::localpath::is_local;
use crate::profile::{self, Finding, Level};
use crate::text::quote;
use crate::{lair, launch, settings};

/// Processes 'rako check [path ...]': lint profile files for authoring
/// mistakes. With no arguments it checks config.toml and every equipped and
/// inventory profile. Returns exit code 1 when any error-level finding
/// exists, so deck repositories can run it in CI.
pub(super) fn handle_check_command(args: &[String]) -> i32 {
    let targets = match check_targets(&args[2..]) {
        Ok(targets) => targets,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    if targets.is_empty() {
        println!("No profile files to check.");
        return 0;
    }
    i32::from(run_checks(&mut std::io::stdout(), &targets) > 0)
}

/// Resolves the argument list to profile files. Arguments may be files or
/// directories (scanned non-recursively for *.profile.toml); no arguments
/// means config.toml, the equipped dir and the inventory, as lair lists them.
fn check_targets(args: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    if args.is_empty() {
        let config_dir = lair::config_dir().map_err(|e| format!("could not get config dir: {e}"))?;
        let names = lair::deck_files(&config_dir).map_err(|e| e.to_string())?;
        files.extend(names.iter().map(|n| config_dir.join(n)));
    }
    for a in args {
        // A file you name by path, outside rako's folder.
        let info = std::fs::metadata(a).map_err(|e| format!("cannot read {a}: {e}"))?;
        if !info.is_dir() {
            files.push(PathBuf::from(a));
            continue;
        }
        for entry in std::fs::read_dir(a).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().ends_with(PROFILE_SUFFIX) {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn base(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Lints every file, prints findings as a table, and returns the number of
/// files with error-level findings.
fn run_checks(out: &mut dyn Write, files: &[PathBuf]) -> usize {
    let (mut files_with_errors, mut total) = (0, 0);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let clashes = name_clashes(files);
    let themes = known_themes();
    let error = |msg: String| Finding { level: Level::Error, msg };

    for f in files {
        let name = base(f);
        let mut findings = match read_for_check(f) {
            Err(e) => vec![error(format!("cannot read file: {e}"))],
            Ok(src) if name == lair::CONFIG_FILE_NAME => {
                let mut findings = settings::lint(&src);
                if let Ok((base, _)) = settings::decode(&src) {
                    findings.extend(name_findings("default_shell", &base.default_shell, &base.theme, &themes));
                }
                findings
            }
            Ok(src) => {
                let mut findings = profile::lint(&src);
                if let Ok((pf, _)) = profile::decode(&src, &[]) {
                    findings.extend(name_findings("shell", pf.shell.as_deref().unwrap_or(""), &pf.theme, &themes));
                }
                findings
            }
        };
        if let Err(e) = lair::check_file_name(&name) {
            findings.push(error(e));
        }
        for msg in clashes.get(f).into_iter().flatten() {
            findings.push(Finding { level: Level::Warning, msg: msg.clone() });
        }

        if findings.is_empty() {
            rows.push(vec![name, "ok".into(), String::new()]);
            continue;
        }
        total += findings.len();
        files_with_errors += usize::from(findings.iter().any(|fd| fd.level == Level::Error));
        rows.extend(findings.into_iter().map(|fd| vec![name.clone(), fd.level.to_string(), fd.msg]));
    }

    table(out, &["File", "Level", "Finding"], &rows);
    if total > 0 {
        let _ = writeln!(
            out,
            "{total} finding(s) in {} file(s); {files_with_errors} file(s) with errors.",
            files.len()
        );
    }
    files_with_errors
}

/// The theme names rako can draw: the built-in ones and those in the user's
/// themes.toml.
fn known_themes() -> Vec<String> {
    lair::theme_names(lair::config_dir().ok().as_deref())
}

/// Warns about a shell or theme setting that names nothing rako knows. Both
/// fall back silently when rako runs: a typo in the shell runs every cell in
/// another shell, and an unknown theme draws as dracula.
fn name_findings(shell_key: &str, shell: &str, theme: &str, themes: &[String]) -> Vec<Finding> {
    let mut fs = Vec::new();
    let mut warn = |msg: String| fs.push(Finding { level: Level::Warning, msg });
    let shell = shell.trim();
    if !shell.is_empty() && !launch::known_shell(shell) {
        warn(format!(
            "{shell_key} = {} is not a shell rako knows ({}); cells run in {} instead",
            quote(shell),
            launch::shell_names().join(", "),
            launch::fallback_shell()
        ));
    }
    let theme = theme.trim();
    if !theme.is_empty() && !themes.iter().any(|t| t == theme) {
        warn(format!(
            "theme = {} is not a theme rako has; it draws as dracula (themes: {})",
            quote(theme),
            themes.join(", ")
        ));
    }
    fs
}

/// Reads a file to lint. One in rako's folder is read through lair, the way
/// the loader reads it; one named by path elsewhere, as it is.
fn read_for_check(path: &Path) -> Result<Vec<u8>, String> {
    if let Ok(dir) = lair::config_dir()
        && let Ok(rel) = path.strip_prefix(&dir)
        && is_local(rel)
    {
        return lair::read_file(&dir, rel).map_err(|e| e.to_string());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// Warns about deck files rako cannot tell apart: the same name in two
/// places, or names that differ only by case.
fn name_clashes(files: &[PathBuf]) -> BTreeMap<PathBuf, Vec<String>> {
    let decks: Vec<&PathBuf> = files.iter().filter(|f| base(f) != lair::CONFIG_FILE_NAME).collect();
    let mut clashes: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for f in &decks {
        for other in &decks {
            if other == f || normalize_name(&base(other)) != normalize_name(&base(f)) {
                continue;
            }
            let msg = if base(other) == base(f) {
                format!("also in {}/; remove one copy", other.parent().map(base).unwrap_or_default())
            } else {
                format!("clashes with {}: rako ignores case in profile names", base(other))
            };
            let list = clashes.entry((*f).clone()).or_default();
            if !list.contains(&msg) {
                list.push(msg);
            }
        }
    }
    clashes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::{DECK, TestDir};

    fn check(files: &[PathBuf]) -> (usize, String) {
        let mut out = Vec::new();
        let n = run_checks(&mut out, files);
        (n, String::from_utf8(out).unwrap())
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_clean_deck_is_ok() {
        let tmp = TestDir::new();
        let (errors, out) = check(&[tmp.write("a.profile.toml", DECK)]);
        assert_eq!(errors, 0);
        assert!(out.contains("│ a.profile.toml │ ok    │"), "{out}");
        assert!(!out.contains("finding(s)"));
    }

    // rako check is the CI gate: any deck the loader would show as broken
    // must fail it, never pass as "ok".
    #[test]
    fn rejects_what_the_loader_rejects() {
        let tmp = TestDir::new();
        let files = [
            tmp.write("grid.profile.toml", "x = 12\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"x\"\ncol = \"a\"\nrow = 0\n"),
            tmp.write("typo.profile.toml", "x = 1\nssy = 1\n[[commands]]\nname = \"a\"\ncommand = \"x\"\ncol = \"a\"\nrow = 0\n"),
            tmp.write("syntax.profile.toml", "x = [\n"),
            tmp.write("steer.profile.toml", "x = 1\ny = 1\n[[commands]]\nname = \"a\\u001b\"\ncommand = \"x\"\ncol = \"a\"\nrow = 0\n"),
            tmp.join("gone.profile.toml"),
        ];
        let (errors, out) = check(&files);
        assert_eq!(errors, 5, "{out}");
        assert!(out.contains("file(s) with errors.") && !out.contains('\x1b'));
        assert!(out.contains("cannot read file: "));
    }

    #[test]
    fn warnings_do_not_fail_the_check() {
        let tmp = TestDir::new();
        let deck = format!("shell = \"zhs\"\ntheme = \"nope\"\n{DECK}");
        let (errors, out) = check(&[tmp.write("a.profile.toml", &deck)]);
        assert_eq!(errors, 0);
        assert!(out.contains("shell = \"zhs\" is not a shell rako knows (bash, cmd, cmd.exe, fish"), "{out}");
        assert!(out.contains("theme = \"nope\" is not a theme rako has; it draws as dracula (themes: "), "{out}");
        assert!(out.contains("2 finding(s) in 1 file(s); 0 file(s) with errors."));
    }

    #[test]
    fn config_toml_is_linted_as_settings() {
        let tmp = TestDir::new();
        let cfg = tmp.write("config.toml", "default_shell = \"zhs\"\nlader = 1\n[keys]\nexplain = \"tabb\"\n");
        let (errors, out) = check(&[cfg]);
        assert_eq!(errors, 0);
        assert!(out.contains("unrecognized key(s): lader"), "{out}");
        assert!(out.contains("keys.explain = \"tabb\": it is not a key name"), "{out}");
        assert!(out.contains("default_shell = \"zhs\" is not a shell rako knows"), "{out}");
        let (errors, _) = check(&[tmp.write("sub/config.toml", "x = [")]);
        assert_eq!(errors, 1, "what sends the loader to rescue mode is an error");
    }

    #[test]
    fn names_rako_cannot_tell_apart_or_draw() {
        let tmp = TestDir::new();
        let files = [
            tmp.write("git.profile.toml", DECK),
            tmp.write("inventory/git.profile.toml", DECK),
            tmp.write("Work.profile.toml", DECK),
            tmp.write("inventory/work.profile.toml", DECK),
            tmp.write("odd\u{200d}.profile.toml", DECK),
        ];
        let (errors, out) = check(&files);
        assert_eq!(errors, 1);
        assert!(out.contains("also in inventory/; remove one copy"), "{out}");
        assert!(out.contains("clashes with work.profile.toml: rako ignores case in profile names"), "{out}");
        assert!(out.contains("file name contains U+200D"), "{out}");
    }

    #[test]
    fn targets_are_files_or_folders() {
        let tmp = TestDir::new();
        tmp.write("decks/b.profile.toml", DECK);
        tmp.write("decks/a.profile.toml", DECK);
        tmp.write("decks/readme.md", "");
        tmp.write("decks/sub/c.profile.toml", DECK);
        let single = tmp.write("single.toml", DECK);
        let dir = tmp.join("decks").to_string_lossy().into_owned();
        let got = check_targets(&strings(&[&dir, &single.to_string_lossy()])).unwrap();
        assert_eq!(got, [tmp.join("decks/a.profile.toml"), tmp.join("decks/b.profile.toml"), single]);
        assert!(check_targets(&strings(&["/no/such/file"])).unwrap_err().starts_with("cannot read /no/such/file"));
    }
}
