//! Assets declared by summoned profiles: planning what would be copied,
//! copying under hard size/count limits, and the path-safety checks that
//! keep a hostile repo from writing or reading outside its own tree.
//! Mirrors drako's cli/summon_assets.go.

use std::path::Path;

use crate::config::de;
use crate::config::platform::detect_runtime_target;
use crate::paths;

use super::transport::copy_file;

pub const ASSET_WARN_SIZE_BYTES: u64 = 1024 * 1024; // 1 MB warn
pub const ASSET_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024; // per-file hard limit
pub const ASSET_MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024; // total hard limit
pub const ASSET_MAX_FILE_COUNT: usize = 500; // safety cap

/// Parse a profile file's declared assets (relative paths, normalized).
pub fn read_assets_from_profile(profile_path: &Path) -> Result<Vec<String>, String> {
    let data = std::fs::read_to_string(profile_path).map_err(|e| e.to_string())?;
    let profile = de::parse_profile(&data, &detect_runtime_target())?;
    let Some(assets) = profile.assets else { return Ok(Vec::new()) };
    Ok(assets
        .iter()
        .map(|raw| raw.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_start_matches("./").to_string())
        .collect())
}

/// Copy statistics for one profile's asset list.
#[derive(Debug, Default, PartialEq)]
pub struct CopyStats {
    pub copied: usize,
    pub skipped: usize,
    pub missing: usize,
    pub bytes: u64,
}

/// Copy declared assets (files or directories) from the cloned repo into
/// assets/<profile>/ under the config dir, enforcing limits and path safety.
pub fn copy_assets_list(
    config_dir: &Path,
    repo_root: &Path,
    profile_dir: &Path,
    assets: &[String],
    profile_name: &str,
) -> CopyStats {
    let mut stats = CopyStats::default();
    let mut file_count = 0usize;

    for rel in assets {
        let Some(clean_rel) = clean_asset_rel(rel) else {
            log::warn!("assets: skipping unsafe relative path {rel}");
            stats.skipped += 1;
            continue;
        };
        let src = profile_dir.join(&clean_rel);
        if !is_path_within_base(repo_root, &src) {
            log::warn!("assets: skipping unsafe path {rel}");
            stats.skipped += 1;
            continue;
        }
        let dst = paths::assets_dir(config_dir, profile_name).join(&clean_rel);

        let Ok(info) = std::fs::metadata(&src) else {
            log::warn!("assets: missing {rel}");
            stats.missing += 1;
            continue;
        };
        if info.is_dir() {
            copy_dir_with_limits(&src, &dst, &mut file_count, &mut stats);
            continue;
        }
        if !asset_file_allowed(info.len(), file_count, stats.bytes) {
            log::warn!("assets: skipping (limits) {rel}");
            stats.skipped += 1;
            continue;
        }
        if info.len() > ASSET_WARN_SIZE_BYTES {
            println!("  ⚠️  Large asset: {rel} ({:.1} MB)", info.len() as f64 / (1024.0 * 1024.0));
        }
        if let Some(parent) = dst.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            stats.skipped += 1;
            continue;
        }
        match copy_file(&src, &dst) {
            Ok(()) => {
                stats.copied += 1;
                file_count += 1;
                stats.bytes += info.len();
            }
            Err(e) => {
                log::warn!("assets: copy failed {} -> {}: {e}", src.display(), dst.display());
                stats.skipped += 1;
            }
        }
    }
    stats
}

/// What will be copied for one declared asset.
#[derive(Debug)]
pub struct AssetPlanItem {
    pub asset_rel: String,
    pub dest_rel: String,
    pub is_dir: bool,
    pub file_count: usize,
    pub bytes: u64,
    pub missing: bool,
}

