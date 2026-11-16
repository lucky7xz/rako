use std::collections::HashSet;

use super::names::{Entry, MAX_EQUIPPED, normalize_name};

/// One of rako's profile-file locations under the config dir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Location {
    Equipped,  // config dir root: profiles the TUI loads
    Inventory, // …/inventory: stashed profiles
    Trash,     // …/trash: purged profiles
}

/// What a reconcile changed, by display name (suffix trimmed).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub equipped: Vec<String>, // equipped from the inventory
    pub stashed: Vec<String>,  // stashed to the inventory
}

/// One file relocation between locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub file: String,
    pub from: Location,
    pub to: Location,
}

/// The equipped total a plan would leave behind. Counting the plan's outcome
/// rather than the desired names keeps names that match no file in either
/// location from inflating the total.
pub fn final_count(equipped: usize, moves: &[Move]) -> usize {
    let arriving = moves.iter().filter(|m| m.to == Location::Equipped).count();
    (equipped + arriving).saturating_sub(moves.len() - arriving)
}

/// Rejects a plan that would push the equipped count past MAX_EQUIPPED. The
/// rule is monotonic rather than an invariant: someone already over the cap
/// (profiles copied in by hand, a config predating the cap, or a confirmed
/// over-cap spec) can still reorder and stash; only growth is refused, so the
/// overflow drains but never returns.
pub fn check_cap(equipped: usize, moves: &[Move]) -> Result<(), String> {
    let total = final_count(equipped, moves);
    if total > MAX_EQUIPPED && total > equipped {
        return Err(format!("at most {MAX_EQUIPPED} profiles equipped (got {total}); stash some first"));
    }
    Ok(())
}

/// The on-disk filenames of entries.
pub fn files(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|e| e.file.clone()).collect()
}

/// Computes the moves needed so that exactly the desired profiles are
/// equipped. equipped and inventory are the current filenames in each
/// location; desired is a list of profile references (any form normalize_name
/// accepts). It performs no I/O. Stashes come first, so a run that stops
/// partway never has more decks equipped than at its start or its end.
pub fn plan_reconcile(equipped: &[String], inventory: &[String], desired: &[String]) -> Vec<Move> {
    let want: HashSet<String> = desired.iter().map(|d| normalize_name(d)).collect();
    let stash = equipped.iter().filter(|f| !want.contains(&normalize_name(f))).map(|f| Move {
        file: f.clone(),
        from: Location::Equipped,
        to: Location::Inventory,
    });
    let equip = inventory.iter().filter(|f| want.contains(&normalize_name(f))).map(|f| Move {
        file: f.clone(),
        from: Location::Inventory,
        to: Location::Equipped,
    });
    stash.chain(equip).collect()
}

/// Says where an arriving profile called file lands, under which name, and
/// whether it replaces a copy: over the copy that is already there, equipped
/// or in the inventory (keeping that copy's spelling), so there is never a
/// second one; else equipped while fewer than MAX_EQUIPPED are; else the
/// inventory.
pub fn place(equipped: &[Entry], stashed: &[Entry], file: &str) -> (Location, String, bool) {
    let norm = normalize_name(file);
    if let Some(e) = equipped.iter().find(|e| e.norm == norm) {
        return (Location::Equipped, e.file.clone(), true);
    }
    if let Some(e) = stashed.iter().find(|e| e.norm == norm) {
        return (Location::Inventory, e.file.clone(), true);
    }
    if equipped.len() < MAX_EQUIPPED {
        return (Location::Equipped, file.to_string(), false);
    }
    (Location::Inventory, file.to_string(), false)
}

#[cfg(test)]
mod tests {
    use super::super::PROFILE_SUFFIX;
    use super::*;

