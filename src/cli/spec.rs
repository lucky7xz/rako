use std::io::Write;
use std::path::Path;

use super::confirm_action;
use super::table::table;
use crate::equip::{Location, MAX_EQUIPPED, SPEC_SUFFIX, normalize_name};
use crate::lair;

/// Clears the anchor when it points at name, and says so. Every path that
/// unequips or removes a profile has to call this: an anchor left aimed at a
/// profile that is no longer equipped can't be resolved on the next load,
/// which drops that launch into the rescue grid.
///
/// name may be a bare name or a path: purge's interactive mode passes
/// "inventory/x.profile.toml", and normalize_name strips suffixes but not
/// directories.
pub(super) fn unlock_if_locked(config_dir: &Path, name: &str) {
    let Ok(pf) = lair::read_pivot_profile(config_dir) else { return };
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if pf.locked.is_empty() || normalize_name(&pf.locked) != normalize_name(base) {
        return;
    }
    println!("  ! Lifting the anchor on profile: {}", pf.locked);
    if let Err(e) = lair::write_pivot_locked(config_dir, "") {
        log::warn!("Warning: failed to unlock profile {}: {e}", pf.locked);
    }
}

fn config_dir_or_say() -> Option<std::path::PathBuf> {
    lair::config_dir().map_err(|e| eprintln!("could not get config dir: {e}")).ok()
}

pub(super) fn handle_spec_command(args: &[String]) -> i32 {
    let Some(spec_name) = args.get(2) else {
        eprintln!("Usage: rako spec <name>");
        eprintln!("       rako spec list");
        eprintln!("  Loads a profile specification from ~/.config/rako/specs/<name>.spec.toml");
        return 1;
    };
    let Some(config_dir) = config_dir_or_say() else { return 1 };

    if spec_name == "list" {
        return match list_specs(&config_dir, &mut std::io::stdout()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("failed to list specs: {e}");
                1
            }
        };
    }

    let Some(file) = resolve_spec_file(&config_dir, spec_name) else {
        eprintln!("Spec not found: {spec_name}");
        eprintln!("Please create a spec file in {}", lair::specs_dir(&config_dir).display());
        eprintln!("Example content:");
        eprintln!("profiles = [\"git\", \"work\"]");
        return 1;
    };
    let spec_profiles = match lair::load_spec(&config_dir, &file) {
        Ok(profiles) => profiles,
        Err(e) => {
            eprintln!("failed to parse spec: {e}");
            return 1;
        }
    };

    // A spec declares a whole configuration, so it may legitimately want more
    // profiles than the leader chords can address. Say what that costs and
    // let the user decide, rather than refusing to express what the file says.
    let planned = match lair::planned_equipped_count(&config_dir, &spec_profiles) {
        Ok(planned) => planned,
        Err(e) => {
            eprintln!("failed to inspect spec: {e}");
            return 1;
        }
    };
    let over_cap = planned > MAX_EQUIPPED;
    if over_cap {
        println!("\n⚠️  This spec equips {planned} profiles, over rako's limit of {MAX_EQUIPPED}.");
        println!("    Profiles {}-{planned} will be reachable only by cycling (o / p),", MAX_EQUIPPED + 1);
        println!("    not by the leader + 1-9 chord.\n");
        if !confirm_action("Proceed anyway?") {
            println!("Cancelled.");
            return 1;
        }
    }

    if let Err(e) = apply_spec(&config_dir, &spec_profiles, over_cap) {
        eprintln!("failed to apply spec: {e}");
        return 1;
    }
    println!("✓ Spec '{}' applied successfully.", file.trim_end_matches(SPEC_SUFFIX));
    0
}

pub(super) fn handle_stash_command(args: &[String]) -> i32 {
    let Some(spec_name) = args.get(2) else {
        eprintln!("Usage: rako stash <name>");
        eprintln!("  Stashes profiles listed in ~/.config/rako/specs/<name>.spec.toml to inventory");
        return 1;
    };
    let Some(config_dir) = config_dir_or_say() else { return 1 };
    let Some(file) = resolve_spec_file(&config_dir, spec_name) else {
        eprintln!("Spec not found: {spec_name}");
        return 1;
    };
    let spec_profiles = match lair::load_spec(&config_dir, &file) {
        Ok(profiles) => profiles,
        Err(e) => {
            eprintln!("failed to parse spec: {e}");
            return 1;
        }
    };
    if let Err(e) = stash_spec(&config_dir, &spec_profiles) {
        eprintln!("failed to stash spec: {e}");
        return 1;
    }
    println!("✓ Spec '{}' stashed successfully.", file.trim_end_matches(SPEC_SUFFIX));
    0
}

pub(super) fn handle_strip_command(args: &[String]) -> i32 {
    if args.len() != 2 {
        eprintln!("Usage: rako strip");
        eprintln!("  Moves ALL equipped profiles to inventory; it takes no arguments.");
        return 1;
    }
    let Some(config_dir) = config_dir_or_say() else { return 1 };
    if let Err(e) = strip_all_profiles(&config_dir) {
        eprintln!("failed to strip profiles: {e}");
        return 1;
    }
    println!("✓ All profiles stripped successfully.");
    0
}

