//! rako's config directory: every file rako owns is reached through a Lair,
//! and a Lair cannot be led outside its directory. A name with ".." in it, or
//! a link pointing elsewhere, is refused by the directory handle itself
//! (cap-std), not by a check someone has to remember.

mod bootstrap;
mod cwd;
mod discover;
mod files;
mod install;
mod linktarget;
mod load;
mod logs;
mod paths;
mod pivot;
mod profiles;
mod refresh;
mod select;
mod spec;
mod themes;
mod watch;

use std::fmt;
use std::path::{Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::Dir;

pub use bootstrap::{restore_bootstrap, restore_core_profile, write_settings_template};
pub use cwd::{cwd_name, write_cwd};
pub use discover::{check_profile_file, discover_profiles_with_errors};
pub use files::{check_layout, exists, read_file, same_file};
pub use install::{install_asset, install_profile, install_spec, make_inventory, make_specs};
pub use linktarget::{count_links, dir_link_target, link_target};
pub use load::load_config;
pub use logs::{LOG_FILE_NAMES, delete_logs, log_to};
pub use paths::*;
pub use pivot::{PivotFile, delete_pivot_profile, read_pivot_profile, write_pivot_equipped_order, write_pivot_locked};
pub use profiles::{
    check_file_name, deck_files, list, location_dir, move_file, move_to_trash, planned_equipped_count, reconcile,
    reconcile_over_cap, unmatched,
};
pub use refresh::{differing_bootstrap, refresh_bootstrap_file};
pub use spec::{SpecInfo, discover_specs, load_spec};
pub use themes::{theme, theme_names};
pub use watch::{Watcher, watch};

use crate::profile;
use crate::settings;

/// Why something in the config directory could not be done.
#[derive(Debug)]
pub enum Error {
    /// The system said no. context says what rako was doing.
    Io { context: String, source: std::io::Error },
    /// A subfolder of the config directory is a link that leaves it. rako
    /// follows a linked file when reading, never a linked folder.
    LinkedFolder(String),
    /// rako's own rule said no.
    Refused(String),
}

impl Error {
    pub(crate) fn refused(msg: impl Into<String>) -> Error {
        Error::Refused(msg.into())
    }

    /// Reports whether the reason is that the file or folder is not there.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
    }

    pub fn is_linked_folder(&self) -> bool {
        matches!(self, Error::LinkedFolder(_))
    }

    /// The same error with what rako was doing put in front.
    pub(crate) fn context(self, what: &str) -> Error {
        match self {
            Error::Io { context, source } if context.is_empty() => Error::Io { context: what.to_string(), source },
            Error::Io { context, source } => Error::Io { context: format!("{what}: {context}"), source },
            Error::LinkedFolder(name) => Error::LinkedFolder(name),
            Error::Refused(msg) => Error::Refused(format!("{what}: {msg}")),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { context, source } if context.is_empty() => write!(f, "{source}"),
            Error::Io { context, source } => write!(f, "{context}: {source}"),
            Error::LinkedFolder(name) => write!(
                f,
                "{name} is a link that leaves rako's folder; rako does not read or write through linked subfolders"
            ),
            Error::Refused(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(source: std::io::Error) -> Self {
        Error::Io { context: String::new(), source }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The config directory, opened. Names passed to its methods are relative to
/// that directory.
pub struct Lair {
    dir: PathBuf,
    root: Dir,
}

impl Lair {
    /// Opens dir as rako's config directory. A directory that does not exist
    /// yet is an error (is_not_found): open never creates anything.
    pub fn open(dir: &Path) -> Result<Lair> {
        let root = Dir::open_ambient_dir(dir, ambient_authority())
            .map_err(|e| Error::from(e).context("could not open config dir"))?;
        Ok(Lair { dir: dir.to_path_buf(), root })
    }

    /// open for a first run: it makes dir when it is missing.
    pub fn create(dir: &Path) -> Result<Lair> {
        std::fs::create_dir_all(dir).map_err(|e| Error::from(e).context("could not create config dir"))?;
        Lair::open(dir)
    }

    /// The directory's path, for messages.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Deletes the config folder and everything in it. A folder cannot remove
/// itself through its own handle, so this is the one removal by path. A
/// folder that is a link loses only the link; what it points to stays.
pub fn destroy(dir: &Path) -> Result<()> {
    match Lair::open(dir) {
        Err(e) if e.is_not_found() => {
            return Err(Error::refused(format!("config directory does not exist: {}", dir.display())));
        }
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    if std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Ok(std::fs::remove_file(dir)?);
    }
    Ok(std::fs::remove_dir_all(dir)?)
}

/// Metadata and content of a profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileInfo {
    pub name: String,
    pub path: PathBuf,
    pub profile: profile::File,
    /// What is wrong with a deck that still loads (profile::flaws).
    pub flaws: Vec<profile::Finding>,
}

/// Details about a broken profile file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileParseError {
    pub name: String,
    pub path: PathBuf,
    pub err: String,
}

/// The base config, effective config, and profile data.
#[derive(Debug, Clone, Default)]
pub struct ConfigBundle {
    pub base: settings::Config,
    pub config: settings::Config,
    pub profiles: Vec<ProfileInfo>,
    pub active_index: usize,
    pub config_dir: PathBuf,
    pub locked_name: String,
    pub broken: Vec<ProfileParseError>,
    /// Names the profile that was requested on this load (via the pivot lock,
    /// the session, or config.toml) but no longer exists: deleted or moved to
    /// the inventory. The load fell through to the next source, or to Rescue
    /// Mode; the UI uses it to explain the otherwise-silent switch.
    pub dropped_profile: String,
    /// config is the rescue grid, not profiles[active_index].
    pub rescue: bool,
}

#[cfg(test)]
mod deck_tests;

#[cfg(test)]
pub(crate) mod testdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder of its own for one test, removed when the test ends.
    pub struct TestDir(PathBuf);

    impl TestDir {
        pub fn new() -> TestDir {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "rako-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TestDir(dir.canonicalize().unwrap())
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        /// Writes a file, making its folders.
        pub fn write(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }

        pub fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.0.join(name)).unwrap()
        }

        pub fn mkdir(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A minimal profile that loads.
    pub const DECK: &str = "x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"echo a\"\ncol = \"a\"\nrow = 0\n";
}

#[cfg(test)]
mod tests {
    use super::testdir::TestDir;
    use super::*;

    // open never creates the directory: a CLI command on a machine rako has
    // not run on must leave no trace. create is the first run.
    #[test]
    fn open_needs_the_directory_create_makes_it() {
        let tmp = TestDir::new();
        let dir = tmp.join("rako");
        let err = Lair::open(&dir).err().expect("a missing folder is an error");
        assert!(err.is_not_found(), "{err}");
        assert!(!dir.exists(), "open must not create anything");
        Lair::create(&dir).unwrap();
        assert!(dir.is_dir());
    }

    // destroy removes the folder; a missing one is an error that says so.
    #[test]
    fn destroy_removes_the_folder() {
        let tmp = TestDir::new();
        tmp.write("rako/inventory/a.profile.toml", "x");
        destroy(&tmp.join("rako")).unwrap();
        assert!(!tmp.join("rako").exists());
        let err = destroy(&tmp.join("rako")).unwrap_err();
        assert!(err.to_string().contains("config directory does not exist"), "{err}");
    }

    // A folder that is a link loses the link; what it points to stays.
    #[cfg(unix)]
    #[test]
    fn destroy_linked_folder() {
        let tmp = TestDir::new();
        tmp.write("real/config.toml", "kept");
        std::os::unix::fs::symlink(tmp.join("real"), tmp.join("rako")).unwrap();
        destroy(&tmp.join("rako")).unwrap();
        assert!(std::fs::symlink_metadata(tmp.join("rako")).is_err(), "the link is gone");
        assert_eq!(tmp.read("real/config.toml"), "kept");
    }
}
