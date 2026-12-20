//! Listing and moving profile files. It deliberately does no TOML parsing:
//! the file-moving commands (stash, apply, strip, purge) must see every
//! matching file, including profiles that fail to parse. The one exception is
//! a file whose name rako refuses (check_file_name): it is left out
//! everywhere, and rako check names it.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use super::files::shown;
use super::paths::{CONFIG_FILE_NAME, INVENTORY_DIR_NAME, TRASH_DIR_NAME};
use super::{Error, Lair, Result};
use crate::equip::{self, Entry, Location, Outcome, PROFILE_SUFFIX, normalize_name};
use crate::glyph;
use crate::text::quote;

/// Where loc's profiles sit, as a name inside the config directory.
fn folder(loc: Location) -> &'static str {
    match loc {
        Location::Inventory => INVENTORY_DIR_NAME,
        Location::Trash => TRASH_DIR_NAME,
        Location::Equipped => ".",
    }
}

/// The name of file in loc's folder, inside the config directory.
fn at(loc: Location, file: &str) -> PathBuf {
    match loc {
        Location::Equipped => PathBuf::from(file),
        _ => Path::new(folder(loc)).join(file),
    }
}

/// The on-disk directory for loc under config_dir, for messages and paths
/// shown to the user.
pub fn location_dir(config_dir: &Path, loc: Location) -> PathBuf {
    shown(config_dir, folder(loc))
}

/// Returns every *.profile.toml file at loc, sorted by name. A location that
/// does not exist yet yields nothing; any other read error is returned.
pub fn list(config_dir: &Path, loc: Location) -> Result<Vec<Entry>> {
    match Lair::open(config_dir) {
        Ok(l) => l.list(folder(loc), PROFILE_SUFFIX, normalize_name),
        Err(e) if e.is_not_found() => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

impl Lair {
    /// The shared scan: read the folder called name, keep non-dir files
    /// ending in suffix, trim the suffix for the entry's name, derive norm,
    /// sort by name.
    pub(super) fn list(&self, name: &str, suffix: &str, norm: impl Fn(&str) -> String) -> Result<Vec<Entry>> {
        let dir_entries = match self.entries(name) {
            Ok(entries) => entries,
            Err(e) if e.is_not_found() => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut entries = Vec::new();
        for (file, is_dir) in dir_entries {
            let Some(base) = file.strip_suffix(suffix).filter(|_| !is_dir) else {
                continue;
            };
            if let Err(e) = check_file_name(&file) {
                log::warn!("left out {}: {e}", quote(&file));
                continue;
            }
            entries.push(Entry { name: base.to_string(), norm: norm(base), file: file.clone() });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }
}

/// Says why rako refuses the file called name: a deck's name is drawn on
/// screen and typed by you (rako run work:B2, RAKO_PROFILE), so it must be
/// exactly what rako draws (glyph::check_name). When only invisible
/// characters are in the way, it names the file to rename it to.
pub fn check_file_name(name: &str) -> std::result::Result<(), String> {
    match glyph::check_name(name) {
        Ok(()) => Ok(()),
        Err(e) if glyph::check(name).is_ok() => {
            Err(format!("file name {e}. Rename it to {}", quote(&glyph::clean(name))))
        }
        Err(e) => Err(format!("file name {e}")),
    }
}

/// Relocates file (a bare filename) from one location to another under
/// config_dir.
pub fn move_file(config_dir: &Path, file: &str, from: Location, to: Location) -> Result<()> {
    Lair::open(config_dir)?.move_file(file, from, to)
}

impl Lair {
    fn move_file(&self, file: &str, from: Location, to: Location) -> Result<()> {
        let (src, dst) = (at(from, file), at(to, file));
        if self.occupied(&dst) {
            return Err(Error::refused(format!("destination already exists: {}", self.dir.join(&dst).display())));
        }
        self.mkdir_all(folder(to))?;
        // A relative link (stow makes these) resolves from its own folder, so re-aim it.
        if let Ok(target) = self.root.read_link(&src) {
            let aimed = relative(Path::new(folder(to)), &Path::new(folder(from)).join(target));
            self.root.symlink(&aimed, &dst).map_err(|e| self.explain(&dst, e))?;
            return self.root.remove_file(&src).map_err(|e| self.explain(&src, e));
        }
        self.root.rename(&src, &self.root, &dst).map_err(|e| self.explain(&src, e))
    }
}

/// The path that leads from the folder base to target, both written relative
/// to one place; ".." steps are worked out from the names alone.
fn relative(base: &Path, target: &Path) -> PathBuf {
    fn clean(p: &Path) -> Vec<Component<'_>> {
        let mut out: Vec<Component> = Vec::new();
        for c in p.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir if matches!(out.last(), Some(Component::Normal(_))) => {
                    out.pop();
                }
                c => out.push(c),
            }
        }
        out
    }
    let (base, target) = (clean(base), clean(target));
    let shared = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in shared..base.len() {
        out.push("..");
    }
    for c in &target[shared..] {
        out.push(c);
    }
    out
}

/// Moves file (a path inside config_dir, e.g. "inventory/git.profile.toml")
/// into the trash folder, under a timestamped name so nothing already there
/// is ever overwritten.
pub fn move_to_trash(config_dir: &Path, file: impl AsRef<Path>) -> Result<()> {
    let file = file.as_ref();
    // Said in rako's own words before the directory refuses it in the system's.
    if file.is_absolute() || file.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(Error::refused(format!("path traversal detected: {}", file.display())));
    }
    Lair::open(config_dir)?.move_to_trash(file)
}

