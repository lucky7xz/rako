use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use cap_std::fs::OpenOptions;

use super::paths::{ASSETS_DIR_NAME, INVENTORY_DIR_NAME, SPECS_DIR_NAME, TRASH_DIR_NAME};
use super::{Error, Lair, Result};

const LAYOUT_HINT: &str = "Link the whole rako folder or single files instead. See https://chronyx.xyz/docs/drako/first-run/#linking-your-config";

/// Says whether config_dir is laid out the way rako supports. A subfolder
/// rako keeps (inventory, specs, assets, trash) may not be a link that leaves
/// it; the error names every one that is, and what to do instead. A folder
/// that does not exist yet, or cannot be opened, has nothing to check.
pub fn check_layout(config_dir: &Path) -> Result<()> {
    let Ok(l) = Lair::open(config_dir) else {
        return Ok(());
    };
    let linked: Vec<&str> = [INVENTORY_DIR_NAME, SPECS_DIR_NAME, ASSETS_DIR_NAME, TRASH_DIR_NAME]
        .into_iter()
        .filter(|name| l.links_out(name))
        .collect();
    match linked.as_slice() {
        [] => Ok(()),
        [one] => Err(Error::refused(format!(
            "{one} is a linked folder, and rako does not support linked folders.\n{LAYOUT_HINT}"
        ))),
        [rest @ .., last] => Err(Error::refused(format!(
            "{} and {last} are linked folders, and rako does not support linked folders.\n{LAYOUT_HINT}",
            rest.join(", ")
        ))),
    }
}

/// What rako asks about a file before acting on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stat {
    pub len: u64,
    /// Which file on disk this is, where the system can say.
    id: Option<(u64, u64)>,
}

#[cfg(unix)]
fn cap_id(m: &cap_std::fs::Metadata) -> Option<(u64, u64)> {
    use cap_std::fs::MetadataExt;
    Some((m.dev(), m.ino()))
}

