//! The rule for a path that arrived from elsewhere and must stay beneath the
//! folder it is joined to. Names only: nothing here looks at a disk.

use std::path::{Component, Path, PathBuf};

/// Reports whether rel names something beneath the folder it is joined to:
/// not empty, not absolute, and never stepping above its start.
pub fn is_local(rel: &Path) -> bool {
    let mut depth = 0usize;
    for c in rel.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return false,
            },
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    !rel.as_os_str().is_empty()
}

/// rel with its "." and "name/.." steps worked out; "." when nothing is left.
pub fn clean(rel: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in rel.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some_and(|n| n != "..") => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    if out.as_os_str().is_empty() { PathBuf::from(".") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_local_rule() {
        for ok in ["a", "a/b", "./a", "a/../b", "a/b/..", "a/.."] {
            assert!(is_local(Path::new(ok)), "{ok}");
        }
        for bad in ["", "..", "../a", "a/../../b", "/abs", "a/../.."] {
            assert!(!is_local(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn clean_rule() {
        for (input, want) in [("a/./b/../c", "a/c"), ("./a", "a"), ("a/..", "."), ("../a", "../a"), ("a//b/", "a/b")] {
            assert_eq!(clean(Path::new(input)), Path::new(want), "{input}");
        }
    }
}
