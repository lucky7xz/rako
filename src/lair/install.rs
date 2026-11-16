//! Installing puts material that arrived from elsewhere (summon) into the
//! config directory. The caller hands over content and a bare name, never a
//! destination path: where it goes is worked out here, inside the root.

use std::io::Read;
use std::path::{Component, Path};

use super::paths::{ASSETS_DIR_NAME, INVENTORY_DIR_NAME, SPECS_DIR_NAME};
use super::{Error, Lair, Result};
use crate::equip::Location;
use crate::localpath::is_local;
use crate::text::quote;

/// Writes what r holds as the profile called file, equipped or in the
/// inventory, replacing one already there. A file that was a link becomes a
/// plain file; what the link pointed at is not touched.
pub fn install_profile(config_dir: &Path, loc: Location, file: &str, r: &mut dyn Read) -> Result<()> {
    bare_name(file)?;
    let name = match loc {
        Location::Equipped => Path::new(file).to_path_buf(),
        Location::Inventory => Path::new(INVENTORY_DIR_NAME).join(file),
        Location::Trash => {
            return Err(Error::refused("a profile is installed equipped or in the inventory, nowhere else"));
        }
    };
    install(config_dir, &name, r, 0o644)
}

/// Writes what r holds as the spec called file in the specs folder.
pub fn install_spec(config_dir: &Path, file: &str, r: &mut dyn Read) -> Result<()> {
    bare_name(file)?;
    install(config_dir, &Path::new(SPECS_DIR_NAME).join(file), r, 0o644)
}

/// Writes what r holds as rel (e.g. "scripts/run.sh") in the assets folder of
/// the profile called profile_name. An executable asset is installed so it
/// can be run (mode 755); any other as a plain file (644).
pub fn install_asset(config_dir: &Path, profile_name: &str, rel: &Path, r: &mut dyn Read, executable: bool) -> Result<()> {
    bare_name(profile_name)?;
    if !is_local(rel) {
        return Err(Error::refused(format!(
            "asset path {} does not stay inside the profile's assets",
            quote(&rel.to_string_lossy())
        )));
    }
    let perm = if executable { 0o755 } else { 0o644 };
    install(config_dir, &Path::new(ASSETS_DIR_NAME).join(profile_name).join(rel), r, perm)
}

/// Makes sure the inventory folder exists.
pub fn make_inventory(config_dir: &Path) -> Result<()> {
    Lair::create(config_dir)?.mkdir_all(INVENTORY_DIR_NAME)
}

/// Makes sure the specs folder exists.
pub fn make_specs(config_dir: &Path) -> Result<()> {
    Lair::create(config_dir)?.mkdir_all(SPECS_DIR_NAME)
}

fn install(config_dir: &Path, name: &Path, r: &mut dyn Read, perm: u32) -> Result<()> {
    let l = Lair::open(config_dir)?;
    if let Some(parent) = name.parent() {
        l.mkdir_all(parent)?;
    }
    l.replace_from(name, r, perm)
}

/// Accepts a plain file or folder name: no separators, no "..".
fn bare_name(name: &str) -> Result<()> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(only)), None) if only == name => Ok(()),
        _ => Err(Error::refused(format!("{} is not a plain name", quote(name)))),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdir::{DECK, TestDir};
    use super::*;

    fn data(s: &str) -> &[u8] {
        s.as_bytes()
    }

    #[test]
    fn install_puts_each_kind_in_its_place() {
        let tmp = TestDir::new();
        install_profile(tmp.path(), Location::Equipped, "a.profile.toml", &mut data(DECK)).unwrap();
        install_profile(tmp.path(), Location::Inventory, "b.profile.toml", &mut data(DECK)).unwrap();
        install_spec(tmp.path(), "dev.spec.toml", &mut data("profiles = []\n")).unwrap();
        install_asset(tmp.path(), "a", Path::new("scripts/run.sh"), &mut data("#!/bin/sh\n"), true).unwrap();
        install_asset(tmp.path(), "a", Path::new("notes.txt"), &mut data("n"), false).unwrap();
        for name in ["a.profile.toml", "inventory/b.profile.toml", "specs/dev.spec.toml", "assets/a/scripts/run.sh", "assets/a/notes.txt"] {
            assert!(tmp.join(name).is_file(), "{name}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |name: &str| std::fs::metadata(tmp.join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode("assets/a/scripts/run.sh"), mode("assets/a/notes.txt")), (0o755, 0o644));
        }
        // Installing again replaces.
        install_profile(tmp.path(), Location::Equipped, "a.profile.toml", &mut data("new")).unwrap();
        assert_eq!(tmp.read("a.profile.toml"), "new");
        assert!(install_profile(tmp.path(), Location::Trash, "a.profile.toml", &mut data("x")).is_err());
    }

    // The name handed over decides nothing about the folder: a name with a
    // path in it is refused before the directory is even asked.
    #[test]
    fn install_refuses_names_that_are_not_plain() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        for bad in ["", ".", "..", "../x.profile.toml", "inventory/x.profile.toml", "/abs.profile.toml", "x/"] {
            assert!(install_profile(&cfg, Location::Equipped, bad, &mut data("x")).is_err(), "{bad:?}");
            assert!(install_spec(&cfg, bad, &mut data("x")).is_err(), "{bad:?}");
            assert!(install_asset(&cfg, bad, Path::new("f"), &mut data("x"), false).is_err(), "{bad:?}");
        }
        for bad in ["", "../f", "a/../../f", "/abs"] {
            assert!(install_asset(&cfg, "p", Path::new(bad), &mut data("x"), false).is_err(), "{bad:?}");
        }
        assert_eq!(std::fs::read_dir(&cfg).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1, "nothing beside the config folder");
    }

    // A summon cannot write through a linked inventory, specs or assets folder.
    #[cfg(unix)]
    #[test]
    fn install_refuses_a_linked_subfolder() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        let out = tmp.mkdir("out");
        for name in ["inventory", "specs", "assets"] {
            symlink(&out, cfg.join(name)).unwrap();
        }
        assert!(install_profile(&cfg, Location::Inventory, "a.profile.toml", &mut data("x")).unwrap_err().is_linked_folder());
        assert!(install_spec(&cfg, "a.spec.toml", &mut data("x")).unwrap_err().is_linked_folder());
        assert!(install_asset(&cfg, "a", Path::new("f"), &mut data("x"), false).unwrap_err().is_linked_folder());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    }
}