/// Enumerate assets to present a copy plan before confirmation.
pub fn plan_assets_list(repo_root: &Path, profile_dir: &Path, assets: &[String]) -> Vec<AssetPlanItem> {
    let mut plans = Vec::new();
    for rel in assets {
        let missing_item = |dest_rel: String| AssetPlanItem {
            asset_rel: rel.clone(),
            dest_rel,
            is_dir: false,
            file_count: 0,
            bytes: 0,
            missing: true,
        };
        let Some(clean_rel) = clean_asset_rel(rel) else {
            plans.push(missing_item(String::new()));
            continue;
        };
        let src = profile_dir.join(&clean_rel);
        if !is_path_within_base(repo_root, &src) {
            plans.push(missing_item(clean_rel));
            continue;
        }
        let Ok(info) = std::fs::metadata(&src) else {
            plans.push(missing_item(clean_rel));
            continue;
        };
        if info.is_dir() {
            let (files, bytes) = dir_totals(&src);
            plans.push(AssetPlanItem {
                asset_rel: rel.clone(),
                dest_rel: clean_rel,
                is_dir: true,
                file_count: files,
                bytes,
                missing: false,
            });
        } else {
            plans.push(AssetPlanItem {
                asset_rel: rel.clone(),
                dest_rel: clean_rel,
                is_dir: false,
                file_count: 1,
                bytes: info.len(),
                missing: false,
            });
        }
    }
    plans
}

/// Show what the profile's declared assets would copy, so the user confirms
/// with the full picture.
pub fn print_assets_plan(repo_root: &Path, profile_dir: &Path, assets: &[String], profile_name: &str) {
    println!("  Assets declared: {}", assets.len());
    println!("  Plan (destination under ~/.config/rako/assets/{profile_name}/):");
    let plans = plan_assets_list(repo_root, profile_dir, assets);
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut missing = 0usize;
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    for p in &plans {
        let status = if p.is_dir { "dir" } else { "file" };
        let dest = format!("~/.config/rako/assets/{profile_name}/{}", p.dest_rel);
        if p.missing {
            println!("    - {} ({status}) -> {dest} [missing]", p.asset_rel);
            missing += 1;
        } else if p.is_dir {
            println!("    - {} ({status}, {} files, {:.1} MB) -> {dest}", p.asset_rel, p.file_count, mb(p.bytes));
            total_bytes += p.bytes;
            total_files += p.file_count;
        } else {
            println!("    - {} ({status}, {:.1} MB) -> {dest}", p.asset_rel, mb(p.bytes));
            total_bytes += p.bytes;
            total_files += p.file_count;
        }
    }
    println!("  Assets summary: planned_files={total_files}, planned_bytes={:.1} MB, missing={missing}", mb(total_bytes));
    println!(
        "  Note: No per-asset prompts. Missing assets will be warned and skipped. Limits: {ASSET_MAX_FILE_COUNT} files, total ≤ {} MB, per-file ≤ {} MB.",
        ASSET_MAX_TOTAL_BYTES / (1024 * 1024),
        ASSET_MAX_FILE_BYTES / (1024 * 1024)
    );
}

/// Normalize an asset relative path; None when unsafe (absolute or parent
/// escape).
pub fn clean_asset_rel(rel: &str) -> Option<String> {
    let rel = rel.trim();
    if rel.is_empty() || Path::new(rel).is_absolute() {
        return None;
    }
    // Lexical clean: resolve "." segments, keep ".." visible for rejection.
    let mut parts: Vec<&str> = Vec::new();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            other => parts.push(other),
        }
    }
    if parts.contains(&"..") {
        return None;
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// Whether target stays within base after resolving symlinks. A hostile repo
/// can ship a symlink pointing at /etc/passwd; canonicalization reveals the
/// true path, which must still be inside the repo tree.
pub fn is_path_within_base(base: &Path, target: &Path) -> bool {
    let (Ok(base_abs), Ok(target_abs)) = (base.canonicalize(), target.canonicalize()) else {
        return false;
    };
    target_abs.starts_with(&base_abs)
}

fn dir_totals(dir: &Path) -> (usize, u64) {
    let mut files = 0;
    let mut bytes = 0;
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Ok(m) = e.metadata() {
                files += 1;
                bytes += m.len();
            }
        }
    }
    (files, bytes)
}

