//! Assemble the full configuration bundle: bootstrap on first run, base
//! settings (rescue fallback), profile discovery/ordering, and the active
//! profile overlay. Mirrors drako's internal/config/load.go.

use std::path::Path;

use crate::paths;

use super::bootstrap::restore_bootstrap;
use super::de;
use super::discover::discover_profiles_with_errors;
use super::grid::validate_config;
use super::pivot::{read_pivot, write_pivot_locked};
use super::platform::detect_runtime_target;
use super::rescue::rescue_config;
use super::select::{build_effective, reorder_by_pivot, resolve_requested, select_profile};
use super::types::{Config, ConfigBundle, ProfileParseError};

/// Load the bundle. `profile_override` takes precedence over the pivot lock,
/// the RAKO_PROFILE env var, and the profile named in config.toml, in that
/// order. Errors only when the environment is unusable (no config dir);
/// everything else degrades to the rescue config and Broken entries.
pub fn load_config(profile_override: Option<&str>) -> Result<ConfigBundle, String> {
    let dir = paths::config_dir()?;
    let env = std::env::var("RAKO_PROFILE").unwrap_or_default();
    load_config_at(&dir, profile_override, &env)
}

/// LoadConfig for a running session: `session_profile` is the profile the
/// session currently has active, taking the env var's slot in the selection
/// precedence (pivot lock still snaps back over it).
pub fn reload_config(session_profile: &str) -> Result<ConfigBundle, String> {
    let dir = paths::config_dir()?;
    let env = if session_profile.is_empty() {
        std::env::var("RAKO_PROFILE").unwrap_or_default()
    } else {
        session_profile.to_string()
    };
    load_config_at(&dir, None, &env)
}

/// The full load pipeline against an explicit config dir; `env_profile`
/// stands in for RAKO_PROFILE / the session profile.
pub fn load_config_at(
    config_dir: &Path,
    profile_override: Option<&str>,
    env_profile: &str,
) -> Result<ConfigBundle, String> {
    let config_path = paths::config_file(config_dir);

    // First run: if config file is missing, ensure dir and copy embedded
    // bootstrap assets.
    if !config_path.exists() {
        std::fs::create_dir_all(config_dir)
            .map_err(|e| format!("could not create config directory: {e}"))?;
        if let Err(e) = restore_bootstrap(config_dir) {
            log::warn!("bootstrap copy failed: {e}");
        }
    }

    let pf = read_pivot(config_dir).unwrap_or_default();
    let requested_pivot = pf.locked.trim().to_string();

    let (mut base, mut broken) = load_base_config(config_dir);
    base.apply_defaults();
    if let Err(e) = validate_config(&base) {
        log::warn!("base config is invalid: {e}");
    }

    let target = detect_runtime_target();
    let (profiles, profile_errors) = discover_profiles_with_errors(config_dir, &target);
    broken.extend(profile_errors);
    let profiles = reorder_by_pivot(profiles, &pf.equipped_order);

    let (requested, pivot_requested) =
        resolve_requested(profile_override, &pf.locked, env_profile, &base.profile);

    let mut pivot_still_valid = !requested_pivot.is_empty();
    let mut use_factory_defaults = false;
    let mut dropped_profile = String::new();

    let (active_index, found) = select_profile(&profiles, &requested);
    if !found {
        // The requested profile (from the lock, the session, or config.toml)
        // vanished — deleted or moved to inventory. Record its name so the UI
        // can explain the otherwise-silent rescue drop.
        use_factory_defaults = true;
        dropped_profile = requested;
        if pivot_requested {
            // It was the locked profile: clear the now-stale lock too.
            if let Err(e) = write_pivot_locked(config_dir, "") {
                log::warn!("could not clear pivot lock: {e}");
            }
            pivot_still_valid = false;
        }
    }

    let (effective, active_index, extra_broken, fell_back) =
        build_effective(&base, &profiles, active_index, use_factory_defaults);
    broken.extend(extra_broken);
    if fell_back {
        pivot_still_valid = false;
    }

    Ok(ConfigBundle {
        base,
        config: effective,
        profiles,
        active_index,
        config_dir: config_dir.to_path_buf(),
        locked_name: if pivot_still_valid { requested_pivot } else { String::new() },
        broken,
        dropped_profile,
    })
}

/// Read config.toml into the base Config. Every failure path lands on the
/// rescue config; a missing file writes a fresh rescue config to disk (best
/// effort). Env vars are expanded before decoding; commands stay empty —
/// those come from profile overlays.
fn load_base_config(config_dir: &Path) -> (Config, Vec<ProfileParseError>) {
    let config_path = paths::config_file(config_dir);
    let broken_entry = |err: String| ProfileParseError {
        name: paths::CONFIG_FILE_NAME.into(),
        path: config_path.to_string_lossy().into_owned(),
        err,
    };

    if !config_path.exists() {
        // Bootstrap failed to produce a config file; write a rescue config
        // marker so the next run starts from something valid.
        let base = rescue_config();
        if let Err(e) = std::fs::write(&config_path, rescue_config_toml(&base)) {
            log::warn!("could not write rescue config: {e}");
        }
        return (base, Vec::new());
    }

    let raw = match std::fs::read_to_string(&config_path) {
        Ok(raw) => raw,
        Err(e) => {
            return (rescue_config(), vec![broken_entry(format!("Could not read config: {e}"))]);
        }
    };

    let expanded = de::expand_env(&raw);
    let settings = match de::parse_settings(&expanded) {
        Ok(s) => s,
        Err(e) => {
            return (rescue_config(), vec![broken_entry(format!("SYNTAX ERROR: {e}"))]);
        }
    };

    // Settings become the base config; commands only ever come from
    // profile overlays.
    (
        Config {
            default_shell: settings.default_shell,
            numb_modifier: settings.numb_modifier,
            profile: settings.profile,
            lock_timeout_minutes: settings.lock_timeout_minutes,
            auto_lock_enabled: settings.auto_lock_enabled,
            env_whitelist: settings.env_whitelist,
            env_blocklist: settings.env_blocklist,
            theme: settings.theme,
            keys: settings.keys,
            commands: Vec::new(),
            ..Default::default()
        },
        Vec::new(),
    )
}

