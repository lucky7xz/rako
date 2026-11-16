//! Assets declared by summoned profiles: planning what would be copied,
//! walking them under hard size/count limits, and the path-safety checks that
//! keep a hostile repo from reading outside its own tree. Writing an asset
//! into rako's folder is not done here: each allowed file is handed to the
//! caller's sink.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::localpath::{clean, is_local};
use crate::profile;

// Asset copy limits
const ASSET_WARN_SIZE_BYTES: u64 = 1024 * 1024; // 1 MB warn
pub const ASSET_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024; // 5 MB per file hard limit
pub const ASSET_MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024; // 50 MB total hard limit
pub const ASSET_MAX_FILE_COUNT: usize = 500; // safety cap

/// The profile's declared assets (relative paths).
pub fn profile_assets(profile: &profile::File) -> Vec<String> {
    let declared = profile.assets.as_deref().unwrap_or_default();
    declared.iter().map(|raw| raw.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// Receives what copy_assets finds.
pub trait AssetSink {
    /// Is handed each allowed file under the name it should have inside the
    /// profile's assets folder, and whether it is executable at its source.
    fn install(&mut self, rel: &Path, r: &mut dyn Read, executable: bool) -> Result<(), String>;
    /// Is told about a file over the warning size just before it is handed
    /// over (in_folder: it came from a declared folder, and name is relative
    /// to it).
    fn large(&mut self, name: &str, size: u64, in_folder: bool);
}

/// What copy_assets did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Copied {
    pub copied: usize,
    pub skipped: usize,
    pub missing: usize,
    pub bytes: u64,
}

/// Walks the assets a profile declares (paths relative to profile_dir, which
/// must stay inside repo_root) and hands every file the limits allow to sink.
pub fn copy_assets(repo_root: &Path, profile_dir: &Path, assets: &[String], sink: &mut dyn AssetSink) -> Copied {
    let mut done = Copied::default();
    for rel in assets {
        let Some(clean_rel) = clean_asset_rel(rel) else {
            log::warn!("assets: skipping unsafe relative path {rel}");
            done.skipped += 1;
            continue;
        };
        let src = profile_dir.join(&clean_rel);
        // Missing first, as in plan_assets, so plan and summary agree.
        let Ok(info) = std::fs::metadata(&src) else {
            log::warn!("assets: missing {rel}");
            done.missing += 1;
            continue;
        };
        if !is_path_within_base(repo_root, &src) {
            log::warn!("assets: skipping unsafe path {rel}");
            done.skipped += 1;
            continue;
        }
        if info.is_dir() {
            copy_dir_with_limits(&src, &clean_rel, sink, &mut done);
            continue;
        }
        if !asset_file_allowed(info.len(), done.copied, done.bytes) {
            log::warn!("assets: skipping (limits) {rel}");
            done.skipped += 1;
            continue;
        }
        if info.len() > ASSET_WARN_SIZE_BYTES {
            sink.large(rel, info.len(), false);
        }
        match hand(sink, &clean_rel, &src) {
            Ok(()) => {
                done.copied += 1;
                done.bytes += info.len();
            }
            Err(e) => {
                log::warn!("assets: copy failed {} -> {}: {e}", src.display(), clean_rel.display());
                done.skipped += 1;
            }
        }
    }
    done
}

/// What will be copied for an asset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetPlan {
    pub asset_rel: String,
    pub dest_rel: PathBuf,
    pub is_dir: bool,
    pub file_count: usize,
    pub bytes: u64,
    /// Declared, but not there.
    pub missing: bool,
    /// Its path leaves the repository; never read, never copied.
    pub refused: bool,
    /// Files that arrive executable.
    pub executable: usize,
}

/// Enumerates assets to present a copy plan before confirmation.
pub fn plan_assets(repo_root: &Path, profile_dir: &Path, assets: &[String]) -> Vec<AssetPlan> {
    assets
        .iter()
        .map(|rel| {
            let mut plan = AssetPlan { asset_rel: rel.clone(), ..AssetPlan::default() };
            let Some(clean_rel) = clean_asset_rel(rel) else {
                plan.refused = true;
                return plan;
            };
            plan.dest_rel = clean_rel.clone();
            let src = profile_dir.join(&clean_rel);
            // Missing is asked first: a path that is not there cannot be
            // resolved, so the within-the-repository check would call it unsafe.
            let Ok(info) = std::fs::metadata(&src) else {
                plan.missing = true;
                return plan;
            };
            if !is_path_within_base(repo_root, &src) {
                plan.refused = true;
                return plan;
            }
            if info.is_dir() {
                plan.is_dir = true;
                walk(&src, &mut |_, info| {
                    if let Some(info) = info {
                        plan.file_count += 1;
                        plan.bytes += info.len();
                        plan.executable += usize::from(executable(info));
                    }
                });
            } else {
                plan.file_count = 1;
                plan.bytes = info.len();
                plan.executable = usize::from(executable(&info));
            }
            plan
        })
        .collect()
}

