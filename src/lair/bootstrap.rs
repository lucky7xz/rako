use std::path::{Path, PathBuf};

use super::paths::{CONFIG_FILE_NAME, INVENTORY_DIR_NAME};
use super::{Lair, Result};

/// The settings template config.toml is first written from.
const SETTINGS_TEMPLATE: &[u8] = include_bytes!("bootstrap/settings_template.toml");

/// The default deck's filename, and the deck.
const CORE_PROFILE_FILE: &str = "core.profile.toml";
const CORE_PROFILE: &[u8] = include_bytes!("bootstrap/core.profile.toml");

/// Everything else the binary ships (themes, inventory decks, specs, …), by
/// its place in the config directory, in the order it is restored. A test
/// holds this list to the bootstrap folder.
const SHIPPED: &[(&str, &[u8])] = &[
    ("LICENSE-MIT", include_bytes!("bootstrap/LICENSE-MIT")),
    ("inventory/distrobox.profile.toml", include_bytes!("bootstrap/inventory/distrobox.profile.toml")),
    ("inventory/jukebox.profile.toml", include_bytes!("bootstrap/inventory/jukebox.profile.toml")),
    ("inventory/ssh-101.profile.toml", include_bytes!("bootstrap/inventory/ssh-101.profile.toml")),
    ("inventory/tmux-101.profile.toml", include_bytes!("bootstrap/inventory/tmux-101.profile.toml")),
    ("luadeck_example/demo.lua", include_bytes!("bootstrap/luadeck_example/demo.lua")),
    ("scales/header.txt", include_bytes!("bootstrap/scales/header.txt")),
    ("specs/example.spec.toml", include_bytes!("bootstrap/specs/example.spec.toml")),
    ("themes.toml", include_bytes!("bootstrap/themes.toml")),
];

/// Writes every embedded bootstrap file that is missing from dst_root and
/// returns the relative paths it created. It never overwrites an existing
/// file, so it is safe to run any time: first-run bootstrap uses it to
/// populate an empty config dir, and "rako restore-bootstrap" uses it to put
/// back whatever the user deleted (the core deck, starter decks like ssh-101,
/// themes, specs). The returned paths are config-dir-relative, with forward
/// slashes ("core.profile.toml", "inventory/ssh-101.profile.toml", …);
/// nothing returned means nothing was missing.
///
/// A subfolder that is a link leaving the directory is skipped, the rest is
/// still restored, and the error says which folder it was (LinkedFolder).
pub fn restore_bootstrap(dst_root: &Path) -> (Vec<String>, Result<()>) {
    log::info!("bootstrap: restoring missing embedded files into {}", dst_root.display());
    // The config dir may not exist yet (a direct `rako restore-bootstrap`
    // runs before anything else made it), and the root-level files below are
    // written straight into it.
    match Lair::create(dst_root) {
        Ok(l) => l.restore_bootstrap(),
        Err(e) => (Vec::new(), Err(e)),
    }
}

/// Writes config.toml from the settings template when it is missing, and
/// reports whether it wrote one.
pub fn write_settings_template(dst_root: &Path) -> Result<bool> {
    Lair::open(dst_root)?.write_settings_template()
}

/// Writes the embedded default deck as core.profile.toml into dst_root. The
/// deck uses per-platform command variants, so one file serves every OS:
/// resolution happens at load time. It never overwrites an existing file; the
/// bool reports whether a new file was created.
pub fn restore_core_profile(dst_root: &Path) -> Result<bool> {
    Lair::open(dst_root)?.restore_core_profile()
}

impl Lair {
    pub(super) fn restore_bootstrap(&self) -> (Vec<String>, Result<()>) {
        let mut restored = Vec::new();

        // 1. config.toml (from the settings template).
        match self.write_settings_template() {
            Err(e) => return (restored, Err(e)),
            Ok(false) => {}
            Ok(true) => {
                restored.push(CONFIG_FILE_NAME.to_string());
                log::info!("bootstrap: generated config.toml");
            }
        }

        // 2. core.profile.toml (the default deck).
        match self.restore_core_profile() {
            Err(e) => return (restored, Err(e)),
            Ok(false) => {}
            Ok(true) => {
                restored.push(CORE_PROFILE_FILE.to_string());
                log::info!("bootstrap: generated core.profile.toml");
            }
        }

        // 3. Everything else the binary ships.
        let mut linked = None; // the first linked subfolder skipped, reported once the rest is done
        let mut skipped: Vec<PathBuf> = Vec::new();
        for (rel, content) in SHIPPED {
            let target = Path::new(rel);
            let parent = target.parent().unwrap_or(Path::new(""));
            if skipped.iter().any(|s| s == parent) {
                continue;
            }
            match self.mkdir_all(parent) {
                Ok(()) => {}
                Err(e) if e.is_linked_folder() => {
                    log::warn!("bootstrap: skipping {}: {e}", parent.display());
                    skipped.push(parent.to_path_buf());
                    linked.get_or_insert(e);
                    continue;
                }
                Err(e) => return (restored, Err(e)),
            }
            // Never duplicate a deck the user has moved: a profile shipped
            // under inventory/ counts as present whether stashed or equipped
            // (config root).
            if rel.ends_with(".profile.toml")
                && let Some(base) = target.file_name()
                && self.profile_deck_present(Path::new(base))
            {
                continue;
            }
            match self.write_new(target, content) {
                Ok(true) => restored.push(rel.to_string()),
                Ok(false) => {}
                Err(e) => return (restored, Err(e)),
            }
        }
        (restored, linked.map_or(Ok(()), Err))
    }

