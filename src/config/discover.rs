//! Profile discovery and overlay. Mirrors drako's internal/config/discover.go.

use std::path::Path;

use crate::profiles::PROFILE_SUFFIX;

use super::de;
use super::types::{Config, ProfileFile, ProfileInfo, ProfileParseError};

/// Check a profile has at least one command and x/y in 1-9. Returns the list
/// of problems (empty = valid). `raw` is used only for line-number hints.
pub fn validate_profile_file(pf: &ProfileFile, raw: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if pf.commands.is_empty() {
        problems.push("needs at least one command".to_string());
    }
    for (key, val) in [("x", pf.x), ("y", pf.y)] {
        if (1..=9).contains(&val) {
            continue;
        }
        let mut msg = format!("{key} = {val} is invalid (must be 1-9)");
        if let Some(line) = find_key_line(raw, key) {
            msg.push_str(&format!(" (line {line})"));
        }
        problems.push(msg);
    }
    problems
}

/// The 1-based line of a `key =` / `key=` assignment, if any.
fn find_key_line(raw: &str, key: &str) -> Option<usize> {
    for (i, line) in raw.lines().enumerate() {
        let t = line.trim();
        if t.starts_with(&format!("{key}=")) || t.starts_with(&format!("{key} =")) {
            return Some(i + 1);
        }
    }
    None
}

/// Report whether the file at `path` parses and validates as a profile.
/// Used for immediate feedback after in-app edits.
pub fn check_profile_file(path: &Path, target: &str) -> Result<(), String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("could not read file: {e}"))?;
    let pf = de::parse_profile(&raw, target).map_err(|e| format!("invalid TOML: {e}"))?;
    let problems = validate_profile_file(&pf, &raw);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Scan `config_dir` for *.profile.toml files: parseable profiles sorted by
/// name, plus a parse-error entry for every file that fails to load.
pub fn discover_profiles_with_errors(
    config_dir: &Path,
    target: &str,
) -> (Vec<ProfileInfo>, Vec<ProfileParseError>) {
    let mut profiles = Vec::new();
    let mut broken = Vec::new();
    let Ok(entries) = std::fs::read_dir(config_dir) else {
        return (profiles, broken);
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| !e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(PROFILE_SUFFIX))
        .collect();
    names.sort();

    for file_name in names {
        let full_path = config_dir.join(&file_name);
        let profile_name = file_name.trim_end_matches(PROFILE_SUFFIX).to_string();
        let fail = |err: String| ProfileParseError {
            name: profile_name.clone(),
            path: full_path.to_string_lossy().into_owned(),
            err,
        };
        let raw = match std::fs::read_to_string(&full_path) {
            Ok(raw) => raw,
            Err(e) => {
                broken.push(fail(e.to_string()));
                continue;
            }
        };
        let pf = match de::parse_profile(&raw, target) {
            Ok(pf) => pf,
            Err(e) => {
                broken.push(fail(e));
                continue;
            }
        };
        let problems = validate_profile_file(&pf, &raw);
        if !problems.is_empty() {
            broken.push(fail(problems.join("; ")));
            continue;
        }
        profiles.push(ProfileInfo {
            name: profile_name,
            path: full_path.to_string_lossy().into_owned(),
            profile: pf,
        });
    }
    (profiles, broken)
}

/// Layer a profile on top of the base settings: grid size and commands
/// always come from the profile; theme, header art and shell only when the
/// profile sets them.
pub fn apply_profile_overlay(base: &Config, profile: &ProfileFile) -> Config {
    let mut cfg = base.clone();
    cfg.x = profile.x;
    cfg.y = profile.y;
    if !profile.theme.trim().is_empty() {
        cfg.theme = profile.theme.clone();
    }
    if profile.header_art.is_some() {
        cfg.header_art = profile.header_art.clone();
    }
    if let Some(shell) = &profile.shell {
        cfg.default_shell = shell.clone();
    }
    cfg.commands = profile.commands.clone();
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_needs_command_and_grid_dims() {
        let empty = ProfileFile::default();
        let problems = validate_profile_file(&empty, "x = 0\ny = 0\n");
        assert!(problems.iter().any(|p| p.contains("needs at least one command")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("x = 0 is invalid (must be 1-9)")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("(line 1)")), "{problems:?}");

        let ok = de::parse_profile(
            "x = 3\ny = 3\n[[commands]]\nname = \"a\"\ncommand = \"c\"\ncol = \"a\"\n",
            "linux_generic",
        )
        .unwrap();
        assert!(validate_profile_file(&ok, "").is_empty());

        let big = de::parse_profile(
            "x = 10\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"c\"\ncol = \"a\"\n",
            "linux_generic",
        )
        .unwrap();
        assert!(!validate_profile_file(&big, "").is_empty());
    }

    #[test]
    fn discovery_sorts_skips_and_reports_broken() {
        let dir = std::env::temp_dir().join(format!("rako-discover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inventory")).unwrap();
        std::fs::create_dir_all(dir.join("collection")).unwrap();
        let valid = "x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"c\"\ncol = \"a\"\n";
        std::fs::write(dir.join("zeta.profile.toml"), valid).unwrap();
        std::fs::write(dir.join("alpha.profile.toml"), valid).unwrap();
        std::fs::write(dir.join("broken.profile.toml"), "x = [nope\n").unwrap();
        std::fs::write(dir.join("invalid.profile.toml"), "x = 0\ny = 1\n").unwrap();
        std::fs::write(dir.join("notaprofile.toml"), valid).unwrap();
        std::fs::write(dir.join("inventory").join("stashed.profile.toml"), valid).unwrap();
        std::fs::write(dir.join("collection").join("hidden.profile.toml"), valid).unwrap();

        let (profiles, broken) = discover_profiles_with_errors(&dir, "linux_generic");
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "zeta"]);
        let broken_names: Vec<&str> = broken.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(broken_names, vec!["broken", "invalid"]);
    }

    #[test]
    fn overlay_rules() {
        let base = Config {
            theme: "base-theme".into(),
            default_shell: "bash".into(),
            numb_modifier: "alt".into(),
            env_whitelist: vec!["PATH".into()],
            ..Default::default()
        };
        let plain = ProfileFile {
            x: 2,
            y: 3,
            commands: vec![super::super::types::Command { name: "c".into(), ..Default::default() }],
            ..Default::default()
        };
        let cfg = apply_profile_overlay(&base, &plain);
        assert_eq!((cfg.x, cfg.y), (2, 3));
        assert_eq!(cfg.theme, "base-theme"); // empty profile theme keeps base
        assert_eq!(cfg.default_shell, "bash");
        assert_eq!(cfg.commands.len(), 1);
        assert_eq!(cfg.env_whitelist, vec!["PATH".to_string()]); // untouched

        let styled = ProfileFile {
            x: 1,
            y: 1,
            theme: "nord".into(),
            header_art: Some("ART".into()),
            shell: Some("fish".into()),
            ..Default::default()
        };
        let cfg2 = apply_profile_overlay(&base, &styled);
        assert_eq!(cfg2.theme, "nord");
        assert_eq!(cfg2.header_art.as_deref(), Some("ART"));
        assert_eq!(cfg2.default_shell, "fish");
    }
}
