//! rako spec / stash / strip: bulk profile management via *.spec.toml files.
//! Mirrors drako's cli/spec.go.

use std::path::{Path, PathBuf};

use crate::config::pivot;
use crate::paths;
use crate::profiles::{self, SPEC_SUFFIX};

use super::table;

/// Read a spec's `profiles` list from a *.spec.toml document.
pub fn parse_spec(text: &str) -> Result<Vec<String>, String> {
    let t: toml::Table = text.parse().map_err(|e| format!("{e}"))?;
    match t.get("profiles") {
        Some(toml::Value::Array(a)) => Ok(a
            .iter()
            .filter_map(|v| match v {
                toml::Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect()),
        _ => Err("spec has no profiles list".into()),
    }
}

pub fn handle_spec(args: &[String]) -> i32 {
    let Some(name) = args.get(2) else {
        eprintln!("Usage: rako spec <name>");
        eprintln!("       rako spec list");
        eprintln!("  Loads a profile specification from ~/.config/rako/specs/<name>.spec.toml");
        return 1;
    };
    let config_dir = match paths::config_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    let specs_dir = paths::specs_dir(&config_dir);

    if name == "list" {
        return match list_specs(&specs_dir) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("failed to list specs: {e}");
                1
            }
        };
    }

    let Some(spec_path) = resolve_spec_path(&specs_dir, name) else {
        eprintln!("Spec not found: {name}");
        eprintln!("Please create a spec file in {}", specs_dir.display());
        eprintln!("Example content:");
        eprintln!("profiles = [\"git\", \"work\"]");
        return 1;
    };

    let listed = match read_spec_file(&spec_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("failed to parse spec: {e}");
            return 1;
        }
    };

    if let Err(e) = apply_spec(&config_dir, &listed) {
        eprintln!("failed to apply spec: {e}");
        return 1;
    }
    println!("✓ Spec '{}' applied successfully.", spec_display_name(&spec_path));
    0
}

pub fn handle_stash(args: &[String]) -> i32 {
    let Some(name) = args.get(2) else {
        eprintln!("Usage: rako stash <name>");
        eprintln!("  Stashes profiles listed in ~/.config/rako/specs/<name>.spec.toml to inventory");
        return 1;
    };
    let config_dir = match paths::config_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    let specs_dir = paths::specs_dir(&config_dir);
    let Some(spec_path) = resolve_spec_path(&specs_dir, name) else {
        eprintln!("Spec not found: {name}");
        return 1;
    };
    let listed = match read_spec_file(&spec_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("failed to parse spec: {e}");
            return 1;
        }
    };
    if let Err(e) = stash_spec(&config_dir, &listed) {
        eprintln!("failed to stash spec: {e}");
        return 1;
    }
    println!("✓ Spec '{}' stashed successfully.", spec_display_name(&spec_path));
    0
}

pub fn handle_strip(_args: &[String]) -> i32 {
    let config_dir = match paths::config_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    if let Err(e) = strip_all_profiles(&config_dir) {
        eprintln!("failed to strip profiles: {e}");
        return 1;
    }
    println!("✓ All profiles stripped successfully.");
    0
}

fn spec_display_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .trim_end_matches(SPEC_SUFFIX)
        .to_string()
}

fn read_spec_file(path: &Path) -> Result<Vec<String>, String> {
    parse_spec(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
}

/// The name and profiles of every *.spec.toml file in specs_dir.
fn list_specs(specs_dir: &Path) -> Result<(), String> {
    let entries = profiles::list_specs(specs_dir)?;
    if entries.is_empty() {
        println!("No specs found. Create one in {}", specs_dir.display());
        return Ok(());
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            let profiles_col = read_spec_file(&specs_dir.join(&e.file))
                .map(|l| l.join(", "))
                .unwrap_or_else(|_| "(unreadable)".into());
            vec![e.name.clone(), profiles_col]
        })
        .collect();
    table(&mut std::io::stdout(), &["Spec", "Profiles"], &rows);
    Ok(())
}