    fn names(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn mv(file: &str, from: Location, to: Location) -> Move {
        Move { file: file.into(), from, to }
    }

    #[test]
    fn plan_reconcile_equips_and_stashes() {
        assert_eq!(
            plan_reconcile(&[], &names(&["git.profile.toml"]), &names(&["git"])),
            [mv("git.profile.toml", Location::Inventory, Location::Equipped)]
        );
        assert_eq!(
            plan_reconcile(&names(&["git.profile.toml", "docker.profile.toml"]), &[], &names(&["git"])),
            [mv("docker.profile.toml", Location::Equipped, Location::Inventory)]
        );
        // core is unlisted, so it is stashed like any deck.
        assert_eq!(
            plan_reconcile(&names(&["core.profile.toml", "git.profile.toml"]), &[], &names(&["git"])),
            [mv("core.profile.toml", Location::Equipped, Location::Inventory)]
        );
    }

    #[test]
    fn stashes_come_first() {
        let moves = plan_reconcile(&names(&["a.profile.toml"]), &names(&["b.profile.toml"]), &names(&["b"]));
        assert_eq!(moves[0].to, Location::Inventory);
        assert_eq!(moves[1].to, Location::Equipped);
    }

    fn profile_files(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix}{i}{PROFILE_SUFFIX}")).collect()
    }

    fn profile_names(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix}{i}")).collect()
    }

    #[test]
    fn check_cap_refuses_growth_only() {
        let both = |a: Vec<String>, b: Vec<String>| [a, b].concat();
        for (name, equipped, inventory, desired, want_err) in [
            (
                "filling up to the cap is fine",
                profile_files("eq", 3),
                profile_files("inv", 6),
                both(profile_names("eq", 3), profile_names("inv", 6)),
                false,
            ),
            (
                "growing past the cap is refused",
                profile_files("eq", 3),
                profile_files("inv", 9),
                both(profile_names("eq", 3), profile_names("inv", 9)),
                true,
            ),
            ("an over-cap list may shrink", profile_files("eq", 15), vec![], profile_names("eq", 12), false),
            ("an over-cap list may reorder", profile_files("eq", 15), vec![], profile_names("eq", 15), false),
            (
                "an over-cap list may not grow",
                profile_files("eq", 15),
                profile_files("inv", 1),
                both(profile_names("eq", 15), profile_names("inv", 1)),
                true,
            ),
            // Why the cap counts the plan's outcome rather than the desired
            // names: a spec may name profiles that exist in neither location.
            (
                "names matching no file don't count",
                profile_files("eq", 3),
                vec![],
                both(profile_names("eq", 3), profile_names("ghost", 9)),
                false,
            ),
        ] {
            let moves = plan_reconcile(&equipped, &inventory, &desired);
            assert_eq!(check_cap(equipped.len(), &moves).is_err(), want_err, "{name}");
        }
    }

    #[test]
    fn place_rule() {
        let entry = |file: &str| Entry { file: file.into(), name: String::new(), norm: normalize_name(file) };
        let full: Vec<Entry> = (0..MAX_EQUIPPED).map(|i| entry(&format!("e{i}.profile.toml"))).collect();

        assert_eq!(place(&[], &[], "new.profile.toml"), (Location::Equipped, "new.profile.toml".into(), false));
        assert_eq!(
            place(&[entry("Git.profile.toml")], &[], "git.profile.toml"),
            (Location::Equipped, "Git.profile.toml".into(), true),
            "over the equipped copy, keeping its spelling"
        );
        assert_eq!(
            place(&[], &[entry("Git.profile.toml")], "git.profile.toml"),
            (Location::Inventory, "Git.profile.toml".into(), true),
            "over the stashed copy"
        );
        assert_eq!(
            place(&full, &[], "new.profile.toml"),
            (Location::Inventory, "new.profile.toml".into(), false),
            "the inventory once nine are equipped"
        );
        assert_eq!(
            place(&full, &[], "e3.profile.toml"),
            (Location::Equipped, "e3.profile.toml".into(), true),
            "a full deck still takes a replacement"
        );
    }
}