/// Recursively copy files with the shared size/count limits.
fn copy_dir_with_limits(src_dir: &Path, dst_dir: &Path, file_count: &mut usize, stats: &mut CopyStats) {
    let mut dirs = vec![src_dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let Ok(info) = e.metadata() else {
                stats.skipped += 1;
                continue;
            };
            if !asset_file_allowed(info.len(), *file_count, stats.bytes) {
                stats.skipped += 1;
                continue;
            }
            let Ok(rel) = path.strip_prefix(src_dir) else {
                stats.skipped += 1;
                continue;
            };
            let dst = dst_dir.join(rel);
            if info.len() > ASSET_WARN_SIZE_BYTES {
                println!("  ⚠️  Large asset file: {} ({:.1} MB)", rel.display(), info.len() as f64 / (1024.0 * 1024.0));
            }
            if let Some(parent) = dst.parent()
                && std::fs::create_dir_all(parent).is_err()
            {
                stats.skipped += 1;
                continue;
            }
            if copy_file(&path, &dst).is_err() {
                stats.skipped += 1;
                continue;
            }
            *file_count += 1;
            stats.bytes += info.len();
            stats.copied += 1;
        }
    }
}

/// Enforce per-file and aggregate limits.
pub fn asset_file_allowed(size: u64, file_count: usize, total_bytes: u64) -> bool {
    size <= ASSET_MAX_FILE_BYTES
        && file_count < ASSET_MAX_FILE_COUNT
        && total_bytes + size <= ASSET_MAX_TOTAL_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_rel_safety() {
        assert_eq!(clean_asset_rel("scripts/run.sh"), Some("scripts/run.sh".into()));
        assert_eq!(clean_asset_rel("./a/b"), Some("a/b".into()));
        assert_eq!(clean_asset_rel("a/./b"), Some("a/b".into()));
        assert_eq!(clean_asset_rel("/etc/passwd"), None);
        assert_eq!(clean_asset_rel("../up"), None);
        assert_eq!(clean_asset_rel("a/../../up"), None);
        assert_eq!(clean_asset_rel(""), None);
    }

    #[test]
    fn limits() {
        assert!(asset_file_allowed(1, 0, 0));
        assert!(!asset_file_allowed(ASSET_MAX_FILE_BYTES + 1, 0, 0));
        assert!(!asset_file_allowed(1, ASSET_MAX_FILE_COUNT, 0));
        assert!(!asset_file_allowed(1, 0, ASSET_MAX_TOTAL_BYTES));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_rejected() {
        let dir = std::env::temp_dir().join(format!("rako-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(dir.join("outside.txt"), "secret").unwrap();
        std::fs::write(repo.join("inside.txt"), "ok").unwrap();
        std::os::unix::fs::symlink(dir.join("outside.txt"), repo.join("sneaky.txt")).unwrap();

        assert!(is_path_within_base(&repo, &repo.join("inside.txt")));
        assert!(!is_path_within_base(&repo, &repo.join("sneaky.txt")));
        assert!(!is_path_within_base(&repo, &repo.join("missing.txt")));
    }

    #[test]
    fn copies_with_stats() {
        let dir = std::env::temp_dir().join(format!("rako-assets-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        let cfg = dir.join("cfg");
        std::fs::create_dir_all(repo.join("scripts")).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(repo.join("run.sh"), "echo hi").unwrap();
        std::fs::write(repo.join("scripts/a.sh"), "a").unwrap();
        std::fs::write(repo.join("scripts/b.sh"), "b").unwrap();

        let assets = vec!["run.sh".to_string(), "scripts".to_string(), "ghost.txt".to_string()];
        let stats = copy_assets_list(&cfg, &repo, &repo, &assets, "deck");
        assert_eq!(stats.copied, 3);
        // A missing asset fails the symlink-resolving safety check first and
        // lands in `skipped` — same accounting as drako's copyAssetsList.
        assert_eq!(stats.skipped, 1);
        assert!(cfg.join("assets/deck/run.sh").exists());
        assert!(cfg.join("assets/deck/scripts/b.sh").exists());
    }
}