/// Normalizes an asset's relative path; None when it is not safe (absolute,
/// or stepping above its start).
fn clean_asset_rel(rel: &str) -> Option<PathBuf> {
    let rel = rel.trim();
    // Backslashes too: they separate paths on Windows.
    if rel.is_empty() || rel.contains('\\') || !is_local(Path::new(rel)) {
        return None;
    }
    Some(clean(Path::new(rel)))
}

/// Opens the asset file at src and gives it to the sink under the name rel.
fn hand(sink: &mut dyn AssetSink, rel: &Path, src: &Path) -> Result<(), String> {
    let mut input = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let info = input.metadata().map_err(|e| e.to_string())?;
    sink.install(rel, &mut input, executable(&info))
}

/// The one rule for an asset arriving executable: it is at its source.
#[cfg(unix)]
fn executable(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &std::fs::Metadata) -> bool {
    false
}

/// Calls visit for everything in dir that is not a folder, in name order, at
/// any depth, with its own metadata when it is a regular file (a link is not
/// followed) and None otherwise.
fn walk(dir: &Path, visit: &mut dyn FnMut(&Path, Option<&std::fs::Metadata>)) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            walk(&entry.path(), visit);
        } else if kind.is_file() {
            if let Ok(info) = entry.metadata() {
                visit(&entry.path(), Some(&info));
            }
        } else {
            visit(&entry.path(), None);
        }
    }
}

/// Hands the files of src_dir to sink, with size/count limits, under names
/// that start with base.
fn copy_dir_with_limits(root: &Path, base: &Path, sink: &mut dyn AssetSink, done: &mut Copied) {
    walk(root, &mut |path, info| {
        // Regular files only: a symlink could point outside the repo or at a device.
        let Some(info) = info else {
            done.skipped += 1;
            return;
        };
        let Ok(rel) = path.strip_prefix(root) else {
            done.skipped += 1;
            return;
        };
        if !asset_file_allowed(info.len(), done.copied, done.bytes) {
            done.skipped += 1;
            return;
        }
        if info.len() > ASSET_WARN_SIZE_BYTES {
            sink.large(&rel.to_string_lossy(), info.len(), true);
        }
        match hand(sink, &base.join(rel), path) {
            Ok(()) => {
                done.copied += 1;
                done.bytes += info.len();
            }
            Err(_) => done.skipped += 1,
        }
    });
}

/// Enforces per-file and aggregate limits.
fn asset_file_allowed(size: u64, file_count: usize, total_bytes: u64) -> bool {
    size <= ASSET_MAX_FILE_BYTES && file_count < ASSET_MAX_FILE_COUNT && total_bytes + size <= ASSET_MAX_TOTAL_BYTES
}

/// Checks if target is within base after resolving links on both sides. A
/// file that is a link pointing out of the repository resolves to where it
/// really is, and is refused. Both are resolved so they are compared in the
/// same form: where /home is itself a link, an unresolved base could never
/// contain a resolved target. A target that is not there is not within.
pub fn is_path_within_base(base: &Path, target: &Path) -> bool {
    let base = base.canonicalize().unwrap_or_else(|_| std::path::absolute(base).unwrap_or_else(|_| base.to_path_buf()));
    target.canonicalize().is_ok_and(|resolved| resolved.starts_with(&base))
}

#[cfg(test)]
mod tests {
    use super::super::testdir::TestDir;
    use super::*;

    #[derive(Default)]
    struct Sink {
        installed: Vec<(PathBuf, String, bool)>,
        large: Vec<(String, bool)>,
    }

    impl AssetSink for Sink {
        fn install(&mut self, rel: &Path, r: &mut dyn Read, executable: bool) -> Result<(), String> {
            let mut content = String::new();
            r.read_to_string(&mut content).map_err(|e| e.to_string())?;
            let shown = if content.len() > 20 { format!("{} bytes", content.len()) } else { content };
            self.installed.push((rel.to_path_buf(), shown, executable));
            Ok(())
        }

        fn large(&mut self, name: &str, _: u64, in_folder: bool) {
            self.large.push((name.to_string(), in_folder));
        }
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn declared_assets_are_trimmed() {
        let pf = profile::File { assets: Some(strings(&[" a.sh ", "", "  ", "dir"])), ..Default::default() };
        assert_eq!(profile_assets(&pf), ["a.sh", "dir"]);
        assert!(profile_assets(&profile::File::default()).is_empty());
    }

