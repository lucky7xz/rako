//! Profile/spec file naming convention and parse-free listing.
//! Mirrors drako's internal/profiles package.

pub const PROFILE_SUFFIX: &str = ".profile.toml";
pub const SPEC_SUFFIX: &str = ".spec.toml";

/// Lowercase a profile reference and strip the known file suffixes, so
/// "Git", "git.profile.toml" and "git.profile" all address the same profile.
pub fn normalize_name(name: &str) -> String {
    let mut n = name.to_lowercase().trim().to_string();
    for suffix in [".profile.toml", ".toml", ".profile"] {
        if let Some(stripped) = n.strip_suffix(suffix) {
            n = stripped.to_string();
        }
    }
    n
}

/// One matching file found on disk. No parsing is done, so invalid profiles
/// are still listed.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub file: String, // on-disk filename, e.g. "git.profile.toml"
    pub name: String, // display name, suffix trimmed, e.g. "git"
    pub norm: String, // normalized name for matching
}

/// One of rako's profile-file locations under the config dir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Equipped,  // config dir root: profiles the TUI loads
    Inventory, // .../inventory: stashed profiles
    Trash,     // .../trash: purged profiles
}

impl Location {
    pub fn dir(&self, config_dir: &Path) -> PathBuf {
        match self {
            Location::Equipped => config_dir.to_path_buf(),
            Location::Inventory => crate::paths::inventory_dir(config_dir),
            Location::Trash => crate::paths::trash_dir(config_dir),
        }
    }
}

/// Every *.profile.toml file in dir, sorted by name. A missing dir is empty.
pub fn list(dir: &Path) -> Result<Vec<Entry>, String> {
    list_suffix(dir, PROFILE_SUFFIX, normalize_name)
}

/// Every *.spec.toml file in dir, sorted by name (norm == name for specs).
pub fn list_specs(dir: &Path) -> Result<Vec<Entry>, String> {
    list_suffix(dir, SPEC_SUFFIX, |s| s.to_string())
}

/// The shared scan: keep non-dir files ending in suffix, trim the suffix for
/// the name, derive norm, sort by name.
fn list_suffix(dir: &Path, suffix: &str, norm: fn(&str) -> String) -> Result<Vec<Entry>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = Vec::new();
    for de in entries.flatten() {
        let Ok(file) = de.file_name().into_string() else { continue };
        if de.path().is_dir() || !file.ends_with(suffix) {
            continue;
        }
        let name = file.trim_end_matches(suffix).to_string();
        out.push(Entry { file, norm: norm(&name), name });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Relocate `file` (a bare filename) from one location to another.
pub fn move_profile(config_dir: &Path, file: &str, from: Location, to: Location) -> Result<(), String> {
    let src = from.dir(config_dir).join(file);
    let dst_dir = to.dir(config_dir);
    let dst = dst_dir.join(file);
    if dst.exists() {
        return Err(format!("destination already exists: {}", dst.display()));
    }
    std::fs::create_dir_all(&dst_dir).map_err(|e| e.to_string())?;
    std::fs::rename(&src, &dst).map_err(|e| e.to_string())
}

/// Move `file` from the equipped (config) dir into trash/, timestamping the
/// destination so it never overwrites an earlier trashed file. `file` must
/// resolve inside config_dir (no path traversal).
pub fn move_to_trash(config_dir: &Path, file: &str) -> Result<(), String> {
    let src = config_dir.join(file);
    // Reject anything that escapes the config dir once normalized.
    let normalized: PathBuf = src.components().fold(PathBuf::new(), |mut acc, c| {
        match c {
            std::path::Component::ParentDir => {
                acc.pop();
            }
            other => acc.push(other),
        }
        acc
    });
    if !normalized.starts_with(config_dir) || normalized == *config_dir {
        return Err(format!("path traversal detected: {file}"));
    }
    if !src.exists() {
        return Err(format!("no such file: {}", src.display()));
    }

    let trash_dir = Location::Trash.dir(config_dir);
    std::fs::create_dir_all(&trash_dir).map_err(|e| e.to_string())?;
    let base = src.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let stamp = trash_stamp();
    std::fs::rename(&src, trash_dir.join(format!("{base}.{stamp}"))).map_err(|e| e.to_string())
}

/// "YYYYMMDD-HHMMSS" for trash filenames.
fn trash_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    crate::core::history::format_epoch(secs)
        .replace(['-', ':'], "")
        .replace(' ', "-")
}

/// What reconcile changed, by display name (suffix trimmed).
#[derive(Debug, Default, PartialEq)]
pub struct ReconcileResult {
    pub equipped: Vec<String>,
    pub stashed: Vec<String>,
}

/// One planned file relocation.
#[derive(Debug, PartialEq)]
pub struct Move {
    pub file: String,
    pub from: Location,
    pub to: Location,
}