impl Lair {
    pub(super) fn move_to_trash(&self, src: &Path) -> Result<()> {
        self.stat(src)?;
        self.mkdir_all(TRASH_DIR_NAME)?;
        let base = format!(
            "{}.{}",
            src.file_name().unwrap_or_default().to_string_lossy(),
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let mut dst = Path::new(TRASH_DIR_NAME).join(&base);
        let mut n = 2;
        while self.occupied(&dst) {
            dst = Path::new(TRASH_DIR_NAME).join(format!("{base}-{n}"));
            n += 1;
        }
        self.root.rename(src, &self.root, &dst).map_err(|e| self.explain(src, e))
    }
}

/// Arranges profile files under config_dir so that exactly the desired
/// profiles are equipped: it equips desired profiles from the inventory and
/// stashes equipped profiles not in desired. The result may not exceed
/// equip::MAX_EQUIPPED; see reconcile_over_cap.
pub fn reconcile(config_dir: &Path, desired: &[String]) -> (Outcome, Result<()>) {
    reconcile_with(config_dir, desired, true)
}

/// reconcile without the equip::MAX_EQUIPPED ceiling, for callers that have
/// taken explicit consent from the user: today only the spec CLI's confirmed
/// path. Prefer reconcile everywhere else.
pub fn reconcile_over_cap(config_dir: &Path, desired: &[String]) -> (Outcome, Result<()>) {
    reconcile_with(config_dir, desired, false)
}

/// Reports how many profiles would be equipped after reconciling config_dir
/// to desired. Read-only: it lists both locations and plans the moves, but
/// performs none of them, so callers can warn about an outcome before
/// committing to it.
pub fn planned_equipped_count(config_dir: &Path, desired: &[String]) -> Result<usize> {
    let (equipped, inventory) = list_both_locations(config_dir)?;
    let moves = equip::plan_reconcile(&equip::files(&equipped), &equip::files(&inventory), desired);
    Ok(equip::final_count(equipped.len(), &moves))
}

/// Returns the names in desired that match no profile file in either location.
pub fn unmatched(config_dir: &Path, desired: &[String]) -> Result<Vec<String>> {
    let (equipped, inventory) = list_both_locations(config_dir)?;
    let have: HashSet<&str> = equipped.iter().chain(&inventory).map(|e| e.norm.as_str()).collect();
    Ok(desired.iter().filter(|d| !have.contains(normalize_name(d).as_str())).cloned().collect())
}

fn list_both_locations(config_dir: &Path) -> Result<(Vec<Entry>, Vec<Entry>)> {
    Ok((list(config_dir, Location::Equipped)?, list(config_dir, Location::Inventory)?))
}

/// The outcome names what did move, also when a later move failed.
fn reconcile_with(config_dir: &Path, desired: &[String], enforce_cap: bool) -> (Outcome, Result<()>) {
    let mut res = Outcome::default();
    let (equipped, inventory) = match list_both_locations(config_dir) {
        Ok(both) => both,
        Err(e) => return (res, Err(e)),
    };
    let moves = equip::plan_reconcile(&equip::files(&equipped), &equip::files(&inventory), desired);
    if enforce_cap && let Err(e) = equip::check_cap(equipped.len(), &moves) {
        return (res, Err(Error::Refused(e)));
    }
    for m in moves {
        if let Err(e) = move_file(config_dir, &m.file, m.from, m.to) {
            return (res, Err(e));
        }
        let name = m.file.strip_suffix(PROFILE_SUFFIX).unwrap_or(&m.file).to_string();
        if m.to == Location::Equipped { res.equipped.push(name) } else { res.stashed.push(name) }
    }
    (res, Ok(()))
}

/// Names, relative to config_dir, every file rako check lints there when
/// given no paths: config.toml when present, and each *.profile.toml equipped
/// or in the inventory. Names rako refuses are included, so check can say why.
pub fn deck_files(config_dir: &Path) -> Result<Vec<PathBuf>> {
    let l = match Lair::open(config_dir) {
        Ok(l) => l,
        Err(e) if e.is_not_found() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    if l.stat(CONFIG_FILE_NAME).is_ok() {
        names.push(PathBuf::from(CONFIG_FILE_NAME));
    }
    for loc in [Location::Equipped, Location::Inventory] {
        let entries = match l.entries(folder(loc)) {
            Ok(entries) => entries,
            Err(e) if e.is_not_found() => continue,
            Err(e) => return Err(e),
        };
        names.extend(
            entries.into_iter().filter(|(file, is_dir)| !is_dir && file.ends_with(PROFILE_SUFFIX)).map(|(file, _)| at(loc, &file)),
        );
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::super::testdir::{DECK, TestDir};
    use super::*;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn list_filters_sorts_and_fills() {
        let tmp = TestDir::new();
        tmp.write("Zeta.profile.toml", "not even toml [");
        tmp.write("alpha.profile.toml", DECK);
        tmp.write("config.toml", "");
        tmp.mkdir("dir.profile.toml");
        tmp.write("inventory/git.profile.toml", DECK);
        let equipped = list(tmp.path(), Location::Equipped).unwrap();
        assert_eq!(names(&equipped), ["Zeta", "alpha"], "broken profiles are still listed");
        assert_eq!((equipped[0].file.as_str(), equipped[0].norm.as_str()), ("Zeta.profile.toml", "zeta"));
        assert_eq!(names(&list(tmp.path(), Location::Inventory).unwrap()), ["git"]);
        // A location that does not exist yet is empty, not an error.
        assert!(list(tmp.path(), Location::Trash).unwrap().is_empty());
        assert!(list(&tmp.join("missing"), Location::Equipped).unwrap().is_empty());
    }

    #[test]
    fn move_between_locations() {
        let tmp = TestDir::new();
        tmp.write("inventory/git.profile.toml", DECK);
        move_file(tmp.path(), "git.profile.toml", Location::Inventory, Location::Equipped).unwrap();
        assert!(tmp.join("git.profile.toml").exists() && !tmp.join("inventory/git.profile.toml").exists());
        // The destination folder is made when it is missing.
        move_file(tmp.path(), "git.profile.toml", Location::Equipped, Location::Trash).unwrap();
        assert!(tmp.join("trash/git.profile.toml").exists());
    }

    #[test]
    fn move_refuses_to_overwrite() {
        let tmp = TestDir::new();
        tmp.write("git.profile.toml", "equipped");
        tmp.write("inventory/git.profile.toml", "stashed");
        let err = move_file(tmp.path(), "git.profile.toml", Location::Inventory, Location::Equipped).unwrap_err();
        assert!(err.to_string().contains("destination already exists"), "{err}");
        assert_eq!(tmp.read("git.profile.toml"), "equipped");
        assert_eq!(tmp.read("inventory/git.profile.toml"), "stashed");
    }

    #[cfg(unix)]
    #[test]
    fn move_keeps_a_relative_links_target_and_never_replaces_a_broken_link() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("dotfiles/git.profile.toml", DECK);
        symlink("../dotfiles/git.profile.toml", cfg.join("git.profile.toml")).unwrap();

        move_file(&cfg, "git.profile.toml", Location::Equipped, Location::Inventory).unwrap();
        let link = cfg.join("inventory/git.profile.toml");
        assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("../../dotfiles/git.profile.toml"));
        assert_eq!(std::fs::read_to_string(&link).unwrap(), DECK, "the link still reaches its file");
        move_file(&cfg, "git.profile.toml", Location::Inventory, Location::Equipped).unwrap();
        assert_eq!(std::fs::read_link(cfg.join("git.profile.toml")).unwrap(), Path::new("../dotfiles/git.profile.toml"));

        // A broken link at the destination is something: it is not replaced.
        symlink("nowhere", cfg.join("inventory/git.profile.toml")).unwrap();
        assert!(move_file(&cfg, "git.profile.toml", Location::Equipped, Location::Inventory).is_err());
    }

    #[test]
    fn relative_paths() {
        for (base, target, want) in [
            (".", "../dotfiles/x", "../dotfiles/x"),
            ("inventory", "../dotfiles/x", "../../dotfiles/x"),
            (".", "inventory/../../dotfiles/x", "../dotfiles/x"),
            ("trash", "inventory/x", "../inventory/x"),
            ("inventory", "inventory/x", "x"),
        ] {
            assert_eq!(relative(Path::new(base), Path::new(target)), Path::new(want), "{base} -> {target}");
        }
    }

    // Stashing and trashing write into a subfolder. When that subfolder is a
    // link leaving the directory, nothing moves and the error names it.
    #[cfg(unix)]
    #[test]
    fn moves_refuse_a_linked_subfolder() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("rako/git.profile.toml", DECK);
        symlink(tmp.mkdir("out-inv"), cfg.join("inventory")).unwrap();
        symlink(tmp.mkdir("out-trash"), cfg.join("trash")).unwrap();

        let err = move_file(&cfg, "git.profile.toml", Location::Equipped, Location::Inventory).unwrap_err();
        assert!(err.is_linked_folder() && err.to_string().starts_with("inventory is a link"), "{err}");
        let err = move_to_trash(&cfg, "git.profile.toml").unwrap_err();
        assert!(err.is_linked_folder() && err.to_string().starts_with("trash is a link"), "{err}");
        assert!(cfg.join("git.profile.toml").exists());
        assert_eq!(std::fs::read_dir(tmp.join("out-inv")).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(tmp.join("out-trash")).unwrap().count(), 0);
    }

