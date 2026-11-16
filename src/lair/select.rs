//! Profile selection policy, factored out of load_config so each rule is a
//! pure function: same inputs, same choice, no filesystem.

use std::path::Path;

use super::{ProfileInfo, ProfileParseError};
use crate::equip::{self, normalize_name};
use crate::settings::{self, Config};

/// Arranges profiles in the pivot's equipped order, the same equip::order the
/// inventory uses, so the two never disagree.
pub(super) fn reorder_by_pivot(profiles: Vec<ProfileInfo>, order: &[String]) -> Vec<ProfileInfo> {
    let names: Vec<String> = profiles.iter().map(|p| p.name.clone()).collect();
    let mut left: Vec<Option<ProfileInfo>> = profiles.into_iter().map(Some).collect();
    equip::order(&names, order)
        .iter()
        .filter_map(|n| {
            let i = left.iter().position(|p| p.as_ref().is_some_and(|p| &p.name == n))?;
            left[i].take()
        })
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ProfileRequest {
    /// The profile to activate; empty means "the first one".
    pub name: String,
    /// A higher-priority source named this, but it is not equipped.
    pub dropped: String,
    pub from_pivot: bool,
    /// The lock names something unequipped; clear it on disk.
    pub stale_lock: bool,
}

/// Picks which profile to activate: pivot lock > RAKO_PROFILE env >
/// config.toml profile. A source naming an unequipped profile is skipped
/// rather than honoured and then failed: falling through is what a precedence
/// list is for.
pub(super) fn resolve_requested(
    pivot_locked: &str,
    env_profile: &str,
    cfg_profile: &str,
    available: &[ProfileInfo],
    broken: &[ProfileParseError],
) -> ProfileRequest {
    let unparsable = |name: &str| broken.iter().any(|b| normalize_name(&b.name) == normalize_name(name));
    let mut req = ProfileRequest::default();
    for (name, pivot) in [(pivot_locked.trim(), true), (env_profile.trim(), false), (cfg_profile.trim(), false)] {
        if name.is_empty() {
            continue;
        }
        if select_profile(available, name).is_some() {
            req.name = name.to_string();
            req.from_pivot = pivot;
            return req;
        }
        if unparsable(name) {
            continue; // still equipped, reported as broken; a lock on it waits for the fix
        }
        if req.dropped.is_empty() {
            req.dropped = name.to_string();
        }
        if pivot {
            req.stale_lock = true;
        }
    }
    req
}

/// Produces the effective config by overlaying the active profile on base.
/// Every discovered deck has a grid (the loader refuses one without), so the
/// overlay cannot fail; a flawed deck loads and carries its flaws. With no
/// profiles the rescue config is used; the second value reports it.
pub(super) fn build_effective(
    base: &Config,
    profiles: &[ProfileInfo],
    active_index: usize,
    config_dir: &Path,
) -> (Config, bool) {
    let Some(selected) = profiles.get(active_index) else {
        let mut effective = settings::rescue_config(config_dir);
        effective.apply_defaults();
        return (effective, true);
    };
    let mut effective = settings::apply_profile_overlay(base, &selected.profile);
    effective.apply_defaults();
    log::info!("Applied profile overlay: {}", selected.name);
    (effective, false)
}

/// Finds requested among profiles by normalized name. An empty request means
/// the first profile; None only when a non-empty request matches nothing.
pub(super) fn select_profile(profiles: &[ProfileInfo], requested: &str) -> Option<usize> {
    let target = normalize_name(requested);
    if target.is_empty() {
        return Some(0);
    }
    profiles.iter().position(|p| normalize_name(&p.name) == target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile;

    fn infos(names: &[&str]) -> Vec<ProfileInfo> {
        names.iter().map(|n| ProfileInfo { name: n.to_string(), ..ProfileInfo::default() }).collect()
    }

    fn names(profiles: &[ProfileInfo]) -> Vec<&str> {
        profiles.iter().map(|p| p.name.as_str()).collect()
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reorder_by_pivot_rule() {
        let got = reorder_by_pivot(infos(&["alpha", "beta", "gamma"]), &strings(&["gamma", "ghost", "Alpha"]));
        assert_eq!(names(&got), ["gamma", "alpha", "beta"]);
        assert_eq!(names(&reorder_by_pivot(infos(&["b", "a"]), &[])), ["a", "b"]);
    }

    // Two decks whose names differ only in case are two decks on a
    // case-sensitive filesystem; ordering must not drop one of them.
    #[test]
    fn reorder_by_pivot_keeps_case_variants() {
        let got = reorder_by_pivot(infos(&["Work", "work", "zed"]), &strings(&["work"]));
        assert_eq!(got.len(), 3);
        let mut seen = names(&got);
        seen.sort();
        assert_eq!(seen, ["Work", "work", "zed"]);
    }

    #[test]
    fn resolve_requested_precedence() {
        let available = infos(&["core", "work", "play"]);
        let broken = [ProfileParseError { name: "typo".into(), ..Default::default() }];
        let req = |pivot: &str, env: &str, cfg: &str| resolve_requested(pivot, env, cfg, &available, &broken);

        let r = req("work", "play", "core");
        assert_eq!((r.name.as_str(), r.from_pivot, r.stale_lock), ("work", true, false), "the lock wins");
        let r = req("", "play", "core");
        assert_eq!((r.name.as_str(), r.from_pivot), ("play", false), "then the environment");
        assert_eq!(req("", "", "Core.profile.toml").name, "Core.profile.toml", "then config.toml, matched loosely");
        assert_eq!(req("", "", ""), ProfileRequest::default(), "nothing asked: the first one");

        // A lock on a deck that is gone is stale and named; the next source decides.
        let r = req("gone", "play", "");
        assert_eq!((r.name.as_str(), r.dropped.as_str(), r.stale_lock), ("play", "gone", true));
        // A session naming a stashed deck falls through and is named, with no lock to clear.
        let r = req("", "gone", "core");
        assert_eq!((r.name.as_str(), r.dropped.as_str(), r.stale_lock), ("core", "gone", false));
        // The first source that failed is the one named.
        assert_eq!(req("gone1", "gone2", "").dropped, "gone1");
        // A broken deck is not gone: the lock on it waits for the fix.
        let r = req("typo", "", "");
        assert_eq!((r.name.as_str(), r.dropped.as_str(), r.stale_lock), ("", "", false));
    }

    #[test]
    fn build_effective_applies_the_selected_profile() {
        let mut base = Config { theme: "nord".into(), ..Config::default() };
        base.apply_defaults();
        let mut profiles = infos(&["a", "b"]);
        profiles[1].profile = profile::File {
            x: 2,
            y: 4,
            commands: vec![profile::Command { name: "far".into(), col: "d".into(), row: 9, ..Default::default() }],
            ..Default::default()
        };
        let (cfg, rescue) = build_effective(&base, &profiles, 1, Path::new("/c"));
        assert!(!rescue);
        assert_eq!((cfg.x, cfg.y, cfg.theme.as_str()), (2, 4, "nord"));
        assert_eq!(cfg.commands.len(), 1, "a deck with a cell outside its grid is still the deck asked for");
    }

    #[test]
    fn build_effective_with_no_profiles_is_rescue() {
        let (cfg, rescue) = build_effective(&Config::default(), &[], 0, Path::new("/c"));
        assert!(rescue);
        assert_eq!(cfg.commands[0].name, "Exit Rescue Mode");
        assert!(!cfg.keys.nav_up.is_empty(), "defaults are applied");
    }

    #[test]
    fn select_profile_rule() {
        let profiles = infos(&["core", "Work"]);
        assert_eq!(select_profile(&profiles, ""), Some(0));
        assert_eq!(select_profile(&profiles, "work.profile.toml"), Some(1));
        assert_eq!(select_profile(&profiles, "ghost"), None);
    }
}
