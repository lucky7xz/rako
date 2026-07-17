//! rako summon: fetch untrusted profile files into the inventory
//! (quarantine). Orchestration lives here; the moving parts next door:
//!   transport.rs — git/HTTP transports, URL parsing, file copying
//!   assets.rs    — asset plan/copy with limits and path-safety checks
//!   validate.rs  — validation of everything that arrives
//! Mirrors drako's internal/cli/summon*.go.

pub mod assets;
pub mod transport;
pub mod validate;

use std::path::{Path, PathBuf};

use crate::cli::{confirm_action, table};
use crate::paths;

use transport::{extract_filename_from_url, is_git_url, is_ssh_url};
use validate::{is_hex_string, validate_filename, validate_profile_file, validate_spec_file, verify_file_sha256};

/// Everything after "rako summon": the source URL plus optional pins.
#[derive(Debug, Default, PartialEq)]
pub struct SummonArgs {
    pub source_url: String,
    pub sha256: String,
    pub rev: String,
}

/// Parse flags (before or after the URL, --flag value or --flag=value).
pub fn parse_summon_args(args: &[String]) -> Result<SummonArgs, String> {
    let mut out = SummonArgs::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let flag_value = |i: &mut usize, name: &str| -> Result<String, String> {
            if a == name {
                *i += 1;
                args.get(*i).cloned().ok_or_else(|| format!("{name} requires a value"))
            } else {
                Ok(a.trim_start_matches(&format!("{name}=")).to_string())
            }
        };
        if a == "--sha256" || a.starts_with("--sha256=") {
            out.sha256 = flag_value(&mut i, "--sha256")?;
        } else if a == "--rev" || a.starts_with("--rev=") {
            out.rev = flag_value(&mut i, "--rev")?;
        } else if a.starts_with('-') {
            return Err(format!("unknown flag: {a}"));
        } else if !out.source_url.is_empty() {
            return Err(format!("more than one source URL given ({:?} and {a:?})", out.source_url));
        } else {
            out.source_url = a.to_string();
        }
        i += 1;
    }

    if out.source_url.is_empty() {
        return Err("no source URL given".into());
    }
    // Only full-length pins verify anything: a truncated hash weakens the
    // check, and branch/tag names are mutable — reject both loudly.
    if !out.sha256.is_empty() && !is_hex_string(&out.sha256, 64) {
        return Err(format!(
            "--sha256 must be the full 64-character hex digest (got {} characters)",
            out.sha256.len()
        ));
    }
    if !out.rev.is_empty() && !is_hex_string(&out.rev, 40) {
        return Err("--rev must be a full 40-character commit hash; branch and tag names are mutable and verify nothing".into());
    }
    Ok(out)
}

pub fn handle(args: &[String]) -> i32 {
    if args.len() < 3 {
        print_summon_usage();
        return 1;
    }
    let config_dir = match paths::config_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&config_dir) {
        eprintln!("could not create config dir: {e}");
        return 1;
    }

    let parsed = match parse_summon_args(&args[2..]) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {e}\n");
            print_summon_usage();
            return 1;
        }
    };
    log::info!("attempting to summon profile from: {}", parsed.source_url);

    let summoner = Summoner { config_dir: config_dir.clone(), sha256: parsed.sha256, rev: parsed.rev };
    if let Err(e) = summoner.summon(&parsed.source_url) {
        log::info!("summon failed: {e}");
        eprintln!("Summon failed: {e}");
        return 1;
    }
    println!("\n✓ Profile summoned successfully to {}", paths::inventory_dir(&config_dir).display());
    0
}

pub fn print_summon_usage() {
    eprintln!("Usage: rako summon <url> [--sha256 <hex64> | --rev <commit40>]");
    eprintln!("\nSummoned profiles are saved to ~/.config/rako/inventory/");
    eprintln!("Pins verify that what arrived is what the author published;");
    eprintln!("without one, rako warns and proceeds unverified.");
    eprintln!("\nExamples:");
    eprintln!("  # Summon a single profile file (pin with its sha256):");
    eprintln!("  rako summon https://example.com/deck.profile.toml --sha256 9f2a...");
    eprintln!("\n  # Summon from a git repository (pin with a full commit hash):");
    eprintln!("  rako summon git@github.com:user/repo.git --rev 3f81c2d...");
    eprintln!("  rako summon https://github.com/user/repo.git");
}

/// What happened to one candidate file.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    Summoned,
    Skipped,
    Cancelled,
}

pub struct Summoner {
    pub config_dir: PathBuf,
    /// Pins single-file (HTTP) summons to a payload hash; empty = unverified.
    pub sha256: String,
    /// Pins git summons to a full commit hash; empty = unverified.
    pub rev: String,
}

