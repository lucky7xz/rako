use std::path::Path;

use super::paths::SPECS_DIR_NAME;
use super::{Error, Lair, Result};
use crate::equip::SPEC_SUFFIX;
use crate::tomlx::{self, Fields};

/// One spec found on disk. err is set when the file does not parse, in which
/// case profiles is empty; the entry is still returned so callers can show
/// the spec and say why it is unusable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpecInfo {
    pub name: String, // "dev"
    pub file: String, // "dev.spec.toml"
    pub profiles: Vec<String>,
    pub err: Option<String>,
}

/// Reads the profile list out of the spec file called file (e.g.
/// "dev.spec.toml") in config_dir's specs folder. It is the single decoder
/// for the format: the CLI commands and the TUI inventory both go through
/// here, so "what a spec is" is stated once.
pub fn load_spec(config_dir: &Path, file: &str) -> Result<Vec<String>> {
    Lair::open(config_dir)?.load_spec(file)
}

impl Lair {
    fn load_spec(&self, file: &str) -> Result<Vec<String>> {
        let data = self.read(Path::new(SPECS_DIR_NAME).join(file))?;
        let decode = || -> std::result::Result<Vec<String>, String> {
            let doc = tomlx::parse(&data)?;
            let mut f = Fields::new(&doc);
            let profiles = f.strings("profiles")?.unwrap_or_default();
            // A typo like "profile" must not read as an empty list: applying
            // that stashes every deck.
            let unknown = f.unread();
            if !unknown.is_empty() {
                return Err(format!("unrecognized key(s): {} (check for a typo)", unknown.join(", ")));
            }
            Ok(profiles)
        };
        decode().map_err(Error::Refused)
    }
}

/// Returns every *.spec.toml in config_dir's specs folder, sorted by name,
/// with each file's parse error carried on its own entry rather than failing
/// the scan: one unreadable spec must not hide the rest. A missing folder
/// yields no specs and no error.
pub fn discover_specs(config_dir: &Path) -> Result<Vec<SpecInfo>> {
    let l = match Lair::open(config_dir) {
        Ok(l) => l,
        Err(e) if e.is_not_found() => return Ok(Vec::new()),
        Err(e) => return Err(e.context("could not read specs dir")),
    };
    // Specs are not normalized, so norm == name.
    let entries =
        l.list(SPECS_DIR_NAME, SPEC_SUFFIX, |s| s.to_string()).map_err(|e| e.context("could not read specs dir"))?;
    Ok(entries
        .into_iter()
        .map(|e| match l.load_spec(&e.file) {
            Ok(profiles) => SpecInfo { name: e.name, file: e.file, profiles, err: None },
            Err(err) => SpecInfo { name: e.name, file: e.file, profiles: Vec::new(), err: Some(err.to_string()) },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::testdir::TestDir;
    use super::*;

    #[test]
    fn load_spec_reads_profiles() {
        let tmp = TestDir::new();
        tmp.write("specs/dev.spec.toml", "profiles = [\"git\", \"docker\"]\n");
        tmp.write("specs/empty.spec.toml", "profiles = []\n");
        tmp.write("specs/bad.spec.toml", "profiles = [\n");
        tmp.write("specs/typo.spec.toml", "profile = [\"git\"]\n");
        assert_eq!(load_spec(tmp.path(), "dev.spec.toml").unwrap(), ["git", "docker"]);
        assert!(load_spec(tmp.path(), "empty.spec.toml").unwrap().is_empty(), "an empty list is not an error");
        assert!(load_spec(tmp.path(), "bad.spec.toml").is_err());
        assert!(load_spec(tmp.path(), "missing.spec.toml").unwrap_err().is_not_found());
        // A mistyped key must not read as an empty list: applying that strips every deck.
        let err = load_spec(tmp.path(), "typo.spec.toml").unwrap_err().to_string();
        assert_eq!(err, "unrecognized key(s): profile (check for a typo)");
    }

    // One unreadable spec must not cost the caller every other spec in the
    // directory. Spec names are shown as written: no lowercasing.
    #[test]
    fn discover_specs_carries_per_file_errors() {
        let tmp = TestDir::new();
        tmp.write("specs/Dev.spec.toml", "profiles = [\"git\"]\n");
        tmp.write("specs/bad.spec.toml", "profiles = [\n");
        tmp.write("specs/readme.md", "not a spec");
        let specs = discover_specs(tmp.path()).unwrap();
        assert_eq!(specs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Dev", "bad"]);
        assert_eq!((specs[0].file.as_str(), specs[0].profiles.len(), specs[0].err.is_none()), ("Dev.spec.toml", 1, true));
        assert!(specs[1].err.is_some() && specs[1].profiles.is_empty());
    }

    #[test]
    fn a_missing_folder_has_no_specs() {
        let tmp = TestDir::new();
        assert!(discover_specs(tmp.path()).unwrap().is_empty());
        assert!(discover_specs(&tmp.join("missing")).unwrap().is_empty());
    }
}