#[cfg(unix)]
fn std_id(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn cap_id(_: &cap_std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(not(unix))]
fn std_id(_: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

impl Lair {
    /// Reports whether name is a link to a folder outside the directory. A
    /// link that stays inside is fine: the directory follows it.
    fn links_out(&self, name: &str) -> bool {
        self.is_link(name) && self.root.metadata(name).is_err() && self.dir.join(name).is_dir()
    }

    /// The content of a file rako loads. It is the one place a path may leave
    /// the directory: a file that is itself a link pointing elsewhere (stow
    /// and home-manager make these from a dotfiles repository) is followed,
    /// because the user put it there to be read. Nothing is ever written this
    /// way.
    pub(super) fn read(&self, name: impl AsRef<Path>) -> Result<Vec<u8>> {
        let name = name.as_ref();
        match self.root.read(name) {
            Ok(data) => Ok(data),
            Err(_) if self.is_link(name) => Ok(std::fs::read(self.dir.join(name))?),
            Err(e) => Err(self.explain(name, e)),
        }
    }

    /// read's twin: it sees through a linked file the same way, so "is it
    /// there?" and "what does it hold?" never disagree.
    pub(super) fn stat(&self, name: impl AsRef<Path>) -> Result<Stat> {
        let name = name.as_ref();
        match self.root.metadata(name) {
            Ok(m) => Ok(Stat { len: m.len(), id: cap_id(&m) }),
            Err(_) if self.is_link(name) => {
                let m = std::fs::metadata(self.dir.join(name))?;
                Ok(Stat { len: m.len(), id: std_id(&m) })
            }
            Err(e) => Err(self.explain(name, e)),
        }
    }

    /// Reports whether anything, a dangling link included, stands at name.
    pub(super) fn occupied(&self, name: impl AsRef<Path>) -> bool {
        self.root.symlink_metadata(name).is_ok()
    }

    /// Reports whether name itself is a symbolic link. A name that passes
    /// through a linked folder, or steps out with "..", is not one: the
    /// directory refuses to look.
    pub(super) fn is_link(&self, name: impl AsRef<Path>) -> bool {
        self.root.symlink_metadata(name).is_ok_and(|m| m.file_type().is_symlink())
    }

    /// Turns the failure of an operation on name into LinkedFolder when the
    /// reason is a linked subfolder on the way, so the user is told what to
    /// change. Any other error passes through.
    pub(super) fn explain(&self, name: impl AsRef<Path>, err: std::io::Error) -> Error {
        let first = match name.as_ref().components().next() {
            Some(Component::Normal(first)) => first.to_string_lossy().into_owned(),
            _ => return err.into(),
        };
        if self.is_link(&first) && self.dir.join(&first).is_dir() {
            return Error::LinkedFolder(first);
        }
        err.into()
    }

    /// Lists the directory called name ("." for the config directory itself)
    /// as (file name, is a folder), sorted by file name.
    pub(super) fn entries(&self, name: impl AsRef<Path>) -> Result<Vec<(String, bool)>> {
        let name = name.as_ref();
        let list = (|| {
            let mut list = Vec::new();
            for entry in self.root.read_dir(name)? {
                let entry = entry?;
                list.push((entry.file_name().to_string_lossy().into_owned(), entry.file_type()?.is_dir()));
            }
            Ok(list)
        })();
        let mut list: Vec<(String, bool)> = list.map_err(|e| self.explain(name, e))?;
        list.sort();
        Ok(list)
    }

    /// Makes the folder called name, and its parents, inside the directory.
    pub(super) fn mkdir_all(&self, name: impl AsRef<Path>) -> Result<()> {
        let name = name.as_ref();
        if name.as_os_str().is_empty() || name == Path::new(".") {
            return Ok(());
        }
        self.root.create_dir_all(name).map_err(|e| self.explain(name, e))
    }

    /// Creates name holding data, or reports false when anything is there
    /// already; create_new keeps "never overwrite" true under races and links.
    pub(super) fn write_new(&self, name: impl AsRef<Path>, data: &[u8]) -> Result<bool> {
        let name = name.as_ref();
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        set_mode(&mut options, 0o644);
        match self.root.open_with(name, &options) {
            Ok(mut f) => {
                f.write_all(data)?;
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            // A dangling link stands there: something is there already.
            Err(_) if self.is_link(name) => Ok(false),
            Err(e) => Err(self.explain(name, e)),
        }
    }

    /// Puts data in name; see replace_from.
    pub(super) fn replace(&self, name: impl AsRef<Path>, data: &[u8]) -> Result<()> {
        self.replace_from(name, &mut &data[..], 0o644)
    }

    /// Puts what r holds in name through a temp file next to it and a rename,
    /// so a crash mid-write never leaves name truncated. A name that was a
    /// link becomes a plain file; what the link pointed at is not touched.
    /// The file ends up with exactly the mode perm.
    pub(super) fn replace_from(&self, name: impl AsRef<Path>, r: &mut dyn Read, perm: u32) -> Result<()> {
        let name = name.as_ref();
        let stem = name.file_stem().unwrap_or_default().to_string_lossy();
        let folder = name.parent().unwrap_or(Path::new(""));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        set_mode(&mut options, 0o600);

        let (tmp, mut f) = loop {
            let tmp = folder.join(format!(".{stem}-{:016x}.tmp", random()));
            match self.root.open_with(&tmp, &options) {
                Ok(f) => break (tmp, f),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(self.explain(name, e)),
            }
        };
        let written = (|| {
            std::io::copy(r, &mut f)?;
            set_permissions(&f, perm)?;
            f.sync_all()?;
            drop(f);
            self.root.rename(&tmp, &self.root, name)
        })();
        if written.is_err() {
            let _ = self.root.remove_file(&tmp); // gone after the rename; cleans up on failure
        }
        written.map_err(|e| self.explain(name, e))
    }

    /// Deletes name; one already gone is fine.
    pub(super) fn remove(&self, name: impl AsRef<Path>) -> Result<()> {
        let name = name.as_ref();
        match self.root.remove_file(name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(self.explain(name, e)),
            _ => Ok(()),
        }
    }
}

#[cfg(unix)]
pub(super) fn set_mode(options: &mut OpenOptions, mode: u32) {
    use cap_std::fs::OpenOptionsExt;
    options.mode(mode);
}

#[cfg(not(unix))]
pub(super) fn set_mode(_: &mut OpenOptions, _: u32) {}

#[cfg(unix)]
pub(super) fn set_permissions(f: &cap_std::fs::File, mode: u32) -> std::io::Result<()> {
    use cap_std::fs::PermissionsExt;
    f.set_permissions(cap_std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
pub(super) fn set_permissions(_: &cap_std::fs::File, _: u32) -> std::io::Result<()> {
    Ok(())
}

/// A number nobody else has, for a temp file's name.
fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// Reports whether the file called name (e.g. "inventory/git.profile.toml")
/// is in config_dir. A file the user linked there counts, like for read.
pub fn exists(config_dir: &Path, name: impl AsRef<Path>) -> bool {
    Lair::open(config_dir).is_ok_and(|l| l.stat(name).is_ok())
}

/// The content of the file called name in config_dir, read the way the loader
/// reads it: a file linked into the folder is followed.
pub fn read_file(config_dir: &Path, name: impl AsRef<Path>) -> Result<Vec<u8>> {
    Lair::open(config_dir)?.read(name)
}

/// Reports whether the file called name in config_dir is src, one file on
/// disk: a deck that is a link to the very file being summoned.
pub fn same_file(config_dir: &Path, name: impl AsRef<Path>, src: &Path) -> bool {
    let Ok(l) = Lair::open(config_dir) else { return false };
    let (Ok(ours), Ok(theirs)) = (l.stat(name), std::fs::metadata(src)) else {
        return false;
    };
    ours.id.is_some() && ours.id == std_id(&theirs)
}

/// The path of name under dir, for messages.
pub(super) fn shown(dir: &Path, name: impl AsRef<Path>) -> PathBuf {
    let name = name.as_ref();
    if name == Path::new(".") { dir.to_path_buf() } else { dir.join(name) }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::super::testdir::{DECK, TestDir};
    use super::*;

    // The promise of the module: a write cannot leave the directory, even
    // when a link inside it points somewhere else.
    #[test]
    fn writes_do_not_follow_a_link_out() {
        let tmp = TestDir::new();
        let (cfg, outside) = (tmp.mkdir("rako"), tmp.mkdir("outside"));
        symlink(&outside, cfg.join("inventory")).unwrap();
        symlink(outside.join("victim.toml"), cfg.join("pivot.toml")).unwrap();
        let l = Lair::open(&cfg).unwrap();

        let err = l.write_new("inventory/x.profile.toml", b"x").unwrap_err();
        assert!(err.is_linked_folder(), "{err}");
        let err = l.replace("inventory/x.profile.toml", b"x").unwrap_err();
        assert!(err.is_linked_folder(), "{err}");
        assert!(l.mkdir_all("inventory/sub").unwrap_err().is_linked_folder());
        assert!(l.write_new("../escape.toml", b"x").is_err());
        assert!(l.replace("../escape.toml", b"x").is_err());

        // A dangling link: never overwrite holds, nothing is written through it.
        assert_eq!(l.write_new("pivot.toml", b"x").unwrap(), false);

        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing may appear outside");
        assert!(!tmp.join("escape.toml").exists());
    }

    // A file the user linked into the folder is read: settings, themes and
    // profiles may live in a dotfiles repository.
    #[test]
    fn linked_files_are_read() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        let dotfile = tmp.write("dotfiles/work.profile.toml", DECK);
        symlink(&dotfile, cfg.join("work.profile.toml")).unwrap();
        let l = Lair::open(&cfg).unwrap();
        assert_eq!(l.read("work.profile.toml").unwrap(), DECK.as_bytes());
        assert_eq!(l.stat("work.profile.toml").unwrap().len, DECK.len() as u64);
        assert!(exists(&cfg, "work.profile.toml"));
        assert_eq!(read_file(&cfg, "work.profile.toml").unwrap(), DECK.as_bytes());
        assert!(same_file(&cfg, "work.profile.toml", &dotfile), "it sees through the link");
        assert!(!same_file(&cfg, "work.profile.toml", &tmp.write("other.toml", DECK)));
    }

    // Reading follows a linked file and nothing else: not "..", and not a
    // path that goes through a linked subfolder.
    #[test]
    fn reads_do_not_leave_any_other_way() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("secret.toml", "secret");
        tmp.write("outside/a.profile.toml", DECK);
        symlink(tmp.join("outside"), cfg.join("inventory")).unwrap();
        let l = Lair::open(&cfg).unwrap();
        assert!(l.read("../secret.toml").is_err());
        let err = l.read("inventory/a.profile.toml").unwrap_err();
        assert!(err.is_linked_folder(), "{err}");
        assert!(l.entries("inventory").unwrap_err().is_linked_folder());
        assert!(!exists(&cfg, "inventory/a.profile.toml"));
    }

    // Writing replaces a linked file with a file of rako's own; what the link
    // pointed at stays as it was.
    #[test]
    fn writing_never_goes_through_a_link() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        let target = tmp.write("dotfiles/pivot.toml", "locked = \"theirs\"\n");
        symlink(&target, cfg.join("pivot.toml")).unwrap();
        let l = Lair::open(&cfg).unwrap();
        l.replace("pivot.toml", b"locked = \"ours\"\n").unwrap();
        assert!(!l.is_link("pivot.toml"), "the link became a plain file");
        assert_eq!(tmp.read("rako/pivot.toml"), "locked = \"ours\"\n");
        assert_eq!(tmp.read("dotfiles/pivot.toml"), "locked = \"theirs\"\n");
        let leftovers: Vec<_> =
            l.entries(".").unwrap().into_iter().filter(|(name, _)| name.ends_with(".tmp")).collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn replace_from_sets_the_mode_asked_for() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TestDir::new();
        let l = Lair::open(tmp.path()).unwrap();
        l.replace_from("run.sh", &mut &b"#!/bin/sh\n"[..], 0o755).unwrap();
        l.replace("plain.toml", b"x").unwrap();
        let mode = |name: &str| std::fs::metadata(tmp.join(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("run.sh"), mode("plain.toml")), (0o755, 0o644));
    }

    // The layout check names every subfolder that is a link leaving rako's
    // folder; a real folder and a link that stays inside are fine.
    #[test]
    fn check_layout_names_linked_folders() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.mkdir("rako/inventory");
        tmp.mkdir("rako/real-specs");
        symlink("real-specs", cfg.join("specs")).unwrap();
        assert!(check_layout(&cfg).is_ok(), "a link that stays inside is fine");

        symlink(tmp.mkdir("out1"), cfg.join("trash")).unwrap();
        let err = check_layout(&cfg).unwrap_err().to_string();
        assert!(err.starts_with("trash is a linked folder, and rako does not support linked folders.\n"), "{err}");

        std::fs::remove_dir(cfg.join("inventory")).unwrap();
        symlink(tmp.mkdir("out2"), cfg.join("inventory")).unwrap();
        symlink(tmp.mkdir("out3"), cfg.join("assets")).unwrap();
        let err = check_layout(&cfg).unwrap_err().to_string();
        assert!(err.starts_with("inventory, assets and trash are linked folders"), "{err}");

        // A folder that does not exist yet (first run) has nothing to check.
        assert!(check_layout(&tmp.join("missing")).is_ok());
    }
}