impl Summoner {
    pub fn summon(&self, source_url: &str) -> Result<(), String> {
        let inventory_dir = paths::inventory_dir(&self.config_dir);
        std::fs::create_dir_all(&inventory_dir)
            .map_err(|e| format!("failed to create inventory directory: {e}"))?;

        if is_git_url(source_url) {
            if !self.sha256.is_empty() {
                return Err("--sha256 pins single-file downloads; for git repositories use --rev <full-commit-hash>".into());
            }
            transport::check_git_available()?;
            if is_ssh_url(source_url) {
                transport::warn_if_no_ssh_keys();
            }

            println!("\nYou are about to clone a git repository:");
            println!("  Source: {source_url}");
            println!("  Destination: {}", inventory_dir.display());
            println!("  Action: Find and copy all .profile.toml files\n");

            if self.rev.is_empty() {
                println!("⚠️  Unverified summon: no --rev given. rako cannot confirm this deck");
                println!("    is what its author published. To pin it:");
                println!("    rako summon <url> --rev <full-40-hex-commit>\n");
            }
            if !confirm_action("Proceed with cloning?") {
                return Err("operation cancelled by user".into());
            }
            return self.summon_from_git(source_url, &inventory_dir);
        }

        // HTTP/HTTPS download.
        if !self.rev.is_empty() {
            return Err("--rev pins git clones; for single-file downloads use --sha256 <hash>".into());
        }
        let filename = http_filename(source_url);
        self.check_equipped_collision(&filename)?;

        let dst_path = inventory_dir.join(&filename);
        println!("\nYou are about to download a profile:");
        println!("  Source: {source_url}");
        println!("  Destination: {}", dst_path.display());
        if dst_path.exists() {
            println!("  ⚠️  Warning: {filename} already exists and will be overwritten");
        }
        println!();
        if self.sha256.is_empty() {
            println!("⚠️  Unverified summon: no --sha256 given. rako cannot confirm this file");
            println!("    is what its author published. To pin it:");
            println!("    rako summon <url> --sha256 <hash>\n");
        }
        if !confirm_action("Proceed with download?") {
            return Err("operation cancelled by user".into());
        }
        self.summon_from_http(source_url, &inventory_dir)
    }

    /// Never summon over a profile that is actively equipped.
    fn check_equipped_collision(&self, filename: &str) -> Result<(), String> {
        if self.config_dir.join(filename).exists() {
            return Err(format!(
                "safety violation: '{filename}' is currently EQUIPPED (in root). Cannot overwrite active profile from inventory summon. Please unequip or stash it first"
            ));
        }
        Ok(())
    }

    /// Clone a profile repository and walk the user through summoning every
    /// profile and spec file it contains.
    fn summon_from_git(&self, repo_url: &str, inventory_dir: &Path) -> Result<(), String> {
        let temp_dir = inventory_dir.join(".summon-temp");
        let _cleanup = TempDirGuard(temp_dir.clone());

        transport::clone_repo(repo_url, &temp_dir)?;

        // Verify the pinned commit before any file is even looked at. Git's
        // content addressing means one matching commit hash covers the whole
        // tree — every profile, spec and asset in it.
        if !self.rev.is_empty() {
            let head = transport::git_head(&temp_dir)?;
            if !head.eq_ignore_ascii_case(&self.rev) {
                return Err(format!(
                    "commit MISMATCH\n  pinned {}\n  cloned {head}\nnothing was summoned",
                    self.rev.to_lowercase()
                ));
            }
            println!("✓ Verified commit: HEAD = {}…", &head[..12.min(head.len())]);
        }

        let (profile_files, spec_files) = find_repo_files(&temp_dir);
        if profile_files.is_empty() && spec_files.is_empty() {
            return Err("no .profile.toml or .spec.toml files found in repository".into());
        }
        print_found_files(&profile_files, &spec_files);

        let mut summoned = 0;
        let mut skipped = 0;
        let mut cancelled = 0;
        let mut tally = |o: Outcome| match o {
            Outcome::Summoned => summoned += 1,
            Outcome::Skipped => skipped += 1,
            Outcome::Cancelled => cancelled += 1,
        };

        for src in &profile_files {
            tally(self.summon_repo_profile(src, &temp_dir, inventory_dir)?);
        }

        if !spec_files.is_empty() {
            let specs_dir = paths::specs_dir(&self.config_dir);
            match std::fs::create_dir_all(&specs_dir) {
                Err(e) => println!("⚠️  Failed to create specs directory: {e}"),
                Ok(()) => {
                    println!("\nProcessing spec files...");
                    for src in &spec_files {
                        tally(self.summon_repo_spec(src, &specs_dir));
                    }
                }
            }
        }

        println!("\n=== Summary ===");
        println!("✓ Summoned: {summoned}");
        if cancelled > 0 {
            println!("⊘ Cancelled: {cancelled}");
        }
        if skipped > 0 {
            println!("⚠️  Skipped: {skipped} (validation errors)");
        }

        if summoned == 0 {
            if cancelled > 0 {
                return Err("no items summoned (all cancelled by user)".into());
            }
            return Err(format!("no valid items found in repository ({skipped} skipped)"));
        }
        log::info!(
            "successfully summoned {summoned} item(s) from repository: {repo_url} (skipped: {skipped}, cancelled: {cancelled})"
        );
        Ok(())
    }

