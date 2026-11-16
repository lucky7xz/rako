use std::path::Path;

use super::paths::{CONFIG_FILE_NAME, config_file};
use super::select::{build_effective, reorder_by_pivot, resolve_requested, select_profile};
use super::{ConfigBundle, Lair, ProfileParseError, Result};
use crate::settings::{self, Config};

impl Lair {
    /// Reads config.toml into the base Config. Every failure path lands on
    /// the rescue config: a missing file gets the settings template written
    /// (best effort), while read and syntax errors keep the broken file and
    /// report it as a ProfileParseError. Commands are always empty: those
    /// come from profile overlays.
    fn load_base_config(&self) -> (Config, Vec<ProfileParseError>) {
        let config_path = config_file(&self.dir);
        let broken = |err: String| {
            vec![ProfileParseError { name: CONFIG_FILE_NAME.to_string(), path: config_path.clone(), err }]
        };

        if self.stat(CONFIG_FILE_NAME).is_err_and(|e| e.is_not_found()) {
            // Bootstrap failed to produce a config file; run on rescue and
            // write the settings template so the next run starts from
            // something valid.
            if let Err(e) = self.write_settings_template() {
                log::warn!("warning: could not write config.toml: {e}");
            }
            return (settings::rescue_config(&self.dir), Vec::new());
        }

        log::info!("Loading config from: {}", config_path.display());
        let bytes = match self.read(CONFIG_FILE_NAME) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("could not read config file: {e}");
                return (settings::rescue_config(&self.dir), broken(format!("Could not read config: {e}")));
            }
        };
        match settings::decode(&bytes) {
            Err(e) => {
                log::warn!("could not decode config file: {e}");
                (settings::rescue_config(&self.dir), broken(format!("SYNTAX ERROR: {e}")))
            }
            Ok((base, unknown)) => {
                if !unknown.is_empty() {
                    // rako check reports them
                    log::warn!("config.toml: ignoring unrecognized key(s): {}", unknown.join(", "));
                }
                log::info!("Loaded base settings");
                (base, Vec::new())
            }
        }
    }
}