    #[test]
    fn move_to_trash_timestamps_and_never_overwrites() {
        let tmp = TestDir::new();
        tmp.write("git.profile.toml", "equipped");
        tmp.write("inventory/git.profile.toml", "stashed");
        // Two decks with the same file name trashed within the same second
        // must both survive in trash/.
        move_to_trash(tmp.path(), "git.profile.toml").unwrap();
        move_to_trash(tmp.path(), "inventory/git.profile.toml").unwrap();
        let mut trashed: Vec<String> = std::fs::read_dir(tmp.join("trash"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        trashed.sort();
        assert_eq!(trashed.len(), 2, "{trashed:?}");
        assert!(trashed.iter().all(|n| n.starts_with("git.profile.toml.2")), "{trashed:?}");
        assert!(!tmp.join("git.profile.toml").exists() && !tmp.join("inventory/git.profile.toml").exists());
        assert!(move_to_trash(tmp.path(), "gone.profile.toml").unwrap_err().is_not_found());
    }

    #[test]
    fn move_to_trash_rejects_traversal() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("secret.toml", "x");
        for bad in ["../secret.toml", "inventory/../../secret.toml", "/etc/passwd"] {
            let err = move_to_trash(&cfg, bad).unwrap_err();
            assert!(err.to_string().contains("path traversal detected"), "{bad}: {err}");
        }
        assert!(tmp.join("secret.toml").exists());
    }

    fn equip_dir(n_equipped: usize, n_stashed: usize) -> TestDir {
        let tmp = TestDir::new();
        for i in 0..n_equipped {
            tmp.write(&format!("eq{i}.profile.toml"), DECK);
        }
        for i in 0..n_stashed {
            tmp.write(&format!("inventory/inv{i}.profile.toml"), DECK);
        }
        tmp
    }

    #[test]
    fn reconcile_applies_moves_on_disk() {
        let tmp = equip_dir(2, 2);
        let (res, result) = reconcile(tmp.path(), &strings(&["eq0", "inv1"]));
        result.unwrap();
        assert_eq!((res.equipped, res.stashed), (strings(&["inv1"]), strings(&["eq1"])));
        assert_eq!(names(&list(tmp.path(), Location::Equipped).unwrap()), ["eq0", "inv1"]);
        assert_eq!(names(&list(tmp.path(), Location::Inventory).unwrap()), ["eq1", "inv0"]);
    }

    #[test]
    fn reconcile_over_the_cap_moves_nothing_unless_confirmed() {
        let tmp = equip_dir(3, 9);
        let desired: Vec<String> = (0..3).map(|i| format!("eq{i}")).chain((0..9).map(|i| format!("inv{i}"))).collect();
        assert_eq!(planned_equipped_count(tmp.path(), &desired).unwrap(), 12);
        let (res, result) = reconcile(tmp.path(), &desired);
        assert!(result.unwrap_err().to_string().contains("at most 9 profiles equipped (got 12)"));
        assert_eq!(res, Outcome::default());
        assert_eq!(list(tmp.path(), Location::Equipped).unwrap().len(), 3);

        // The spec CLI equips over the cap once the user has confirmed it.
        let (res, result) = reconcile_over_cap(tmp.path(), &desired);
        result.unwrap();
        assert_eq!(res.equipped.len(), 9);
        assert_eq!(list(tmp.path(), Location::Equipped).unwrap().len(), 12);
    }

    #[test]
    fn unmatched_names_what_matches_no_file() {
        let tmp = equip_dir(1, 1);
        assert_eq!(unmatched(tmp.path(), &strings(&["EQ0", "inv0.profile.toml", "ghost"])).unwrap(), ["ghost"]);
        assert_eq!(planned_equipped_count(tmp.path(), &strings(&["eq0", "ghost"])).unwrap(), 1);
    }

    // deck_files lists what check lints, refused names included.
    #[test]
    fn deck_files_lists_what_check_lints() {
        let tmp = TestDir::new();
        assert!(deck_files(&tmp.join("missing")).unwrap().is_empty());
        tmp.write("config.toml", "");
        tmp.write("b.profile.toml", DECK);
        tmp.write("odd\u{200d}.profile.toml", DECK);
        tmp.write("inventory/a.profile.toml", DECK);
        tmp.write("trash/t.profile.toml", DECK);
        tmp.write("notes.txt", "");
        assert_eq!(
            deck_files(tmp.path()).unwrap(),
            [
                PathBuf::from("config.toml"),
                "b.profile.toml".into(),
                "odd\u{200d}.profile.toml".into(),
                "inventory/a.profile.toml".into()
            ]
        );
    }
}