    /// Validate one profile from the cloned repo, show what summoning it
    /// would do (including its asset plan), and copy it plus assets on
    /// confirmation. A copy failure after confirmation is fatal.
    fn summon_repo_profile(
        &self,
        src_path: &Path,
        temp_dir: &Path,
        inventory_dir: &Path,
    ) -> Result<Outcome, String> {
        let dst_name = src_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let dst_path = inventory_dir.join(&dst_name);

        if let Err(e) = validate_filename(&dst_name) {
            println!("⚠️  Skipping {dst_name}: {e}");
            return Ok(Outcome::Skipped);
        }
        if let Err(e) = self.check_equipped_collision(&dst_name) {
            println!("⚠️  Skipping {dst_name}: {e}");
            return Ok(Outcome::Skipped);
        }

        println!("\nValidating {dst_name}...");
        if let Err(e) = validate_profile_file(src_path) {
            println!("⚠️  Skipping {dst_name}: {e}");
            return Ok(Outcome::Skipped);
        }

        let assets = assets::read_assets_from_profile(src_path).unwrap_or_else(|e| {
            println!("⚠️  Warning: could not read assets from {dst_name}: {e} (continuing)");
            Vec::new()
        });

        let size = std::fs::metadata(src_path).map(|m| m.len()).unwrap_or(0);
        println!("  File: {dst_name}");
        println!("  Size: {size} bytes ({:.1} KB)", size as f64 / 1024.0);
        println!("  Destination: {}", inventory_dir.display());
        if dst_path.exists() {
            println!("  ⚠️  Warning: Will overwrite existing file");
        }
        let profile_name = dst_name.trim_end_matches(".profile.toml").to_string();
        let profile_dir = src_path.parent().unwrap_or(temp_dir);
        if !assets.is_empty() {
            assets::print_assets_plan(temp_dir, profile_dir, &assets, &profile_name);
        }

        if !confirm_action(&format!("Summon {dst_name}?")) {
            println!("⊘ Cancelled: {dst_name}");
            return Ok(Outcome::Cancelled);
        }

        transport::copy_file(src_path, &dst_path).map_err(|e| format!("failed to copy {dst_name}: {e}"))?;
        println!("✓ Summoned: {dst_name}");

        if !assets.is_empty() {
            let stats = assets::copy_assets_list(&self.config_dir, temp_dir, profile_dir, &assets, &profile_name);
            println!(
                "  Assets: copied={}, skipped={}, missing={}, total={:.1} MB",
                stats.copied,
                stats.skipped,
                stats.missing,
                stats.bytes as f64 / (1024.0 * 1024.0)
            );
        }
        Ok(Outcome::Summoned)
    }

    /// Validate and copy one spec file on confirmation. Unlike profiles, a
    /// spec copy failure is reported and the summon continues.
    fn summon_repo_spec(&self, src_path: &Path, specs_dir: &Path) -> Outcome {
        let dst_name = src_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let dst_path = specs_dir.join(&dst_name);

        if let Err(e) = validate_spec_file(src_path) {
            println!("⚠️  Skipping {dst_name}: {e}");
            return Outcome::Skipped;
        }
        let size = std::fs::metadata(src_path).map(|m| m.len()).unwrap_or(0);
        println!("  File: {dst_name}");
        println!("  Size: {size} bytes");
        println!("  Destination: {}", specs_dir.display());
        if dst_path.exists() {
            println!("  ⚠️  Warning: Will overwrite existing file");
        }
        if !confirm_action(&format!("Summon spec {dst_name}?")) {
            println!("⊘ Cancelled: {dst_name}");
            return Outcome::Cancelled;
        }
        if let Err(e) = transport::copy_file(src_path, &dst_path) {
            println!("Failed to copy {dst_name}: {e}");
            return Outcome::Skipped;
        }
        println!("✓ Summoned spec: {dst_name}");
        Outcome::Summoned
    }