/// Writes the name and profiles of every *.spec.toml file in config_dir's
/// specs folder. The name shown is the filename with the .spec.toml suffix
/// removed: exactly what "rako spec <name>" expects.
fn list_specs(config_dir: &Path, out: &mut dyn Write) -> Result<(), String> {
    let specs = lair::discover_specs(config_dir).map_err(|e| e.to_string())?;
    if specs.is_empty() {
        let _ = writeln!(out, "No specs found. Create one in {}", lair::specs_dir(config_dir).display());
        return Ok(());
    }
    let rows: Vec<Vec<String>> = specs
        .into_iter()
        .map(|s| vec![s.name, if s.err.is_some() { "(unreadable)".to_string() } else { s.profiles.join(", ") }])
        .collect();
    table(out, &["Spec", "Profiles"], &rows);
    Ok(())
}

/// Finds the spec file for name (forcing the .spec.toml suffix) in the specs
/// folder, and returns its file name.
fn resolve_spec_file(config_dir: &Path, name: &str) -> Option<String> {
    let file = if name.ends_with(SPEC_SUFFIX) { name.to_string() } else { format!("{name}{SPEC_SUFFIX}") };
    lair::exists(config_dir, Path::new(lair::SPECS_DIR_NAME).join(&file)).then_some(file)
}

