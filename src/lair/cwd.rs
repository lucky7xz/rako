//! The one file --cwd-file may write: a cwd.* file directly in rako's folder.

use std::path::{Path, PathBuf};

use super::{Error, Lair, Result};
use crate::localpath;
use crate::text::quote;

/// Starts every name --cwd-file may write: it keeps the flag off the config,
/// the decks and the logs that live in the same folder.
const CWD_PREFIX: &str = "cwd.";

/// Turns the --cwd-file value into the name of a file directly in the config
/// directory whose name starts with "cwd.". An absolute path must point
/// there; a relative one is read as a name in the config directory, not in
/// the folder rako starts or ends in. Anything else is refused.
pub fn cwd_name(config_dir: &Path, arg: &str) -> Result<String> {
    let mut name: PathBuf = localpath::clean(Path::new(arg));
    if name.is_absolute() {
        match name.strip_prefix(localpath::clean(config_dir)) {
            Ok(rel) => name = rel.to_path_buf(),
            Err(_) => return Err(cwd_refused(config_dir, arg)),
        }
    }
    match name.to_str() {
        Some(name) if valid_cwd_name(name) => Ok(name.to_string()),
        _ => Err(cwd_refused(config_dir, arg)),
    }
}

/// Puts dir in name, a name cwd_name returned, through the config directory's
/// root: a name leaving it is refused, and a link there becomes a plain file
/// without the place it pointed at being touched.
pub fn write_cwd(config_dir: &Path, name: &str, dir: &str) -> Result<()> {
    if !valid_cwd_name(name) {
        return Err(cwd_refused(config_dir, name));
    }
    Lair::open(config_dir)?.replace_from(name, &mut dir.as_bytes(), 0o600)
}

/// One file directly in the config directory, named "cwd." and something more.
fn valid_cwd_name(name: &str) -> bool {
    name.len() > CWD_PREFIX.len() && name.starts_with(CWD_PREFIX) && !name.contains(['/', '\\'])
}

fn cwd_refused(config_dir: &Path, arg: &str) -> Error {
    Error::refused(format!(
        "--cwd-file must name a file called cwd.* directly in rako's folder ({}), got {}",
        config_dir.display(),
        quote(arg)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::TestDir;

    fn s(p: PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    // --cwd-file writes only a cwd.* file directly in rako's folder; a
    // relative name means that folder, never the one rako starts or ends in.
    #[test]
    fn cwd_name_rule() {
        let (dir, other) = (TestDir::new(), TestDir::new());
        for (name, arg, want) in [
            ("absolute, inside", s(dir.join("cwd.ab12")), "cwd.ab12"),
            ("relative name", "cwd.ab12".into(), "cwd.ab12"),
            ("relative with ./", "./cwd.ab12".into(), "cwd.ab12"),
            ("outside", s(other.join("cwd.ab12")), ""),
            ("climbs out", "../cwd.ab12".into(), ""),
            ("climbs out after a folder", "a/../../cwd.ab12".into(), ""),
            ("absolute, climbs out", s(dir.join("../cwd.ab12")), ""),
            ("in a subfolder", s(dir.join("inventory/cwd.ab12")), ""),
            ("the settings", s(dir.join("config.toml")), ""),
            ("a deck", "core.profile.toml".into(), ""),
            ("a log", "rako.log".into(), ""),
            ("the folder itself", s(dir.path().to_path_buf()), ""),
            ("prefix only", "cwd.".into(), ""),
            ("no dot", "cwdab12".into(), ""),
        ] {
            match (cwd_name(dir.path(), &arg), want) {
                (Ok(got), "") => panic!("{name}: cwd_name({arg:?}) = {got:?}, want refused"),
                (Ok(got), want) => assert_eq!(got, want, "{name}"),
                (Err(e), "") => assert!(e.to_string().starts_with("--cwd-file must name a file called cwd.*"), "{name}: {e}"),
                (Err(e), want) => panic!("{name}: cwd_name({arg:?}) refused: {e}; want {want:?}"),
            }
        }
    }

    // The wrapper makes the file first (mktemp); rako replaces what is there,
    // private to the user.
    #[test]
    fn write_cwd_replaces_the_file() {
        let dir = TestDir::new();
        dir.write("cwd.ab12", "");
        write_cwd(dir.path(), "cwd.ab12", "/home/you/work").unwrap();
        assert_eq!(dir.read("cwd.ab12"), "/home/you/work");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("cwd.ab12")).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    // A cwd.* link leading out becomes a plain file; what it pointed at stays.
    #[cfg(unix)]
    #[test]
    fn write_cwd_does_not_follow_a_link_out() {
        let (dir, out) = (TestDir::new(), TestDir::new());
        let outside = out.write("target", "keep me");
        std::os::unix::fs::symlink(&outside, dir.join("cwd.ab12")).unwrap();
        write_cwd(dir.path(), "cwd.ab12", "/home/you/work").unwrap();
        assert_eq!(out.read("target"), "keep me", "the link's target changed");
        assert!(std::fs::symlink_metadata(dir.join("cwd.ab12")).unwrap().is_file(), "cwd.ab12 is not a plain file");
    }

    // write_cwd checks the name again: nothing but a cwd.* name in the folder.
    #[test]
    fn write_cwd_refuses_other_names() {
        let dir = TestDir::new();
        dir.write("config.toml", "x = 3\n");
        for name in ["config.toml", "../cwd.ab12", "inventory/cwd.ab12"] {
            assert!(write_cwd(dir.path(), name, "/tmp").is_err(), "write_cwd({name:?}) wrote");
        }
        assert_eq!(dir.read("config.toml"), "x = 3\n");
    }
}