/// Assembles the full configuration bundle from config_dir: it bootstraps a
/// missing config on first run, loads the base settings (falling back to
/// rescue mode on read or syntax errors), discovers and orders the profiles,
/// and applies the requested profile as an overlay.
///
/// Everything it needs to know is handed in. targets are the platform's
/// variant keys (host::targets), which decide each command's text. wanted is
/// the profile asked for from outside: the one a running session has active,
/// else the RAKO_PROFILE environment variable; the pivot lock still wins over
/// it, and the profile named in config.toml is the fallback.
///
/// It errors only when the config directory cannot be made or opened;
/// everything else degrades to the rescue config and broken entries.
pub fn load_config(config_dir: &Path, targets: &[String], wanted: &str) -> Result<ConfigBundle> {
    // One handle for the whole load: every file below is reached through it.
    // The directory always exists once a load is over, so make it now.
    let l = Lair::create(config_dir)?;

    // First run: if the config file is missing, copy the embedded bootstrap files.
    if l.stat(CONFIG_FILE_NAME).is_err_and(|e| e.is_not_found()) {
        log::info!("bootstrap: restoring missing embedded files into {}", config_dir.display());
        match l.restore_bootstrap() {
            (restored, Ok(())) => log::info!("bootstrap: restored {} file(s): {restored:?}", restored.len()),
            (_, Err(e)) => log::warn!("warning: bootstrap copy failed: {e}"),
        }
    }

    let pf = l.read_pivot().unwrap_or_else(|e| {
        log::warn!("warning: could not read pivot profile: {e}");
        Default::default()
    });
    let requested_pivot = pf.locked.trim().to_string();

    let (mut base, mut broken) = l.load_base_config();
    base.apply_defaults();

    let (profiles, profile_errors) = l.discover_profiles(targets);
    let profiles = reorder_by_pivot(profiles, &pf.equipped_order);

    let req = resolve_requested(&pf.locked, wanted, &base.profile, &profiles, &profile_errors);
    broken.extend(profile_errors);
    let mut pivot_still_valid = !requested_pivot.is_empty();
    if !req.dropped.is_empty() {
        log::info!("requested profile is not equipped, falling through: {}", req.dropped);
    }
    if req.stale_lock {
        if let Err(e) = l.lock_profile("") {
            log::warn!("warning: could not clear pivot lock: {e}");
        }
        pivot_still_valid = false;
    }

    // resolve_requested only names equipped decks.
    let active_index = select_profile(&profiles, &req.name).unwrap_or(0);
    let (effective, rescue) = build_effective(&base, &profiles, active_index, config_dir);

    Ok(ConfigBundle {
        base,
        config: effective,
        profiles,
        active_index,
        config_dir: config_dir.to_path_buf(),
        locked_name: if pivot_still_valid { requested_pivot } else { String::new() },
        broken,
        dropped_profile: req.dropped,
        rescue,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testdir::{DECK, TestDir};
    use super::super::{read_pivot_profile, write_pivot_equipped_order, write_pivot_locked};
    use super::*;

    /// A config folder with config.toml and the named decks equipped.
    fn config_with(config: &str, decks: &[&str]) -> TestDir {
        let tmp = TestDir::new();
        tmp.write("config.toml", config);
        for deck in decks {
            tmp.write(&format!("{deck}.profile.toml"), DECK);
        }
        tmp
    }

    fn load(tmp: &TestDir, wanted: &str) -> ConfigBundle {
        load_config(tmp.path(), &[], wanted).unwrap()
    }

    fn active(b: &ConfigBundle) -> &str {
        &b.profiles[b.active_index].name
    }

    // A fresh boot creates the necessary files.
    #[test]
    fn first_run_bootstraps() {
        let tmp = TestDir::new();
        let cfg = tmp.join("rako");
        let b = load_config(&cfg, &[], "").unwrap();
        assert!(cfg.join("config.toml").is_file() && cfg.join("core.profile.toml").is_file());
        assert!(cfg.join("inventory/ssh-101.profile.toml").is_file() && cfg.join("themes.toml").is_file());
        assert!(!b.rescue && b.broken.is_empty(), "{:?}", b.broken);
        assert_eq!(active(&b), "core");
        assert_eq!(b.config_dir, cfg);
        assert!(!b.config.commands.is_empty());
    }

    // Settings map onto the base Config, and the profile is laid over it.
    #[test]
    fn valid_settings_and_overlay() {
        let tmp = config_with("default_shell = \"zsh\"\ntheme = \"nord\"\n[keys]\nexplain = \"x\"\n", &["work"]);
        let b = load(&tmp, "");
        assert_eq!((b.base.default_shell.as_str(), b.base.theme.as_str(), b.base.keys.explain.as_str()), ("zsh", "nord", "x"));
        assert!(b.base.commands.is_empty(), "the base never has commands");
        assert_eq!((b.config.x, b.config.y, b.config.commands.len()), (1, 1, 1));
        assert_eq!(b.config.keys.leader, "m", "defaults fill the gaps");
    }

    // If config.toml is corrupted, rako does not crash: it runs on the rescue
    // settings and reports the file.
    #[test]
    fn broken_config_is_reported_and_kept() {
        let tmp = config_with("this is not toml [", &["work"]);
        let b = load(&tmp, "");
        assert_eq!(b.broken.len(), 1);
        assert_eq!(b.broken[0].name, "config.toml");
        assert!(b.broken[0].err.starts_with("SYNTAX ERROR: "), "{}", b.broken[0].err);
        assert_eq!(tmp.read("config.toml"), "this is not toml [", "the broken file is kept");
        assert_eq!(active(&b), "work", "the equipped decks are still there");
    }

    // config.toml is read as written: a $NAME in a value stays. An unknown
    // key is only a warning for rako check, not a broken file.
    #[test]
    fn dollars_stay_literal_and_unknown_keys_stay_harmless() {
        let tmp = config_with("default_shell = \"$SHELL\"\nenv_whitelist = [\"HOME\"]\n", &["work"]);
        let b = load(&tmp, "");
        assert_eq!(b.base.default_shell, "$SHELL");
        assert!(b.broken.is_empty() && !b.rescue);
    }

    // A garbage profile is reported as broken; with no other deck, rescue.
    #[test]
    fn broken_profiles_are_reported() {
        let tmp = config_with("", &["good"]);
        tmp.write("bad.profile.toml", "x = [");
        let b = load(&tmp, "");
        assert_eq!(b.broken.len(), 1);
        assert_eq!((b.broken[0].name.as_str(), active(&b)), ("bad", "good"));

        let only_bad = config_with("", &[]);
        only_bad.write("bad.profile.toml", "x = [");
        let b = load(&only_bad, "");
        assert!(b.rescue && b.profiles.is_empty());
        assert_eq!(b.config.commands[0].name, "Exit Rescue Mode");
    }

    #[test]
    fn selection_precedence() {
        let tmp = config_with("profile = \"cfg\"\n", &["alpha", "cfg", "env", "pivot"]);
        assert_eq!(active(&load(&tmp, "")), "cfg");
        assert_eq!(active(&load(&tmp, "env")), "env", "the session or environment beats config.toml");
        write_pivot_locked(tmp.path(), "pivot").unwrap();
        let b = load(&tmp, "env");
        assert_eq!((active(&b), b.locked_name.as_str()), ("pivot", "pivot"), "the lock beats the session");
    }

    #[test]
    fn pivot_order_reorders() {
        let tmp = config_with("", &["a", "b", "c"]);
        write_pivot_equipped_order(tmp.path(), &["c".to_string(), "a".to_string()]).unwrap();
        let b = load(&tmp, "");
        assert_eq!(b.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
        assert_eq!(active(&b), "c");
    }

    // Deleting the profile a lock points at: the bundle names the vanished
    // profile so the UI can explain the switch, the stale lock is cleared,
    // and the other equipped decks are kept.
    #[test]
    fn a_deleted_locked_profile_is_named_and_the_lock_cleared() {
        let tmp = config_with("", &["other"]);
        write_pivot_locked(tmp.path(), "gone").unwrap();
        let b = load(&tmp, "");
        assert_eq!((b.dropped_profile.as_str(), b.locked_name.as_str(), b.rescue), ("gone", "", false));
        assert_eq!(active(&b), "other");
        assert_eq!(read_pivot_profile(tmp.path()).unwrap().locked, "");
        assert_eq!(load(&tmp, "").dropped_profile, "", "said once");
    }

    // Stashing the active profile leaves the session naming an unequipped
    // deck: named, and the load falls through.
    #[test]
    fn an_unlocked_active_profile_that_is_gone_is_named() {
        let tmp = config_with("", &["other"]);
        let b = load(&tmp, "stashed");
        assert_eq!((b.dropped_profile.as_str(), active(&b), b.rescue), ("stashed", "other", false));
        // With no request pointing at a missing deck nothing is named.
        assert_eq!(load(&tmp, "").dropped_profile, "");
    }

    // A typo in the locked deck makes it broken, not gone: the lock must
    // survive on disk so that fixing the typo brings the session back to it.
    #[test]
    fn a_broken_locked_profile_keeps_the_lock() {
        let tmp = config_with("", &["other"]);
        tmp.write("mine.profile.toml", "x = [");
        write_pivot_locked(tmp.path(), "mine").unwrap();
        let b = load(&tmp, "");
        assert_eq!((b.dropped_profile.as_str(), b.locked_name.as_str(), active(&b)), ("", "mine", "other"));
        assert_eq!(read_pivot_profile(tmp.path()).unwrap().locked, "mine");
        tmp.write("mine.profile.toml", DECK);
        assert_eq!(active(&load(&tmp, "")), "mine");
    }

    // When bootstrap could not produce config.toml, the file written in its
    // place is settings a user would recognise, not the runtime rescue grid.
    #[test]
    fn a_missing_config_gets_the_template() {
        let tmp = TestDir::new();
        let l = Lair::open(tmp.path()).unwrap();
        let (base, broken) = l.load_base_config();
        assert!(broken.is_empty());
        assert_eq!(base.commands[0].name, "Exit Rescue Mode", "this run is on rescue");
        let written = tmp.read("config.toml");
        assert!(written.starts_with("# rako - global settings") && !written.contains("Exit Rescue Mode"));
    }

    // Variants are resolved for the platform handed in.
    #[test]
    fn targets_decide_the_command_text() {
        let tmp = config_with("", &[]);
        tmp.write(
            "pkg.profile.toml",
            "x = 1\ny = 1\n[[commands]]\nname = \"up\"\ncol = \"a\"\nrow = 0\ncommand = { linux_arch = \"pacman\", macos = \"brew\" }\n",
        );
        let b = load_config(tmp.path(), &["macos".to_string()], "").unwrap();
        assert_eq!(b.config.commands[0].command, "brew");
    }
}
