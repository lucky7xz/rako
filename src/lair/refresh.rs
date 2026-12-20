//! refresh-bootstrap's half in the config folder: which shipped files the
//! user has in another version, and putting the shipped one back.

use std::path::{Path, PathBuf};

use super::bootstrap::shipped_files;
use super::paths::INVENTORY_DIR_NAME;
use super::{Error, Lair, Result};
use crate::equip::PROFILE_SUFFIX;

/// Where the user's copy of a shipped file may be: a deck lives equipped
/// (config root) or stashed (inventory/), whichever folder it shipped in;
/// anything else stays where it shipped.
fn live_places(rel: &str) -> Vec<PathBuf> {
    if rel.ends_with(PROFILE_SUFFIX) {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        return vec![PathBuf::from(base), Path::new(INVENTORY_DIR_NAME).join(base)];
    }
    vec![PathBuf::from(rel)]
}

fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The shipped files the user has under the same name whose content differs
/// from what this rako ships, by their place in the config directory
/// ("core.profile.toml", "inventory/ssh-101.profile.toml", …); then the ones
/// that are links, apart: refresh leaves them alone. A missing file is
/// restore-bootstrap's business and is not reported.
pub fn differing_bootstrap(config_dir: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let l = Lair::open(config_dir)?;
    let (mut differ, mut links) = (Vec::new(), Vec::new());
    for (rel, data) in shipped_files() {
        for live in live_places(rel) {
            let meta = match l.root.symlink_metadata(&live) {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(l.explain(&live, e)),
            };
            if meta.file_type().is_symlink() {
                links.push(slashed(&live));
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            if l.read(&live)? != data {
                differ.push(slashed(&live));
            }
        }
    }
    Ok((differ, links))
}

/// Replaces live, a file differing_bootstrap reported, with the version this
/// rako ships: the user's copy goes to the trash first, under a timestamped
/// name, so nothing is lost. A deck stays where it is, equipped or stashed.
pub fn refresh_bootstrap_file(config_dir: &Path, live: &str) -> Result<()> {
    let l = Lair::open(config_dir)?;
    let live = PathBuf::from(live);
    for (rel, data) in shipped_files() {
        if live_places(rel).contains(&live) {
            return l.refresh(&live, data);
        }
    }
    Err(Error::refused(format!("{} is not a file rako ships", slashed(&live))))
}

impl Lair {
    fn refresh(&self, live: &Path, data: &[u8]) -> Result<()> {
        if self.is_link(live) {
            return Err(Error::refused(format!("{} is a link, left alone", slashed(live))));
        }
        self.move_to_trash(live)?;
        if !self.write_new(live, data)? {
            return Err(Error::refused(format!(
                "{} appeared again after it went to the trash; left alone",
                slashed(live)
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::restore_bootstrap;
    use crate::lair::testdir::TestDir;

    /// The content this rako ships for rel.
    fn shipped(rel: &str) -> String {
        let (_, data) = shipped_files().find(|(r, _)| *r == rel).unwrap();
        String::from_utf8(data.to_vec()).unwrap()
    }

    fn fresh_lair() -> TestDir {
        let dir = TestDir::new();
        let (_, result) = restore_bootstrap(dir.path());
        result.unwrap();
        dir
    }

    #[test]
    fn fresh_is_current() {
        let dir = fresh_lair();
        assert_eq!(differing_bootstrap(dir.path()).unwrap(), (vec![], vec![]), "fresh folder: want nothing");
    }

    // Only files that are there and differ are reported; a missing one is
    // restore's business, and config.toml is the user's own.
    #[test]
    fn reports_what_differs() {
        let dir = fresh_lair();
        dir.write("inventory/ssh-101.profile.toml", "# mine\n");
        dir.write("specs/admin.spec.toml", "# mine\n");
        dir.write("config.toml", "x = 3\n");
        std::fs::remove_file(dir.join("themes.toml")).unwrap();
        let (differ, _) = differing_bootstrap(dir.path()).unwrap();
        assert_eq!(differ, ["inventory/ssh-101.profile.toml", "specs/admin.spec.toml"]);
    }

    // A shipped deck the user equipped is found in the config root.
    #[test]
    fn finds_an_equipped_deck() {
        let dir = fresh_lair();
        std::fs::rename(dir.join("inventory/tmux-101.profile.toml"), dir.join("tmux-101.profile.toml")).unwrap();
        dir.write("tmux-101.profile.toml", "# mine\n");
        let (differ, _) = differing_bootstrap(dir.path()).unwrap();
        assert_eq!(differ, ["tmux-101.profile.toml"], "want the equipped deck");
    }

    // A linked file (a dotfiles repo) is reported apart and never replaced.
    #[cfg(unix)]
    #[test]
    fn links_are_left_alone() {
        let (dir, out) = (fresh_lair(), TestDir::new());
        std::fs::remove_file(dir.join("inventory/jukebox.profile.toml")).unwrap();
        let outside = out.write("jukebox.profile.toml", "# mine\n");
        std::os::unix::fs::symlink(&outside, dir.join("inventory/jukebox.profile.toml")).unwrap();
        let (differ, links) = differing_bootstrap(dir.path()).unwrap();
        assert!(differ.is_empty() && links == ["inventory/jukebox.profile.toml"], "differ {differ:?}, links {links:?}");
        assert!(refresh_bootstrap_file(dir.path(), "inventory/jukebox.profile.toml").is_err(), "a link was replaced");
        assert_eq!(out.read("jukebox.profile.toml"), "# mine\n", "the link's target changed");
    }

    // Replacing puts the shipped version in place and the user's copy in the
    // trash; an equipped deck stays equipped.
    #[test]
    fn trash_first() {
        let dir = fresh_lair();
        std::fs::rename(dir.join("inventory/ssh-101.profile.toml"), dir.join("ssh-101.profile.toml")).unwrap();
        dir.write("ssh-101.profile.toml", "# mine\n");
        refresh_bootstrap_file(dir.path(), "ssh-101.profile.toml").unwrap();
        assert_eq!(dir.read("ssh-101.profile.toml"), shipped("inventory/ssh-101.profile.toml"), "not the shipped deck");
        assert!(!dir.join("inventory/ssh-101.profile.toml").exists(), "a second copy appeared in the inventory");
        let trash: Vec<String> =
            std::fs::read_dir(dir.join("trash")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(trash.len() == 1 && trash[0].starts_with("ssh-101.profile.toml."), "trash = {trash:?}");
        assert_eq!(dir.read(&format!("trash/{}", trash[0])), "# mine\n", "the trash holds the user's copy");
        assert!(differing_bootstrap(dir.path()).unwrap().0.is_empty(), "still differs after refresh");
    }

    // Only files rako ships can be refreshed.
    #[test]
    fn refuses_others() {
        let dir = fresh_lair();
        for name in ["config.toml", "inventory/mine.profile.toml", "../ssh-101.profile.toml"] {
            assert!(refresh_bootstrap_file(dir.path(), name).is_err(), "refresh_bootstrap_file({name:?}) did not refuse");
        }
    }
}