/// The spec file for `name` (forcing the .spec.toml suffix), if present.
fn resolve_spec_path(specs_dir: &Path, name: &str) -> Option<PathBuf> {
    let file = if name.ends_with(SPEC_SUFFIX) { name.to_string() } else { format!("{name}{SPEC_SUFFIX}") };
    let path = specs_dir.join(file);
    path.exists().then_some(path)
}

/// Equip the targets, stash the rest, and record the equipped order.
pub fn apply_spec(config_dir: &Path, target_profiles: &[String]) -> Result<(), String> {
    let res = profiles::reconcile(config_dir, target_profiles)?;
    for n in &res.equipped {
        println!("  + Equipped: {n}");
    }
    for n in &res.stashed {
        println!("  - Stored: {n}");
    }
    pivot::write_pivot_equipped_order(config_dir, target_profiles)
}

/// Move the listed profiles from equipped to inventory (unlocking any
/// locked one).
pub fn stash_spec(config_dir: &Path, target_profiles: &[String]) -> Result<(), String> {
    let pf = pivot::read_pivot(config_dir).unwrap_or_default();
    let targets: Vec<String> = target_profiles.iter().map(|p| profiles::normalize_name(p)).collect();

    for e in profiles::list(config_dir)? {
        if !targets.contains(&e.norm) {
            continue;
        }
        if profiles::normalize_name(&pf.locked) == e.norm {
            println!("  ! Unlocking profile: {}", e.name);
            if let Err(err) = pivot::write_pivot_locked(config_dir, "") {
                log::warn!("failed to unlock profile {}: {err}", e.name);
            }
        }
        match profiles::move_profile(
            config_dir,
            &e.file,
            profiles::Location::Equipped,
            profiles::Location::Inventory,
        ) {
            Ok(()) => println!("  - Stashed: {}", e.name),
            Err(err) => log::warn!("skipped stashing {}: {err}", e.name),
        }
    }
    Ok(())
}

/// Move ALL profiles to the inventory; next launch lands in rescue mode.
pub fn strip_all_profiles(config_dir: &Path) -> Result<(), String> {
    let pf = pivot::read_pivot(config_dir).unwrap_or_default();
    if !pf.locked.is_empty()
        && let Err(e) = pivot::write_pivot_locked(config_dir, "")
    {
        log::warn!("failed to unlock profile: {e}");
    }

    // Empty desired set ⇒ stash everything.
    let res = profiles::reconcile(config_dir, &[])?;
    for n in &res.stashed {
        println!("  - Stored: {n}");
    }
    pivot::write_pivot_equipped_order(config_dir, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_parsing() {
        assert_eq!(parse_spec("profiles = [\"a\", \"b\"]\n").unwrap(), vec!["a", "b"]);
        assert!(parse_spec("other = 1\n").is_err());
        assert!(parse_spec("profiles = [broken\n").is_err());
    }

    #[test]
    fn spec_apply_and_strip_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rako-spec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inventory")).unwrap();
        std::fs::write(dir.join("a.profile.toml"), "x").unwrap();
        std::fs::write(dir.join("inventory/b.profile.toml"), "x").unwrap();

        apply_spec(&dir, &["b".into()]).unwrap();
        assert!(!dir.join("a.profile.toml").exists());
        assert!(dir.join("inventory/a.profile.toml").exists());
        assert!(dir.join("b.profile.toml").exists());
        assert_eq!(pivot::read_pivot(&dir).unwrap().equipped_order, vec!["b".to_string()]);

        strip_all_profiles(&dir).unwrap();
        assert!(!dir.join("b.profile.toml").exists());
        assert!(dir.join("inventory/b.profile.toml").exists());
        assert!(pivot::read_pivot(&dir).unwrap().equipped_order.is_empty());
    }
}