fn stash_spec(config_dir: &Path, target_profiles: &[String]) -> Result<(), String> {
    let targets: Vec<String> = target_profiles.iter().map(|p| normalize_name(p)).collect();
    // Move the equipped profiles that are in the target set to the inventory.
    let equipped = lair::list(config_dir, Location::Equipped).map_err(|e| e.to_string())?;
    let mut failed = Vec::new();
    for e in equipped.iter().filter(|e| targets.contains(&e.norm)) {
        match lair::move_file(config_dir, &e.file, Location::Equipped, Location::Inventory) {
            Err(err) => failed.push(format!("could not stash {}: {err}", e.name)),
            Ok(()) => {
                println!("  - Stashed: {}", e.name);
                unlock_if_locked(config_dir, &e.name);
            }
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
}

/// Equips target_profiles and stashes the rest. allow_over_cap lifts the
/// MAX_EQUIPPED ceiling and must only be set once the user has confirmed the
/// overflow: see handle_spec_command.
fn apply_spec(config_dir: &Path, target_profiles: &[String], allow_over_cap: bool) -> Result<(), String> {
    // A spec that matches no deck would stash everything; strip is the command for that.
    let missing = lair::unmatched(config_dir, target_profiles).map_err(|e| e.to_string())?;
    if target_profiles.is_empty() {
        return Err("the spec lists no profiles; nothing changed (rako strip stashes everything)".to_string());
    }
    if missing.len() == target_profiles.len() {
        return Err(format!("none of the spec's profiles are installed ({}); nothing changed", missing.join(", ")));
    }
    if !missing.is_empty() {
        println!("  ! Skipped (not installed): {}", missing.join(", "));
    }

    // Equip the targets, stash the rest: file moves live in lair; the CLI
    // keeps the pivot bookkeeping and feedback. res holds the moves made
    // before any failure; their anchors still need lifting.
    let (res, result) = if allow_over_cap {
        lair::reconcile_over_cap(config_dir, target_profiles)
    } else {
        lair::reconcile(config_dir, target_profiles)
    };
    for n in &res.equipped {
        println!("  + Equipped: {n}");
    }
    for n in &res.stashed {
        println!("  - Stored: {n}");
        // Only what actually left the equipped dir: a spec that keeps the
        // anchored profile equipped must leave the anchor alone.
        unlock_if_locked(config_dir, n);
    }
    result.map_err(|e| e.to_string())?;
    lair::write_pivot_equipped_order(config_dir, target_profiles).map_err(|e| e.to_string())
}

fn strip_all_profiles(config_dir: &Path) -> Result<(), String> {
    // Read the current anchor; lift it if set.
    let pf = lair::read_pivot_profile(config_dir).unwrap_or_else(|e| {
        log::warn!("Warning: could not read pivot profile: {e}");
        Default::default()
    });
    if !pf.locked.is_empty() {
        println!("  ! Lifting the anchor on profile: {}", pf.locked);
        if let Err(e) = lair::write_pivot_locked(config_dir, "") {
            log::warn!("Warning: failed to unlock profile: {e}");
        }
    }
    // Empty desired set: stash everything.
    let (res, result) = lair::reconcile(config_dir, &[]);
    result.map_err(|e| e.to_string())?;
    for n in &res.stashed {
        println!("  - Stored: {n}");
    }
    // Empty pivot order: the next launch lands in rescue mode.
    lair::write_pivot_equipped_order(config_dir, &[]).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::{DECK, TestDir};

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn decks(equipped: &[&str], stashed: &[&str]) -> TestDir {
        let tmp = TestDir::new();
        for name in equipped {
            tmp.write(&format!("{name}.profile.toml"), DECK);
        }
        for name in stashed {
            tmp.write(&format!("inventory/{name}.profile.toml"), DECK);
        }
        tmp
    }

    fn equipped(tmp: &TestDir) -> Vec<String> {
        lair::list(tmp.path(), Location::Equipped).unwrap().into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn apply_equips_the_spec_stashes_the_rest_and_records_the_order() {
        let tmp = decks(&["core", "old"], &["git", "work"]);
        lair::write_pivot_locked(tmp.path(), "old").unwrap();
        apply_spec(tmp.path(), &strings(&["work", "git", "ghost"]), false).unwrap();
        assert_eq!(equipped(&tmp), ["git", "work"]);
        let pivot = lair::read_pivot_profile(tmp.path()).unwrap();
        assert_eq!(pivot.equipped_order, ["work", "git", "ghost"]);
        assert_eq!(pivot.locked, "", "the anchor on a stashed profile is lifted");
    }

    // A spec that keeps the anchored profile equipped leaves the anchor alone.
    #[test]
    fn apply_keeps_an_anchor_that_stays_equipped() {
        let tmp = decks(&["core", "work"], &[]);
        lair::write_pivot_locked(tmp.path(), "work").unwrap();
        apply_spec(tmp.path(), &strings(&["work"]), false).unwrap();
        assert_eq!(lair::read_pivot_profile(tmp.path()).unwrap().locked, "work");
    }

    // A spec that matches no deck would stash everything; strip is the
    // command for that.
    #[test]
    fn apply_refuses_a_spec_that_would_strip() {
        let tmp = decks(&["core"], &[]);
        let err = apply_spec(tmp.path(), &[], false).unwrap_err();
        assert!(err.starts_with("the spec lists no profiles; nothing changed"), "{err}");
        let err = apply_spec(tmp.path(), &strings(&["ghost", "ghoul"]), false).unwrap_err();
        assert_eq!(err, "none of the spec's profiles are installed (ghost, ghoul); nothing changed");
        assert_eq!(equipped(&tmp), ["core"]);
    }

    #[test]
    fn apply_respects_the_cap_unless_confirmed() {
        let many: Vec<String> = (0..10).map(|i| format!("d{i}")).collect();
        let names: Vec<&str> = many.iter().map(String::as_str).collect();
        let tmp = decks(&[], &names);
        assert!(apply_spec(tmp.path(), &many, false).unwrap_err().contains("at most 9 profiles equipped"));
        assert!(equipped(&tmp).is_empty());
        apply_spec(tmp.path(), &many, true).unwrap();
        assert_eq!(equipped(&tmp).len(), 10);
    }

    #[test]
    fn stash_moves_only_the_specs_profiles() {
        let tmp = decks(&["core", "git", "work"], &[]);
        lair::write_pivot_locked(tmp.path(), "git").unwrap();
        stash_spec(tmp.path(), &strings(&["Git", "ghost"])).unwrap();
        assert_eq!(equipped(&tmp), ["core", "work"]);
        assert_eq!(lair::read_pivot_profile(tmp.path()).unwrap().locked, "");
    }

    #[test]
    fn strip_stashes_everything_and_lifts_the_anchor() {
        let tmp = decks(&["core", "git"], &["work"]);
        lair::write_pivot_locked(tmp.path(), "core").unwrap();
        lair::write_pivot_equipped_order(tmp.path(), &strings(&["git", "core"])).unwrap();
        strip_all_profiles(tmp.path()).unwrap();
        assert!(equipped(&tmp).is_empty());
        assert_eq!(lair::list(tmp.path(), Location::Inventory).unwrap().len(), 3);
        assert_eq!(lair::read_pivot_profile(tmp.path()).unwrap(), Default::default());
    }

    #[test]
    fn specs_are_listed_and_found_by_name() {
        let tmp = TestDir::new();
        let mut out = Vec::new();
        list_specs(tmp.path(), &mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).starts_with("No specs found. Create one in "));

        tmp.write("specs/dev.spec.toml", "profiles = [\"git\", \"work\"]\n");
        tmp.write("specs/bad.spec.toml", "profiles = [\n");
        let mut out = Vec::new();
        list_specs(tmp.path(), &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("│ bad  │ (unreadable) │") && out.contains("│ dev  │ git, work    │"), "{out}");

        assert_eq!(resolve_spec_file(tmp.path(), "dev").as_deref(), Some("dev.spec.toml"));
        assert_eq!(resolve_spec_file(tmp.path(), "dev.spec.toml").as_deref(), Some("dev.spec.toml"));
        assert_eq!(resolve_spec_file(tmp.path(), "nope"), None);
        assert_eq!(resolve_spec_file(tmp.path(), "../config"), None);
    }
}
