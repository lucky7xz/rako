use std::path::Path;

use super::paths::PIVOT_FILE_NAME;
use super::{Error, Lair, Result};
use crate::tomlx::{self, Fields, Table, Value};

/// TUI state that must survive restarts: which profile is anchored for
/// launching, and the order of equipped profiles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PivotFile {
    pub locked: String,
    pub equipped_order: Vec<String>,
}

/// Loads the pivot file; a missing file, or a config directory that does not
/// exist yet, is an empty pivot, not an error.
pub fn read_pivot_profile(config_dir: &Path) -> Result<PivotFile> {
    match Lair::open(config_dir) {
        Ok(l) => l.read_pivot(),
        Err(e) if e.is_not_found() => Ok(PivotFile::default()),
        Err(e) => Err(e),
    }
}

/// Records name as the anchored profile, preserving the equipped order. An
/// unreadable pivot.toml is reported, never replaced.
pub fn write_pivot_locked(config_dir: &Path, name: &str) -> Result<()> {
    Lair::create(config_dir)?.lock_profile(name)
}

/// Records the equipped-profile order, preserving the lock. An unreadable
/// pivot.toml is reported, never replaced.
pub fn write_pivot_equipped_order(config_dir: &Path, order: &[String]) -> Result<()> {
    let l = Lair::create(config_dir)?;
    let mut pf = l.read_pivot()?;
    pf.equipped_order = order.to_vec();
    l.write_pivot(&pf)
}

/// Clears the lock, preserving the equipped order. When no order remains, the
/// file itself goes; one already gone is fine.
pub fn delete_pivot_profile(config_dir: &Path) -> Result<()> {
    let l = match Lair::open(config_dir) {
        Ok(l) => l,
        Err(e) if e.is_not_found() => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut pf = l.read_pivot()?;
    if pf.equipped_order.is_empty() {
        return l.remove(PIVOT_FILE_NAME);
    }
    pf.locked = String::new();
    l.write_pivot(&pf)
}

impl Lair {
    /// Loads pivot.toml; a missing file is an empty pivot.
    pub(super) fn read_pivot(&self) -> Result<PivotFile> {
        let data = match self.read(PIVOT_FILE_NAME) {
            Ok(data) => data,
            Err(e) if e.is_not_found() => return Ok(PivotFile::default()),
            Err(e) => return Err(e),
        };
        let decode = || -> std::result::Result<PivotFile, String> {
            let doc = tomlx::parse(&data)?;
            let mut f = Fields::new(&doc);
            Ok(PivotFile {
                locked: f.string("locked")?.unwrap_or_default(),
                equipped_order: f.strings("equipped_order")?.unwrap_or_default(),
            })
        };
        decode().map_err(Error::Refused)
    }

    /// Replaces pivot.toml whole.
    fn write_pivot(&self, pf: &PivotFile) -> Result<()> {
        let mut doc = Table::new();
        doc.insert("locked".into(), Value::String(pf.locked.clone()));
        doc.insert(
            "equipped_order".into(),
            Value::Array(pf.equipped_order.iter().cloned().map(Value::String).collect()),
        );
        self.replace(PIVOT_FILE_NAME, doc.to_string().as_bytes())
    }

    /// Records name as the anchored profile, preserving the equipped order.
    pub(super) fn lock_profile(&self, name: &str) -> Result<()> {
        let mut pf = self.read_pivot()?;
        pf.locked = name.trim().to_string();
        self.write_pivot(&pf)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdir::TestDir;
    use super::*;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lock_and_order_keep_each_other() {
        let tmp = TestDir::new();
        let cfg = tmp.join("rako");
        assert_eq!(read_pivot_profile(&cfg).unwrap(), PivotFile::default(), "no folder yet: an empty pivot");
        assert!(!cfg.exists(), "reading creates nothing");

        write_pivot_locked(&cfg, "  work ").unwrap();
        write_pivot_equipped_order(&cfg, &strings(&["b", "a \"q\""])).unwrap();
        assert_eq!(
            read_pivot_profile(&cfg).unwrap(),
            PivotFile { locked: "work".into(), equipped_order: strings(&["b", "a \"q\""]) }
        );
        write_pivot_locked(&cfg, "play").unwrap();
        assert_eq!(read_pivot_profile(&cfg).unwrap().equipped_order, strings(&["b", "a \"q\""]));

        // Clearing the lock keeps the order, and with it the file.
        delete_pivot_profile(&cfg).unwrap();
        let pf = read_pivot_profile(&cfg).unwrap();
        assert_eq!((pf.locked.as_str(), pf.equipped_order.len()), ("", 2));
    }

    // drako and rako write the same pivot file.
    #[test]
    fn reads_the_file_drako_writes() {
        let tmp = TestDir::new();
        tmp.write("pivot.toml", "locked = \"core\"\nequipped_order = [\"core\", \"git\"]\n");
        assert_eq!(
            read_pivot_profile(tmp.path()).unwrap(),
            PivotFile { locked: "core".into(), equipped_order: strings(&["core", "git"]) }
        );
    }

    #[test]
    fn a_lock_only_file_is_removed() {
        let tmp = TestDir::new();
        write_pivot_locked(tmp.path(), "work").unwrap();
        delete_pivot_profile(tmp.path()).unwrap();
        assert!(!tmp.join("pivot.toml").exists());
        // The watcher may not have caught up with a pivot file removed
        // elsewhere; clearing a lock that is already gone is not an error.
        delete_pivot_profile(tmp.path()).unwrap();
        delete_pivot_profile(&tmp.join("missing")).unwrap();
    }

    // A pivot.toml with a typo still holds the user's order; writing the lock
    // must not silently replace it.
    #[test]
    fn an_unreadable_file_is_kept() {
        let tmp = TestDir::new();
        let broken = "equipped_order = [\"a\", \"b\"\n";
        tmp.write("pivot.toml", broken);
        assert!(write_pivot_locked(tmp.path(), "work").is_err());
        assert!(write_pivot_equipped_order(tmp.path(), &strings(&["x"])).is_err());
        assert!(delete_pivot_profile(tmp.path()).is_err());
        assert_eq!(tmp.read("pivot.toml"), broken);
    }
}
