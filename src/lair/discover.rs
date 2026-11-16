use std::path::Path;

use super::{Error, Lair, ProfileInfo, ProfileParseError, Result, check_file_name};
use crate::equip::PROFILE_SUFFIX;
use crate::profile;
use crate::text::quote;

/// Reports whether the file called name inside config_dir (e.g.
/// "inventory/git.profile.toml") parses and validates as a profile. Used for
/// immediate feedback after in-app edits.
pub fn check_profile_file(config_dir: &Path, name: impl AsRef<Path>) -> Result<()> {
    let data = Lair::open(config_dir)
        .and_then(|l| l.read(name))
        .map_err(|e| e.context("could not read file"))?;
    // Validating only: no platform needed.
    let (_, problems) = profile::decode(&data, &[]).map_err(|e| Error::refused(format!("invalid TOML: {e}")))?;
    if problems.is_empty() { Ok(()) } else { Err(Error::refused(problems.join("; "))) }
}

/// Scans config_dir for *.profile.toml files and returns the parseable
/// profiles (sorted by name) plus a parse-error entry for every file that
/// could not be loaded or fails validation. Commands are resolved for
/// targets, the platform's variant keys.
pub fn discover_profiles_with_errors(
    config_dir: &Path,
    targets: &[String],
) -> (Vec<ProfileInfo>, Vec<ProfileParseError>) {
    match Lair::open(config_dir) {
        Ok(l) => l.discover_profiles(targets),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

impl Lair {
    pub(super) fn discover_profiles(&self, targets: &[String]) -> (Vec<ProfileInfo>, Vec<ProfileParseError>) {
        let Ok(entries) = self.entries(".") else {
            return (Vec::new(), Vec::new());
        };
        let (mut profiles, mut broken) = (Vec::new(), Vec::new());
        for (file, is_dir) in entries {
            let Some(name) = file.strip_suffix(PROFILE_SUFFIX).filter(|_| !is_dir) else {
                continue;
            };
            let path = self.dir.join(&file);
            let mut refuse = |err: String| {
                broken.push(ProfileParseError { name: name.to_string(), path: path.clone(), err });
            };
            if let Err(e) = check_file_name(&file) {
                log::warn!("Refused profile {}: {e}", quote(&file));
                refuse(e);
                continue;
            }
            let raw = match self.read(&file) {
                Ok(raw) => raw,
                Err(e) => {
                    log::warn!("Failed to read profile {file}: {e}");
                    refuse(e.to_string());
                    continue;
                }
            };
            match profile::decode(&raw, targets) {
                Err(e) => {
                    log::warn!("Failed to parse profile {file}: {e}");
                    refuse(e);
                }
                Ok((_, problems)) if !problems.is_empty() => refuse(problems.join("; ")),
                Ok((pf, _)) => {
                    let flaws = profile::flaws(&pf);
                    profiles.push(ProfileInfo { name: name.to_string(), path, profile: pf, flaws });
                }
            }
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        (profiles, broken)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdir::{DECK, TestDir};
    use super::*;

    #[test]
    fn check_profile_file_says_what_is_wrong() {
        let tmp = TestDir::new();
        tmp.write("ok.profile.toml", DECK);
        tmp.write("inventory/typo.profile.toml", "x = 1\ny = 1\n[[commands]]\nname = \"broken\n");
        tmp.write("grid.profile.toml", "x = 12\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"x\"\n");
        assert!(check_profile_file(tmp.path(), "ok.profile.toml").is_ok());
        let err = check_profile_file(tmp.path(), "inventory/typo.profile.toml").unwrap_err().to_string();
        assert!(err.starts_with("invalid TOML: "), "{err}");
        let err = check_profile_file(tmp.path(), "grid.profile.toml").unwrap_err().to_string();
        assert!(err.contains("x = 12 is invalid"), "{err}");
        let err = check_profile_file(tmp.path(), "gone.profile.toml").unwrap_err().to_string();
        assert!(err.starts_with("could not read file"), "{err}");
    }

    #[test]
    fn discover_sorts_and_reports_broken_files() {
        let tmp = TestDir::new();
        tmp.write("zeta.profile.toml", DECK);
        tmp.write("alpha.profile.toml", DECK);
        tmp.write("bad.profile.toml", "x = \n");
        tmp.write("nogrid.profile.toml", "[[commands]]\nname = \"a\"\ncommand = \"x\"\n");
        tmp.write("notes.toml", "ignored");
        tmp.write("inventory/stashed.profile.toml", DECK);
        tmp.mkdir("folder.profile.toml");
        let (profiles, broken) = discover_profiles_with_errors(tmp.path(), &[]);
        assert_eq!(profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["alpha", "zeta"]);
        assert_eq!(profiles[0].path, tmp.join("alpha.profile.toml"));
        assert_eq!(broken.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["bad", "nogrid"]);
        assert!(broken[1].err.contains("x is missing"), "{}", broken[1].err);
    }

    // A flawed deck loads and carries its flaws.
    #[test]
    fn a_flawed_deck_still_loads() {
        let tmp = TestDir::new();
        tmp.write("far.profile.toml", "x = 1\ny = 1\n[[commands]]\nname = \"far\"\ncommand = \"x\"\ncol = \"d\"\nrow = 5\n");
        let (profiles, broken) = discover_profiles_with_errors(tmp.path(), &[]);
        assert!(broken.is_empty());
        assert_eq!(profiles[0].flaws.len(), 1);
    }

    // A deck's file name is drawn and typed, so rako refuses one it cannot
    // draw as written: equipped it is broken with the reason, in the
    // inventory it is left out. Escapes only in this file.
    #[cfg(unix)]
    #[test]
    fn refused_file_names() {
        let tmp = TestDir::new();
        let odd = "ops\u{26a0}\u{fe0f}.profile.toml";
        tmp.write(odd, DECK);
        tmp.write(&format!("inventory/{odd}"), DECK);
        tmp.write("inventory/fine.profile.toml", DECK);
        let (profiles, broken) = discover_profiles_with_errors(tmp.path(), &[]);
        assert!(profiles.is_empty());
        assert_eq!(broken.len(), 1);
        assert!(
            broken[0].err.contains("U+FE0F") && broken[0].err.contains("Rename it to \"ops\u{26a0}.profile.toml\""),
            "{}",
            broken[0].err
        );
        let stashed = super::super::list(tmp.path(), crate::equip::Location::Inventory).unwrap();
        assert_eq!(stashed.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["fine"]);
    }
}
