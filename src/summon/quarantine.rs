//! Where fetched files wait and what a checked one is: summon owns every file
//! it brings in, from fetch to quarantine to validation, and hands the caller
//! checked files as values.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::fetch::is_git_url;
use super::validate::PROFILE_MAX_SIZE;
use crate::profile;

/// How a source is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder, // a folder on disk, read in place
    Git,    // a repository, cloned into a quarantine
    Http,   // one file, downloaded into a quarantine
}

/// Says how source is fetched: a git address, else a folder that is on disk,
/// else a file over HTTP.
pub fn classify(source: &str) -> Kind {
    if is_git_url(source) {
        Kind::Git
    } else if Path::new(source).is_dir() {
        Kind::Folder
    } else {
        Kind::Http
    }
}

/// A private temporary folder where fetched files wait until they are
/// checked. A fresh one per summon, so one a Ctrl-C left behind cannot get in
/// the way. Dropping it deletes it and everything in it.
#[derive(Debug)]
pub struct Quarantine {
    pub dir: PathBuf,
}

impl Quarantine {
    /// Makes an empty quarantine, for its owner only.
    pub fn new() -> std::io::Result<Quarantine> {
        use std::hash::{BuildHasher, Hasher};
        loop {
            let suffix = std::collections::hash_map::RandomState::new().build_hasher().finish() % 10_000_000_000;
            let dir = std::env::temp_dir().join(format!("rako-summon-{suffix:010}"));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&dir) {
                Ok(()) => return Ok(Quarantine { dir }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Quarantine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A fetched file, read once: the checks and the install all use data.
/// profile is the decoded deck of a .profile.toml; a spec leaves it empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct File {
    pub path: PathBuf,
    pub data: Vec<u8>,
    pub profile: profile::File,
}

impl File {
    /// Lists every command the deck holds, as written, every platform's
    /// variant included (profile::written_commands).
    pub fn commands(&self) -> Result<Vec<profile::Written>, String> {
        profile::written_commands(&self.data)
    }
}

/// Reads the regular file at path, up to PROFILE_MAX_SIZE.
pub fn read(path: &Path) -> Result<File, String> {
    let fh = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let info = fh.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if !info.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let mut data = Vec::new();
    fh.take(PROFILE_MAX_SIZE + 1).read_to_end(&mut data).map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() as u64 > PROFILE_MAX_SIZE {
        return Err(format!("file too large (max {PROFILE_MAX_SIZE} bytes)"));
    }
    Ok(File { path: path.to_path_buf(), data, profile: profile::File::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testdir::{DECK, TestDir};
    use super::super::validate_profile;
    use super::*;

    #[test]
    fn classify_sources() {
        let tmp = TestDir::new();
        assert_eq!(classify("git@github.com:u/r.git"), Kind::Git);
        assert_eq!(classify("https://example.com/r.git"), Kind::Git);
        assert_eq!(classify(&tmp.path().to_string_lossy()), Kind::Folder);
        assert_eq!(classify("https://example.com/a.profile.toml"), Kind::Http);
        assert_eq!(classify("/no/such/folder"), Kind::Http);
    }

    // A quarantine is a private folder that is deleted with its contents.
    #[test]
    fn quarantine_is_private_and_goes_away() {
        let q = Quarantine::new().unwrap();
        let dir = q.dir.clone();
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        std::fs::write(dir.join("x"), "x").unwrap();
        assert_ne!(Quarantine::new().unwrap().dir, dir, "a fresh one per summon");
        drop(q);
        assert!(!dir.exists());
    }

    // A checked deck is the bytes read once: a change on disk afterwards does
    // not reach it.
    #[test]
    fn a_checked_file_is_read_once() {
        let tmp = TestDir::new();
        let path = tmp.write("a.profile.toml", DECK);
        let f = validate_profile(read(&path).unwrap()).unwrap();
        std::fs::write(&path, "changed").unwrap();
        assert_eq!(f.data, DECK.as_bytes());
        assert_eq!(f.profile.commands.len(), 1);
        assert_eq!(f.commands().unwrap()[0].text, "echo a");
    }

    #[test]
    fn read_refuses_what_is_not_a_small_regular_file() {
        let tmp = TestDir::new();
        assert!(read(tmp.path()).is_err(), "a folder");
        assert!(read(&tmp.join("missing")).is_err());
        let big = tmp.write("big.profile.toml", &"x".repeat(PROFILE_MAX_SIZE as usize + 1));
        assert!(read(&big).unwrap_err().contains("file too large"));
    }
}