/// A minimal config.toml document carrying the rescue settings, written when
/// bootstrap could not produce one.
fn rescue_config_toml(cfg: &Config) -> String {
    format!(
        "# rako rescue config — bootstrap could not write the full template.\n\
         theme = \"{}\"\nnumb_modifier = \"{}\"\ndefault_shell = \"{}\"\n",
        cfg.theme, cfg.numb_modifier, cfg.default_shell
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rako-load-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const VALID: &str = "x = 1\ny = 1\n[[commands]]\nname = \"go\"\ncommand = \"true\"\ncol = \"a\"\n";

    #[test]
    fn first_run_bootstraps_and_selects_core() {
        let dir = tempdir("firstrun");
        std::fs::remove_dir_all(&dir).unwrap(); // does not exist yet
        let bundle = load_config_at(&dir, None, "").unwrap();
        assert!(paths::config_file(&dir).exists());
        assert!(dir.join("core.profile.toml").exists());
        assert_eq!(bundle.profiles.len(), 1);
        assert_eq!(bundle.profiles[0].name, "core");
        assert_eq!(bundle.active_index, 0);
        assert!(!bundle.config.commands.is_empty());
        assert_eq!(bundle.base.commands.len(), 0);
        assert!(!bundle.config.keys.nav_up.is_empty()); // defaults applied
    }

    #[test]
    fn selection_precedence_and_dropped_profile() {
        let dir = tempdir("precedence");
        std::fs::write(paths::config_file(&dir), "profile = \"beta\"\n").unwrap();
        std::fs::write(dir.join("alpha.profile.toml"), VALID).unwrap();
        std::fs::write(dir.join("beta.profile.toml"), VALID).unwrap();

        // config.toml profile.
        let b = load_config_at(&dir, None, "").unwrap();
        assert_eq!(b.profiles[b.active_index].name, "beta");

        // env beats config.
        let b = load_config_at(&dir, None, "alpha").unwrap();
        assert_eq!(b.profiles[b.active_index].name, "alpha");

        // pivot lock beats env.
        write_pivot_locked(&dir, "beta").unwrap();
        let b = load_config_at(&dir, None, "alpha").unwrap();
        assert_eq!(b.profiles[b.active_index].name, "beta");
        assert_eq!(b.locked_name, "beta");

        // override beats pivot.
        let b = load_config_at(&dir, Some("alpha"), "").unwrap();
        assert_eq!(b.profiles[b.active_index].name, "alpha");

        // locked profile vanishes: rescue + dropped + stale lock cleared.
        std::fs::remove_file(dir.join("beta.profile.toml")).unwrap();
        let b = load_config_at(&dir, None, "").unwrap();
        assert_eq!(b.dropped_profile, "beta");
        assert_eq!(b.locked_name, "");
        assert_eq!((b.config.x, b.config.y), (3, 3)); // rescue grid
        assert_eq!(read_pivot(&dir).unwrap().locked, ""); // lock cleared on disk
    }

    #[test]
    fn broken_config_toml_lands_on_rescue_with_broken_entry() {
        let dir = tempdir("brokencfg");
        std::fs::write(paths::config_file(&dir), "theme = [broken\n").unwrap();
        std::fs::write(dir.join("a.profile.toml"), VALID).unwrap();
        let b = load_config_at(&dir, None, "").unwrap();
        assert!(b.broken.iter().any(|e| e.name == "config.toml" && e.err.contains("SYNTAX ERROR")));
        // Profiles still work; base is rescue values.
        assert_eq!(b.profiles.len(), 1);
        assert_eq!(b.base.theme, "dracula");
    }

    #[test]
    fn env_expansion_applies_to_config_only() {
        let dir = tempdir("envexp");
        unsafe { std::env::set_var("RAKO_LOAD_TEST_THEME", "jade") };
        std::fs::write(paths::config_file(&dir), "theme = \"$RAKO_LOAD_TEST_THEME\"\n").unwrap();
        std::fs::write(dir.join("a.profile.toml"), VALID).unwrap();
        let b = load_config_at(&dir, None, "").unwrap();
        assert_eq!(b.base.theme, "jade");
    }

    #[test]
    fn equipped_order_from_pivot() {
        let dir = tempdir("order");
        std::fs::write(paths::config_file(&dir), "\n").unwrap();
        std::fs::write(dir.join("aa.profile.toml"), VALID).unwrap();
        std::fs::write(dir.join("bb.profile.toml"), VALID).unwrap();
        super::super::pivot::write_pivot_equipped_order(&dir, &["bb".into(), "aa".into()]).unwrap();
        let b = load_config_at(&dir, None, "").unwrap();
        let names: Vec<&str> = b.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["bb", "aa"]);
    }
}