    #[test]
    fn asset_paths_reject_traversal_backslashes_included() {
        for bad in ["", "../x", "/etc/passwd", "a/../../x", "..\\..\\x", "a\\b"] {
            assert_eq!(clean_asset_rel(bad), None, "{bad:?}");
        }
        assert_eq!(clean_asset_rel(" ./scripts/../run.sh "), Some(PathBuf::from("run.sh")));
    }

    #[test]
    fn copies_files_and_folders_under_their_names() {
        let tmp = TestDir::new();
        tmp.write("repo/run.sh", "run");
        tmp.write("repo/scripts/b.sh", "b");
        tmp.write("repo/scripts/a/deep.sh", "deep");
        tmp.write("repo/big.bin", &"x".repeat(ASSET_WARN_SIZE_BYTES as usize + 1));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(tmp.join("repo/run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let repo = tmp.join("repo");
        let assets = strings(&["run.sh", "scripts", "big.bin"]);
        let mut sink = Sink::default();
        let done = copy_assets(&repo, &repo, &assets, &mut sink);
        assert_eq!((done.copied, done.skipped, done.missing), (4, 0, 0));
        let names: Vec<_> = sink.installed.iter().map(|(rel, _, _)| rel.to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["run.sh", "scripts/a/deep.sh", "scripts/b.sh", "big.bin"]);
        assert_eq!(sink.installed[0].1, "run");
        #[cfg(unix)]
        assert!(sink.installed[0].2 && !sink.installed[2].2, "executable at its source, executable on arrival");
        assert_eq!(sink.large, [("big.bin".to_string(), false)]);

        let plans = plan_assets(&repo, &repo, &assets);
        assert_eq!((plans[1].is_dir, plans[1].file_count, plans[1].bytes), (true, 2, 5));
        assert_eq!(plans.iter().map(|p| p.file_count).sum::<usize>(), done.copied, "plan and copy agree");
        #[cfg(unix)]
        assert_eq!(plans[0].executable, 1);
    }

    // The plan and the copy say the same about every declared asset: a path
    // that leaves the repository is refused, one that is not there is
    // missing, and neither is ever opened.
    #[cfg(unix)]
    #[test]
    fn refused_and_missing_are_told_apart() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        tmp.write("secret.txt", "secret");
        tmp.write("repo/ok.sh", "ok");
        tmp.write("repo/dir/inside.sh", "in");
        let repo = tmp.join("repo");
        symlink(tmp.join("secret.txt"), repo.join("sneaky.txt")).unwrap();
        symlink(tmp.join("secret.txt"), repo.join("dir/also-sneaky.txt")).unwrap();
        let assets = strings(&["ok.sh", "../secret.txt", "sneaky.txt", "gone.sh", "dir"]);

        let plans = plan_assets(&repo, &repo, &assets);
        let verdicts: Vec<(bool, bool)> = plans.iter().map(|p| (p.refused, p.missing)).collect();
        assert_eq!(verdicts, [(false, false), (true, false), (true, false), (false, true), (false, false)]);
        assert_eq!(plans[4].file_count, 1, "a link inside a declared folder is not counted");

        let mut sink = Sink::default();
        let done = copy_assets(&repo, &repo, &assets, &mut sink);
        assert_eq!((done.copied, done.skipped, done.missing), (2, 3, 1));
        assert!(sink.installed.iter().all(|(_, content, _)| content != "secret"));
    }

    // An asset that really is inside the repo is accepted even when the repo
    // is named through a link; one linked out of the repo stays rejected,
    // linked base or not.
    #[cfg(unix)]
    #[test]
    fn within_base_behind_a_link() {
        use std::os::unix::fs::symlink;
        let tmp = TestDir::new();
        tmp.write("real/repo/serve.sh", "x");
        tmp.write("outside.txt", "x");
        symlink(tmp.join("real"), tmp.join("alias")).unwrap();
        symlink(tmp.join("outside.txt"), tmp.join("real/repo/out.txt")).unwrap();
        let base = tmp.join("alias/repo");
        assert!(is_path_within_base(&base, &base.join("serve.sh")));
        assert!(!is_path_within_base(&base, &base.join("out.txt")));
        assert!(!is_path_within_base(&base, &base.join("missing.sh")));
        assert!(!is_path_within_base(&tmp.join("real/rep"), &base.join("serve.sh")), "a name's prefix is not its folder");
    }

    #[test]
    fn limits() {
        assert!(asset_file_allowed(ASSET_MAX_FILE_BYTES, 0, 0));
        assert!(!asset_file_allowed(ASSET_MAX_FILE_BYTES + 1, 0, 0));
        assert!(!asset_file_allowed(1, ASSET_MAX_FILE_COUNT, 0));
        assert!(!asset_file_allowed(2, 0, ASSET_MAX_TOTAL_BYTES - 1));
    }
}
