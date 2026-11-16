//! What is a link, and to what: asked before rako removes or trashes
//! something, so it can say that only the link goes. Nothing here follows a
//! link or changes a file.

use std::path::{Path, PathBuf};

use super::Lair;

/// The full path that the file called name in config_dir points to when name
/// is itself a link, and None when it is an ordinary file or is not there.
pub fn link_target(config_dir: &Path, name: impl AsRef<Path>) -> Option<PathBuf> {
    let name = name.as_ref();
    let target = Lair::open(config_dir).ok()?.root.read_link_contents(name).ok()?;
    Some(aimed(config_dir.join(name).parent()?, &target))
}

/// The full path config_dir points to when the config folder is itself a
/// link, and None when it is an ordinary folder or is not there.
pub fn dir_link_target(config_dir: &Path) -> Option<PathBuf> {
    // Whether the folder itself is a link cannot be asked through its own handle.
    let target = std::fs::read_link(config_dir).ok()?;
    Some(aimed(config_dir.parent()?, &target))
}

/// How many links are in config_dir, at any depth.
pub fn count_links(config_dir: &Path) -> usize {
    fn walk(root: &cap_std::fs::Dir, n: &mut usize) {
        let Ok(entries) = root.entries() else { return };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                *n += 1;
            } else if kind.is_dir()
                && let Ok(sub) = entry.open_dir()
            {
                walk(&sub, n);
            }
        }
    }
    let mut n = 0;
    if let Ok(l) = Lair::open(config_dir) {
        walk(&l.root, &mut n);
    }
    n
}

/// Where a link standing in dir points, as a full path.
fn aimed(dir: &Path, target: &Path) -> PathBuf {
    let joined = if target.is_absolute() { target.to_path_buf() } else { dir.join(target) };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::super::testdir::TestDir;
    use super::*;

    #[test]
    fn link_targets() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("rako/plain.profile.toml", "x");
        tmp.mkdir("rako/inventory");
        symlink("../dotfiles/rel.profile.toml", cfg.join("rel.profile.toml")).unwrap();
        symlink("/abs/dir/abs.profile.toml", cfg.join("abs.profile.toml")).unwrap();
        symlink("../../dotfiles/inv.profile.toml", cfg.join("inventory/inv.profile.toml")).unwrap();

        assert_eq!(link_target(&cfg, "rel.profile.toml"), Some(tmp.join("dotfiles/rel.profile.toml")));
        assert_eq!(link_target(&cfg, "abs.profile.toml"), Some("/abs/dir/abs.profile.toml".into()));
        assert_eq!(link_target(&cfg, "inventory/inv.profile.toml"), Some(tmp.join("dotfiles/inv.profile.toml")));
        assert_eq!(link_target(&cfg, "plain.profile.toml"), None);
        assert_eq!(link_target(&cfg, "missing.profile.toml"), None);
        assert_eq!(count_links(&cfg), 3);

        assert_eq!(dir_link_target(&cfg), None);
        symlink(&cfg, tmp.join("linked")).unwrap();
        assert_eq!(dir_link_target(&tmp.join("linked")), Some(cfg.clone()));
        assert_eq!(dir_link_target(&tmp.join("missing")), None);
    }
}