/// The moves needed so that exactly the desired profiles are equipped.
/// Pure — no I/O.
pub fn plan_reconcile(equipped: &[String], inventory: &[String], desired: &[String]) -> Vec<Move> {
    let want: Vec<String> = desired.iter().map(|d| normalize_name(d)).collect();
    let wanted = |file: &str| want.contains(&normalize_name(file));

    let mut moves = Vec::new();
    for file in inventory {
        if wanted(file) {
            moves.push(Move { file: file.clone(), from: Location::Inventory, to: Location::Equipped });
        }
    }
    for file in equipped {
        if !wanted(file) {
            moves.push(Move { file: file.clone(), from: Location::Equipped, to: Location::Inventory });
        }
    }
    moves
}

/// Arrange profile files under config_dir so that exactly the desired
/// profiles are equipped.
pub fn reconcile(config_dir: &Path, desired: &[String]) -> Result<ReconcileResult, String> {
    let equipped = list(config_dir)?;
    let inventory = list(&Location::Inventory.dir(config_dir))?;
    let files = |es: &[Entry]| es.iter().map(|e| e.file.clone()).collect::<Vec<_>>();

    let mut res = ReconcileResult::default();
    for m in plan_reconcile(&files(&equipped), &files(&inventory), desired) {
        move_profile(config_dir, &m.file, m.from, m.to)?;
        let name = m.file.trim_end_matches(PROFILE_SUFFIX).to_string();
        if m.to == Location::Equipped {
            res.equipped.push(name);
        } else {
            res.stashed.push(name);
        }
    }
    Ok(res)
}

use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rako-profiles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn list_profiles_and_specs() {
        let dir = tempdir("list");
        std::fs::write(dir.join("b.profile.toml"), "x").unwrap();
        std::fs::write(dir.join("A.profile.toml"), "x").unwrap();
        std::fs::write(dir.join("skip.toml"), "x").unwrap();
        std::fs::create_dir(dir.join("sub.profile.toml")).unwrap(); // dirs skipped
        let entries = list(&dir).unwrap();
        assert_eq!(
            entries,
            vec![
                Entry { file: "A.profile.toml".into(), name: "A".into(), norm: "a".into() },
                Entry { file: "b.profile.toml".into(), name: "b".into(), norm: "b".into() },
            ]
        );
        assert!(list(&dir.join("missing")).unwrap().is_empty());

        std::fs::write(dir.join("work.spec.toml"), "x").unwrap();
        let specs = list_specs(&dir).unwrap();
        assert_eq!(specs, vec![Entry { file: "work.spec.toml".into(), name: "work".into(), norm: "work".into() }]);
    }

    #[test]
    fn move_between_locations_refuses_overwrite() {
        let dir = tempdir("move");
        std::fs::write(dir.join("p.profile.toml"), "content").unwrap();
        move_profile(&dir, "p.profile.toml", Location::Equipped, Location::Inventory).unwrap();
        assert!(dir.join("inventory/p.profile.toml").exists());
        assert!(!dir.join("p.profile.toml").exists());

        std::fs::write(dir.join("p.profile.toml"), "other").unwrap();
        let err = move_profile(&dir, "p.profile.toml", Location::Equipped, Location::Inventory).unwrap_err();
        assert!(err.contains("destination already exists"), "{err}");
    }

    #[test]
    fn trash_timestamps_and_blocks_traversal() {
        let dir = tempdir("trash");
        std::fs::write(dir.join("p.profile.toml"), "x").unwrap();
        move_to_trash(&dir, "p.profile.toml").unwrap();
        let trashed: Vec<_> = std::fs::read_dir(dir.join("trash")).unwrap().flatten().collect();
        assert_eq!(trashed.len(), 1);
        let name = trashed[0].file_name().into_string().unwrap();
        assert!(name.starts_with("p.profile.toml."), "{name}");

        let err = move_to_trash(&dir, "../escape.toml").unwrap_err();
        assert!(err.contains("path traversal"), "{err}");
    }

    #[test]
    fn reconcile_plan_equips_and_stashes() {
        let equipped = vec!["keep.profile.toml".to_string(), "out.profile.toml".to_string()];
        let inventory = vec!["in.profile.toml".to_string(), "stay.profile.toml".to_string()];
        let desired = vec!["keep".to_string(), "IN".to_string()];
        let moves = plan_reconcile(&equipped, &inventory, &desired);
        assert_eq!(
            moves,
            vec![
                Move { file: "in.profile.toml".into(), from: Location::Inventory, to: Location::Equipped },
                Move { file: "out.profile.toml".into(), from: Location::Equipped, to: Location::Inventory },
            ]
        );
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn normalize_strips_suffixes_and_case() {
        assert_eq!(normalize_name("Git"), "git");
        assert_eq!(normalize_name("git.profile.toml"), "git");
        assert_eq!(normalize_name("git.toml"), "git");
        assert_eq!(normalize_name("git.profile"), "git");
        assert_eq!(normalize_name("  Core.Profile.TOML  "), "core");
        assert_eq!(normalize_name("plain"), "plain");
    }
}