    pub(super) fn write_settings_template(&self) -> Result<bool> {
        self.write_new(CONFIG_FILE_NAME, SETTINGS_TEMPLATE)
    }

    fn restore_core_profile(&self) -> Result<bool> {
        if self.profile_deck_present(Path::new(CORE_PROFILE_FILE)) {
            return Ok(false);
        }
        self.write_new(CORE_PROFILE_FILE, CORE_PROFILE)
    }

    /// Reports whether a bootstrap-shipped deck already lives in either place
    /// a deck can be: equipped (config root) or stashed (inventory/). Restore
    /// uses it so a deck the user has moved is never duplicated back.
    fn profile_deck_present(&self, base: &Path) -> bool {
        self.stat(base).is_ok() || self.stat(Path::new(INVENTORY_DIR_NAME).join(base)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::testdir::TestDir;
    use super::*;
    use crate::profile::{self, Level};
    use crate::registry;
    use crate::settings;

    fn all_shipped() -> Vec<String> {
        let mut all = vec![CONFIG_FILE_NAME.to_string(), CORE_PROFILE_FILE.to_string()];
        all.extend(SHIPPED.iter().map(|(rel, _)| rel.to_string()));
        all
    }

    // The list of shipped files is written by hand; it must name every file
    // in the bootstrap folder, each exactly once.
    #[test]
    fn the_shipped_list_matches_the_bootstrap_folder() {
        fn walk(dir: &Path, rel: &str, out: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), &rel, out);
                } else {
                    out.insert(rel);
                }
            }
        }
        let mut on_disk = BTreeSet::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lair/bootstrap"), "", &mut on_disk);
        let mut listed: BTreeSet<String> = SHIPPED.iter().map(|(rel, _)| rel.to_string()).collect();
        assert_eq!(listed.len(), SHIPPED.len(), "a file is listed twice");
        listed.insert("settings_template.toml".into());
        listed.insert(CORE_PROFILE_FILE.into());
        assert_eq!(listed, on_disk);
    }

    #[test]
    fn full_set_into_an_empty_dir_then_nothing() {
        let tmp = TestDir::new();
        let cfg = tmp.join("rako");
        let (restored, result) = restore_bootstrap(&cfg);
        result.unwrap();
        assert_eq!(restored, all_shipped());
        for rel in &restored {
            assert!(cfg.join(rel).is_file(), "{rel}");
        }
        assert!(!cfg.join("settings_template.toml").exists(), "the template is not materialized");

        let (again, result) = restore_bootstrap(&cfg);
        result.unwrap();
        assert!(again.is_empty(), "idempotent, got {again:?}");
    }

    #[test]
    fn partial_restore_never_overwrites() {
        let tmp = TestDir::new();
        tmp.write("config.toml", "mine");
        tmp.write("themes.toml", "mine too");
        let (restored, result) = restore_bootstrap(tmp.path());
        result.unwrap();
        assert!(!restored.contains(&"config.toml".to_string()) && !restored.contains(&"themes.toml".to_string()));
        assert_eq!(tmp.read("config.toml"), "mine");
        assert_eq!(tmp.read("themes.toml"), "mine too");
        assert!(restored.contains(&"core.profile.toml".to_string()));
    }

    // An equipped inventory deck (moved to the config root) must not be
    // duplicated back into inventory/; a stashed core deck must not be
    // re-created at the root.
    #[test]
    fn a_moved_deck_is_not_duplicated() {
        let tmp = TestDir::new();
        tmp.write("ssh-101.profile.toml", "equipped by the user");
        tmp.write("inventory/core.profile.toml", "stashed by the user");
        let (restored, result) = restore_bootstrap(tmp.path());
        result.unwrap();
        assert!(!tmp.join("inventory/ssh-101.profile.toml").exists());
        assert!(!tmp.join("core.profile.toml").exists());
        assert!(restored.contains(&"inventory/tmux-101.profile.toml".to_string()));
        assert!(!restore_core_profile(tmp.path()).unwrap());
    }

    // Never overwrite holds for a dangling symlink: nothing is written
    // through it. A linked subfolder is not written through: bootstrap
    // restores everything else, says which folder it skipped, and leaves the
    // link's target empty.
    #[cfg(unix)]
    #[test]
    fn links_are_not_written_through() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        symlink(tmp.join("nowhere.toml"), cfg.join("config.toml")).unwrap();
        assert!(!write_settings_template(&cfg).unwrap());
        assert!(!tmp.join("nowhere.toml").exists());

        let out = tmp.mkdir("out");
        symlink(&out, cfg.join("inventory")).unwrap();
        let (restored, result) = restore_bootstrap(&cfg);
        let err = result.unwrap_err();
        assert!(err.is_linked_folder() && err.to_string().starts_with("inventory is a link"), "{err}");
        assert!(restored.contains(&"themes.toml".to_string()) && restored.contains(&"specs/example.spec.toml".to_string()));
        assert!(!restored.iter().any(|r| r.starts_with("inventory/")));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    }

    // The shipped template must lint clean, or every new install starts with
    // a warning.
    #[test]
    fn the_settings_template_is_clean() {
        let fs = settings::lint(SETTINGS_TEMPLATE);
        assert!(fs.is_empty(), "{fs:?}");
    }

    // A setting the template shows commented out must work when its # is
    // removed where it stands: a top-level setting below [keys] would land in
    // that table.
    #[test]
    fn every_setting_works_where_it_stands() {
        let template = String::from_utf8_lossy(SETTINGS_TEMPLATE);
        let uncommented: String = template
            .lines()
            .map(|line| match line.strip_prefix('#') {
                Some(rest) if rest.contains(" = ") && !rest.starts_with(' ') && !rest.starts_with("theme") => rest,
                _ => line,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let (_, unknown) = settings::decode(uncommented.as_bytes()).expect("the uncommented template decodes");
        assert!(unknown.is_empty(), "settings in the wrong place: {unknown:?}");
        assert!(uncommented.contains("\nbatch_force_tmux = true"), "the test must uncomment settings");
    }

    // Every shipped deck loads without a problem or a flaw.
    #[test]
    fn shipped_decks_are_sound() {
        let decks = SHIPPED.iter().filter(|(rel, _)| rel.ends_with(".profile.toml")).map(|(rel, c)| (*rel, *c));
        for (rel, content) in decks.chain([(CORE_PROFILE_FILE, CORE_PROFILE)]) {
            let errors: Vec<_> = profile::lint(content).into_iter().filter(|f| f.level == Level::Error).collect();
            assert!(errors.is_empty(), "{rel}: {errors:?}");
        }
    }

    // The embedded core deck must fully resolve on every platform rako ships
    // variants for: each cell either runs something or opens a folder whose
    // items all run something. A "[no command variant …]" note in any
    // description means a platform was forgotten.
    #[test]
    fn the_core_deck_resolves_everywhere() {
        let targets = [
            "linux_debian", "linux_arch", "linux_fedora", "linux_void",
            "linux_nixos", "linux_immutable", "linux_generic", "macos", "windows",
        ];
        for target in targets {
            let own = match target {
                "linux_immutable" => vec![target.to_string(), "linux_generic".to_string()], // on an unknown base
                _ => registry::chain(registry::PLATFORM, target),
            };
            let immutable = [vec!["linux_immutable".to_string()], own.clone()].concat();
            for chain in [own, immutable] {
                if chain[0] == "linux_immutable" && !target.starts_with("linux_") {
                    continue;
                }
                let (pf, problems) = profile::decode(CORE_PROFILE, &chain).unwrap();
                assert!(problems.is_empty(), "{problems:?}");
                for c in &pf.commands {
                    assert!(!c.description.contains("[no command variant"), "{chain:?}: {}", c.name);
                    assert!(!c.command.trim().is_empty() || !c.items.is_empty(), "{chain:?}: {} runs nothing", c.name);
                    for item in &c.items {
                        assert!(
                            !item.command.trim().is_empty() && !item.description.contains("[no command variant"),
                            "{chain:?}: {} › {} runs nothing",
                            c.name,
                            item.name
                        );
                    }
                }
            }
        }
    }

    // 🚨 is the visual marker and danger is the rule; in the shipped decks
    // the two must agree, so the emoji never promises a guard that isn't there.
    #[test]
    fn danger_matches_its_marker() {
        let decks = SHIPPED.iter().filter(|(rel, _)| rel.ends_with(".profile.toml")).map(|(rel, c)| (*rel, *c));
        for (rel, content) in decks.chain([(CORE_PROFILE_FILE, CORE_PROFILE)]) {
            let (pf, _) = profile::decode(content, &[]).unwrap();
            for c in &pf.commands {
                if c.items.is_empty() {
                    assert_eq!(c.name.contains('🚨'), c.danger, "{rel}: {}", c.name);
                }
                for item in &c.items {
                    assert_eq!(item.name.contains('🚨'), item.danger || c.danger, "{rel}: {} › {}", c.name, item.name);
                }
            }
        }
    }
}
