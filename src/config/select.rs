//! Profile selection policy: pure functions, no filesystem.
//! Mirrors drako's internal/config/select.go.

use crate::profiles::normalize_name;

use super::types::{Config, ProfileInfo, ProfileParseError};

/// Arrange profiles to match the pivot's equipped order; profiles not named
/// are appended sorted by name. An empty order returns profiles unchanged.
pub fn reorder_by_pivot(profiles: Vec<ProfileInfo>, order: &[String]) -> Vec<ProfileInfo> {
    if order.is_empty() {
        return profiles;
    }
    let mut remaining: Vec<ProfileInfo> = profiles;
    let mut ordered = Vec::with_capacity(remaining.len());
    for n in order {
        let norm = normalize_name(n);
        if let Some(pos) = remaining.iter().position(|p| normalize_name(&p.name) == norm) {
            ordered.push(remaining.remove(pos));
        }
    }
    remaining.sort_by(|a, b| a.name.cmp(&b.name));
    ordered.extend(remaining);
    ordered
}

/// Pick which profile name to activate:
/// override > pivot lock > RAKO_PROFILE env > config.toml profile.
/// A Some override is used verbatim; the rest are trimmed.
/// Returns (requested, from_pivot).
pub fn resolve_requested(
    profile_override: Option<&str>,
    pivot_locked: &str,
    env_profile: &str,
    cfg_profile: &str,
) -> (String, bool) {
    if let Some(ov) = profile_override {
        return (ov.to_string(), false);
    }
    let pivot = pivot_locked.trim();
    if !pivot.is_empty() {
        return (pivot.to_string(), true);
    }
    let env = env_profile.trim();
    if !env.is_empty() {
        return (env.to_string(), false);
    }
    (cfg_profile.trim().to_string(), false)
}

/// Find `requested` among profiles by normalized name. An empty request
/// means the first profile; found is false only when a non-empty request
/// matches nothing.
pub fn select_profile(profiles: &[ProfileInfo], requested: &str) -> (usize, bool) {
    let target = normalize_name(requested);
    if target.is_empty() {
        return (0, true);
    }
    for (i, p) in profiles.iter().enumerate() {
        if normalize_name(&p.name) == target {
            return (i, true);
        }
    }
    (0, false)
}

/// Produce the effective config by overlaying the active profile on base,
/// with the "first available, then rescue" fallback policy.
/// Returns (effective, new_active, extra_broken, fell_back).
pub fn build_effective(
    base: &Config,
    profiles: &[ProfileInfo],
    active_index: usize,
    use_factory_defaults: bool,
) -> (Config, usize, Vec<ProfileParseError>, bool) {
    use super::discover::apply_profile_overlay;
    use super::grid::validate_config;
    use super::rescue::rescue_config;

    let apply_and_validate = |p: &ProfileInfo| -> Result<Config, String> {
        let mut temp = apply_profile_overlay(base, &p.profile);
        temp.apply_defaults();
        validate_config(&temp)?;
        Ok(temp)
    };

    if use_factory_defaults || profiles.is_empty() {
        let mut effective = rescue_config();
        effective.apply_defaults();
        return (effective, active_index, Vec::new(), false);
    }

    let selected = &profiles[active_index];
    match apply_and_validate(selected) {
        Ok(effective) => (effective, active_index, Vec::new(), false),
        Err(err) => {
            let extra_broken = vec![ProfileParseError {
                name: selected.name.clone(),
                path: selected.path.clone(),
                err: format!("Grid validation failed: {err}"),
            }];
            // "First available" fallback policy: try the first profile; if
            // that fails too, land on the rescue config (always a valid grid).
            let mut effective = rescue_config();
            effective.apply_defaults();
            if let Ok(fallback) = apply_and_validate(&profiles[0]) {
                effective = fallback;
            }
            (effective, 0, extra_broken, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::types::{Command, ProfileFile};

    fn info(name: &str) -> ProfileInfo {
        ProfileInfo {
            name: name.into(),
            path: format!("/x/{name}.profile.toml"),
            profile: ProfileFile {
                x: 1,
                y: 1,
                commands: vec![Command { name: "c".into(), command: "true".into(), col: "a".into(), ..Default::default() }],
                ..Default::default()
            },
        }
    }

    #[test]
    fn precedence_override_pivot_env_config() {
        assert_eq!(resolve_requested(Some("ov"), "lk", "en", "cf"), ("ov".into(), false));
        assert_eq!(resolve_requested(None, " lk ", "en", "cf"), ("lk".into(), true));
        assert_eq!(resolve_requested(None, "", " en ", "cf"), ("en".into(), false));
        assert_eq!(resolve_requested(None, "", "", " cf "), ("cf".into(), false));
        assert_eq!(resolve_requested(None, "", "", ""), ("".into(), false));
    }

    #[test]
    fn reorder_matches_pivot_then_appends_sorted() {
        let ps = vec![info("alpha"), info("mid"), info("zeta")];
        let order = vec!["zeta".to_string(), "Alpha.profile.toml".to_string(), "ghost".to_string()];
        let out = reorder_by_pivot(ps.clone(), &order);
        let names: Vec<&str> = out.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["zeta", "alpha", "mid"]);

        let untouched = reorder_by_pivot(ps, &[]);
        let names2: Vec<&str> = untouched.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names2, vec!["alpha", "mid", "zeta"]);
    }

    #[test]
    fn select_by_normalized_name() {
        let ps = vec![info("Core"), info("git")];
        assert_eq!(select_profile(&ps, "core.profile.toml"), (0, true));
        assert_eq!(select_profile(&ps, "GIT"), (1, true));
        assert_eq!(select_profile(&ps, ""), (0, true));
        assert_eq!(select_profile(&ps, "ghost"), (0, false));
    }

    #[test]
    fn effective_prefers_selected_then_first_then_rescue() {
        let base = Config::default();
        // Happy path.
        let ps = vec![info("a"), info("b")];
        let (cfg, idx, broken, fell_back) = build_effective(&base, &ps, 1, false);
        assert_eq!((cfg.x, cfg.y), (1, 1));
        assert_eq!(idx, 1);
        assert!(broken.is_empty());
        assert!(!fell_back);

        // Selected invalid -> falls back to first.
        let mut bad = info("bad");
        bad.profile.commands[0].row = 7; // out of 1x1 grid
        let ps2 = vec![info("first"), bad];
        let (cfg2, idx2, broken2, fell2) = build_effective(&base, &ps2, 1, false);
        assert_eq!(idx2, 0);
        assert!(fell2);
        assert_eq!(broken2.len(), 1);
        assert!(broken2[0].err.contains("Grid validation failed"));
        assert_eq!(cfg2.commands.len(), 1);

        // No profiles -> rescue (3x3 with commands).
        let (cfg3, _, _, fell3) = build_effective(&base, &[], 0, false);
        assert_eq!((cfg3.x, cfg3.y), (3, 3));
        assert!(!cfg3.commands.is_empty());
        assert!(!fell3);
    }
}
