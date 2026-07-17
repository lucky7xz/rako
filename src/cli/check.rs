//! rako check: lint profile files for authoring mistakes. With no arguments
//! it checks every equipped and inventory profile. Exit code 1 when any
//! error-level finding exists, so deck repositories can run it in CI.

use std::io::Write;
use std::path::PathBuf;

use crate::config::check::{check_profile, Finding, Level};
use crate::paths;
use crate::profiles::PROFILE_SUFFIX;

use super::table;

pub fn handle(args: &[String]) -> i32 {
    let targets = match check_targets(&args[2.min(args.len())..]) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    if targets.is_empty() {
        println!("No profile files to check.");
        return 0;
    }
    if run_checks(&mut std::io::stdout(), &targets) > 0 { 1 } else { 0 }
}

/// Resolve the argument list to profile files: files or directories (scanned
/// non-recursively for *.profile.toml); no arguments means the equipped dir
/// plus inventory.
fn check_targets(args: &[String]) -> Result<Vec<PathBuf>, String> {
    let dirs_or_files: Vec<PathBuf> = if args.is_empty() {
        let config_dir = paths::config_dir().map_err(|e| format!("could not get config dir: {e}"))?;
        vec![config_dir.clone(), paths::inventory_dir(&config_dir)]
    } else {
        args.iter().map(PathBuf::from).collect()
    };

    let mut files = Vec::new();
    for a in &dirs_or_files {
        let meta = std::fs::metadata(a);
        match meta {
            Err(e) => {
                // Default targets tolerate a missing inventory dir.
                if args.is_empty() && e.kind() == std::io::ErrorKind::NotFound {
                    continue;
                }
                return Err(format!("cannot read {}: {e}", a.display()));
            }
            Ok(m) if m.is_dir() => {
                if let Ok(entries) = std::fs::read_dir(a) {
                    for e in entries.flatten() {
                        let p = e.path();
                        if p.is_file() && p.to_string_lossy().ends_with(PROFILE_SUFFIX) {
                            files.push(p);
                        }
                    }
                }
            }
            Ok(_) => files.push(a.clone()),
        }
    }
    files.sort();
    Ok(files)
}

/// Lint every file, print findings as a table, and return the number of
/// files with error-level findings.
fn run_checks(out: &mut dyn Write, files: &[PathBuf]) -> usize {
    let mut files_with_errors = 0;
    let mut total = 0;
    let mut rows: Vec<Vec<String>> = Vec::new();
    for f in files {
        let findings: Vec<Finding> = match std::fs::read_to_string(f) {
            Err(e) => vec![Finding { level: Level::Error, msg: format!("cannot read file: {e}") }],
            Ok(src) => check_profile(&src),
        };
        let base = f.file_name().unwrap_or_default().to_string_lossy().into_owned();

        if findings.is_empty() {
            rows.push(vec![base, "ok".into(), String::new()]);
            continue;
        }
        let mut has_error = false;
        for fd in findings {
            if fd.level == Level::Error {
                has_error = true;
            }
            rows.push(vec![base.clone(), fd.level.to_string(), fd.msg]);
            total += 1;
        }
        if has_error {
            files_with_errors += 1;
        }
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