    /// Download a single profile file, validate it, and move it into the
    /// inventory.
    fn summon_from_http(&self, source_url: &str, inventory_dir: &Path) -> Result<(), String> {
        let filename = http_filename(source_url);
        validate_filename(&filename)?;
        let dst_path = inventory_dir.join(&filename);

        // Download to a temp path so validation happens before anything
        // lands in the inventory.
        let temp_path = std::env::temp_dir().join(format!("rako-summon-{}.toml", std::process::id()));
        let _cleanup = TempFileGuard(temp_path.clone());

        transport::download_file(source_url, &temp_path)?;

        // Verify the pin before the TOML parser ever touches the bytes.
        if !self.sha256.is_empty() {
            println!("Verifying sha256...");
            verify_file_sha256(&temp_path, &self.sha256)?;
            println!("✓ sha256 verified");
        }

        println!("Validating profile...");
        validate_profile_file(&temp_path).map_err(|e| format!("validation failed: {e}"))?;

        transport::copy_file(&temp_path, &dst_path).map_err(|e| format!("failed to finalize file: {e}"))?;
        println!("✓ Summoned: {filename}");
        log::info!("successfully summoned profile: {filename} from {source_url}");
        Ok(())
    }
}

/// The inventory filename for an HTTP summon: from the URL when it already
/// names a profile file, else the personal default.
fn http_filename(source_url: &str) -> String {
    let filename = extract_filename_from_url(source_url);
    if filename.is_empty() || !filename.ends_with(".profile.toml") {
        "personal.profile.toml".into()
    } else {
        filename
    }
}

/// Walk a cloned repo for .profile.toml and .spec.toml files.
fn find_repo_files(temp_dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut profile_files = Vec::new();
    let mut spec_files = Vec::new();
    let mut dirs = vec![temp_dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.to_string_lossy().ends_with(".profile.toml") {
                profile_files.push(path);
            } else if path.to_string_lossy().ends_with(".spec.toml") {
                spec_files.push(path);
            }
        }
    }
    profile_files.sort();
    spec_files.sort();
    (profile_files, spec_files)
}

/// Show the user what the repository contains.
fn print_found_files(profile_files: &[PathBuf], spec_files: &[PathBuf]) {
    println!("\nFound {} file(s) in repository:", profile_files.len() + spec_files.len());
    let mut rows = Vec::new();
    let base = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for p in profile_files {
        rows.push(vec![base(p), "profile".to_string()]);
    }
    for p in spec_files {
        rows.push(vec![base(p), "spec".to_string()]);
    }
    table(&mut std::io::stdout(), &["File", "Type"], &rows);
    println!();
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn arg_parsing_flags_anywhere() {
        let sha = "a".repeat(64);
        let rev = "b".repeat(40);
        assert_eq!(
            parse_summon_args(&s(&["http://x/y.profile.toml"])).unwrap(),
            SummonArgs { source_url: "http://x/y.profile.toml".into(), ..Default::default() }
        );
        assert_eq!(
            parse_summon_args(&s(&["--sha256", &sha, "http://x"])).unwrap().sha256,
            sha
        );
        assert_eq!(
            parse_summon_args(&s(&["http://x", &format!("--rev={rev}")])).unwrap().rev,
            rev
        );
        assert!(parse_summon_args(&s(&[])).is_err());
        assert!(parse_summon_args(&s(&["--sha256"])).is_err()); // needs value
        assert!(parse_summon_args(&s(&["a", "b"])).is_err()); // two URLs
        assert!(parse_summon_args(&s(&["--bogus", "x"])).is_err());
        // Truncated pins are rejected loudly.
        assert!(parse_summon_args(&s(&["x", "--sha256", "abc"])).is_err());
        assert!(parse_summon_args(&s(&["x", "--rev", "main"])).is_err());
    }

    #[test]
    fn is_hex_pins() {
        assert!(is_hex_string(&"a1".repeat(32), 64));
        assert!(!is_hex_string("xyz", 3));
        assert!(!is_hex_string(&"a".repeat(63), 64));
    }

    #[test]
    fn http_filename_selection() {
        assert_eq!(http_filename("https://x.com/deck.profile.toml"), "deck.profile.toml");
        assert_eq!(http_filename("https://x.com/deck.profile.toml?tok=1"), "deck.profile.toml");
        assert_eq!(http_filename("https://x.com/other.txt"), "personal.profile.toml");
        assert_eq!(http_filename("https://x.com/"), "personal.profile.toml");
    }
}
