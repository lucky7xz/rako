//! Fetches profiles from elsewhere (a Git repository, a file over HTTP, a
//! folder on disk) and inspects what arrived: it verifies pins, finds the
//! files, validates them and plans their assets. It never writes into rako's
//! config folder and never talks to the user; installing and asking are its
//! caller's jobs.

mod assets;
mod fetch;
mod quarantine;
mod validate;

use std::path::{Path, PathBuf};

pub use assets::{
    ASSET_MAX_FILE_BYTES, ASSET_MAX_FILE_COUNT, ASSET_MAX_TOTAL_BYTES, AssetPlan, AssetSink, Copied, copy_assets,
    is_path_within_base, plan_assets, profile_assets,
};
pub use fetch::{
    GitCloner, HttpDownloader, check_git_address, extract_filename_from_url, git_checkout, git_head, is_git_url,
    is_ssh_url, missing_ssh_keys, unencrypted,
};
pub use quarantine::{File, Kind, Quarantine, classify, read};
pub use validate::{
    PROFILE_MAX_SIZE, PROFILE_WARN_SIZE, is_hex_string, sha256_hex, validate_filename, validate_profile, validate_spec,
    verify_sha256,
};

/// Lists the .profile.toml and .spec.toml files at the top level of root, by
/// name; subfolders are not searched.
pub fn find_files(root: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let (mut profiles, mut specs) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        // Regular files only: a symlink could point outside the repo or at a device.
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".profile.toml") {
            profiles.push(entry.path());
        } else if name.ends_with(".spec.toml") {
            specs.push(entry.path());
        }
    }
    profiles.sort();
    specs.sort();
    Ok((profiles, specs))
}

#[cfg(test)]
pub(crate) mod testdir {
    pub use crate::lair::testdir::{DECK, TestDir};
}

#[cfg(test)]
mod tests {
    use super::testdir::TestDir;
    use super::*;

    #[test]
    fn find_files_lists_the_top_level_only() {
        let tmp = TestDir::new();
        tmp.write("b.profile.toml", "");
        tmp.write("a.profile.toml", "");
        tmp.write("dev.spec.toml", "");
        tmp.write("README.md", "");
        tmp.write("sub/deep.profile.toml", "");
        tmp.mkdir("folder.profile.toml");
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", tmp.join("link.profile.toml")).unwrap();
        let (profiles, specs) = find_files(tmp.path()).unwrap();
        assert_eq!(profiles, [tmp.join("a.profile.toml"), tmp.join("b.profile.toml")]);
        assert_eq!(specs, [tmp.join("dev.spec.toml")]);
        assert!(find_files(&tmp.join("missing")).is_err());
    }
}
