//! Summon fetches untrusted profile files into the config dir. A deck
//! replaces the copy you already have, wherever it is; a new one is equipped
//! while there is room, else it waits in the inventory (place_for). Only the
//! top level of a folder or repo is searched.
//!
//! This file is the orchestration: source classification, user confirmation,
//! and the per-file summon flow. Fetching, validating and planning are
//! crate::summon's; writing into the config dir is lair's.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::confirm_action;
use super::table::table;
use crate::equip::{self, Location, MAX_EQUIPPED};
use crate::summon::{self, AssetPlan, AssetSink, File, Kind};
use crate::text::{is_print, quote};
use crate::{glyph, lair};

/// Downloads one file.
pub(super) trait FileDownloader {
    fn download_file(&self, url: &str, dest_path: &Path) -> Result<(), String>;
}

/// Clones a git repository, pinned or not.
pub(super) trait RepoCloner {
    fn clone_repo(&self, url: &str, dest_dir: &Path) -> Result<(), String>;
    fn check_git_available(&self) -> Result<(), String>;
    /// Checks out a commit in a clone.
    fn checkout(&self, dir: &Path, rev: &str) -> Result<(), String>;
    /// Resolves a checkout's HEAD commit.
    fn head(&self, dir: &Path) -> Result<String, String>;
}

/// Asks the user to confirm.
pub(super) trait Ui {
    fn confirm(&self, prompt: &str) -> bool;
}

impl FileDownloader for summon::HttpDownloader {
    fn download_file(&self, url: &str, dest_path: &Path) -> Result<(), String> {
        summon::HttpDownloader::download_file(self, url, dest_path)
    }
}

impl RepoCloner for summon::GitCloner {
    fn clone_repo(&self, url: &str, dest_dir: &Path) -> Result<(), String> {
        summon::GitCloner::clone_repo(self, url, dest_dir)
    }

    fn check_git_available(&self) -> Result<(), String> {
        summon::GitCloner::check_git_available(self)
    }

    fn checkout(&self, dir: &Path, rev: &str) -> Result<(), String> {
        summon::git_checkout(dir, rev)
    }

    fn head(&self, dir: &Path) -> Result<String, String> {
        summon::git_head(dir)
    }
}

/// Asks on the terminal.
struct RealUi;

impl Ui for RealUi {
    fn confirm(&self, prompt: &str) -> bool {
        confirm_action(prompt)
    }
}

/// Handles the logic for summoning profiles.
pub(super) struct Summoner {
    config_dir: PathBuf,
    downloader: Box<dyn FileDownloader>,
    cloner: Box<dyn RepoCloner>,
    ui: Box<dyn Ui>,
    // Verification pins, already format-validated by the CLI layer. sha256
    // pins a single-file (HTTP) summon to a payload hash; rev pins a git
    // summon to a full commit hash. Empty = unverified (allowed for
    // compatibility, warned about).
    pub sha256: String,
    pub rev: String,
    /// Lists every command a deck holds before the user confirms it.
    pub show: bool,
}

/// What happened to one candidate file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Summoned,
    Skipped,
    Cancelled,
    /// The copy failed after confirmation; reported but not counted.
    Failed,
}

const CANCELLED: &str = "operation cancelled by user";

impl Summoner {
    /// A Summoner with real dependencies.
    pub fn new(config_dir: &Path) -> Summoner {
        Summoner {
            config_dir: config_dir.to_path_buf(),
            downloader: Box::new(summon::HttpDownloader),
            cloner: Box::new(summon::GitCloner),
            ui: Box::new(RealUi),
            sha256: String::new(),
            rev: String::new(),
            show: false,
        }
    }

    pub fn summon(&self, source: &str) -> Result<(), String> {
        lair::make_inventory(&self.config_dir).map_err(|e| format!("failed to create inventory directory: {e}"))?;
        let dir = self.config_dir.display();

        match summon::classify(source) {
            Kind::Folder => self.summon_from_folder(source),
            Kind::Git => {
                summon::check_git_address(source)?;
                if !self.sha256.is_empty() {
                    return Err("--sha256 pins single-file downloads; for git repositories use --rev <full-commit-hash>".into());
                }
                if summon::unencrypted(source) && self.rev.is_empty() {
                    return Err(format!(
                        "{source} is not encrypted: anyone on the network path could change what arrives.\nPin it with --rev <full-commit-hash>, or use an https:// or ssh address"
                    ));
                }
                self.cloner.check_git_available()?;
                if summon::is_ssh_url(source) {
                    warn_if_no_ssh_keys();
                }
                println!("\nYou are about to clone a git repository:");
                println!("  Source: {source}");
                println!("  Destination: {dir} (equipped; inventory/ once {MAX_EQUIPPED} are equipped)");
                println!("  Action: Find and copy the .profile.toml files at its top level\n");
                if self.rev.is_empty() {
                    println!("⚠️  Unverified summon: no --rev given. rako cannot confirm this profile");
                    println!("    is what its author published. To pin it:");
                    println!("    rako summon <url> --rev <full-40-hex-commit>\n");
                }
                if !self.ui.confirm("Proceed with cloning?") {
                    return Err(CANCELLED.into());
                }
                self.summon_from_git(source)
            }
            Kind::Http => {
                if !self.rev.is_empty() {
                    return Err("--rev pins git clones; for single-file downloads use --sha256 <hash>".into());
                }
                if summon::unencrypted(source) && self.sha256.is_empty() {
                    return Err(format!(
                        "{source} is not encrypted: anyone on the network path could change what arrives.\nPin it with --sha256 <hash>, or use an https:// address"
                    ));
                }
                let mut filename = summon::extract_filename_from_url(source);
                if !filename.ends_with(".profile.toml") {
                    filename = "personal.profile.toml".to_string();
                }
                summon::validate_filename(&filename)?;
                let place = self.place_for(&filename)?;

                println!("\nYou are about to download a profile:");
                println!("  Source: {source}");
                println!("  Destination: {}", place.label);
                println!("  Path: {}\n", place.path(&self.config_dir).display());
                if self.sha256.is_empty() {
                    println!("⚠️  Unverified summon: no --sha256 given. rako cannot confirm this file");
                    println!("    is what its author published. To pin it:");
                    println!("    rako summon <url> --sha256 <hash>\n");
                }
                if !self.ui.confirm("Proceed with download?") {
                    return Err(CANCELLED.into());
                }
                self.summon_from_http(source, &place)
            }
        }
    }

    /// Says where the summoned deck named file lands: see equip::place for
    /// the rule. It reads the disk each time, so decks summoned earlier in
    /// the same run count.
    fn place_for(&self, file: &str) -> Result<Place, String> {
        let equipped = lair::list(&self.config_dir, Location::Equipped).map_err(|e| e.to_string())?;
        let stashed = lair::list(&self.config_dir, Location::Inventory).map_err(|e| e.to_string())?;
        let (loc, name, replaces) = equip::place(&equipped, &stashed, file);
        Ok(Place { label: destination_label(loc, &name, replaces), loc, name })
    }

    /// Hands the checked deck f to lair, which puts it where place says.
    fn install_profile(&self, f: &File, place: &Place) -> Result<(), String> {
        lair::install_profile(&self.config_dir, place.loc, &place.name, &mut f.data.as_slice())
            .map_err(|e| e.to_string())
    }

    /// Clones a profile repository and walks the user through summoning
    /// every profile and spec file it contains.
    fn summon_from_git(&self, repo_url: &str) -> Result<(), String> {
        let q = summon::Quarantine::new().map_err(|e| e.to_string())?;
        println!("Cloning repository...");
        self.cloner.clone_repo(repo_url, &q.dir)?;

        // Check out and verify the pinned commit before any file is looked
        // at. Git's content addressing means one matching hash covers every
        // file in the tree.
        if !self.rev.is_empty() {
            self.cloner.checkout(&q.dir, &self.rev)?;
            let head = self.cloner.head(&q.dir)?;
            if !head.eq_ignore_ascii_case(&self.rev) {
                return Err(format!(
                    "commit MISMATCH\n  pinned {}\n  cloned {head}\nnothing was summoned",
                    self.rev.to_lowercase()
                ));
            }
            println!("✓ Verified commit: HEAD = {}…", head.chars().take(12).collect::<String>());
        }
        self.summon_from_dir(&q.dir, repo_url)
    }

    /// Summons the decks in a folder on disk, for authors who haven't
    /// published them; it reads the folder in place.
    fn summon_from_folder(&self, dir: &str) -> Result<(), String> {
        if !self.sha256.is_empty() || !self.rev.is_empty() {
            return Err("--sha256 and --rev verify downloads; a folder on disk has nothing to pin".into());
        }
        let root = std::path::absolute(dir).map_err(|e| e.to_string())?;
        let root = root.canonicalize().unwrap_or(root);
        // Inside the config dir, or around it, summon would copy decks onto themselves.
        if summon::is_path_within_base(&self.config_dir, &root) || summon::is_path_within_base(&root, &self.config_dir) {
            return Err(format!(
                "{} is or holds rako's config dir; summon from your profiles' own folder",
                root.display()
            ));
        }
        println!("\nYou are about to summon from a folder:");
        println!("  Source: {}", root.display());
        println!(
            "  Destination: {} (equipped; inventory/ once {MAX_EQUIPPED} are equipped)",
            self.config_dir.display()
        );
        self.summon_from_dir(&root, &root.to_string_lossy())
    }

    /// Offers every profile and spec at the top level of root, a clone or a
    /// local folder; source names root in messages.
    fn summon_from_dir(&self, root: &Path, source: &str) -> Result<(), String> {
        let (profile_files, spec_files) =
            summon::find_files(root).map_err(|e| format!("failed to search for files: {e}"))?;
        if profile_files.is_empty() && spec_files.is_empty() {
            return Err(format!("no .profile.toml or .spec.toml files found in {source}"));
        }
        print_found_files(&profile_files, &spec_files);

        let (mut summoned, mut skipped, mut cancelled) = (0, 0, 0);
        let mut tally = |o: Outcome| match o {
            Outcome::Summoned => summoned += 1,
            Outcome::Skipped => skipped += 1,
            Outcome::Cancelled => cancelled += 1,
            Outcome::Failed => {}
        };

        for src in &profile_files {
            tally(self.summon_repo_profile(src, root)?);
        }
        if !spec_files.is_empty() {
            match lair::make_specs(&self.config_dir) {
                Err(e) => println!("⚠️  Failed to create specs directory: {e}"),
                Ok(()) => {
                    println!("\nProcessing spec files...");
                    for src in &spec_files {
                        tally(self.summon_repo_spec(src));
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
            return Err(format!("no valid items found in {source} ({skipped} skipped)"));
        }
        log::info!(
            "Successfully summoned {summoned} item(s) from {source} (skipped: {skipped}, cancelled: {cancelled})"
        );
        Ok(())
    }

    /// Validates one profile from the repo, shows the user what summoning it
    /// would do (including its asset plan), and copies it plus its assets on
    /// confirmation. A copy failure after confirmation is fatal for the whole
    /// summon.
    fn summon_repo_profile(&self, src: &Path, root: &Path) -> Result<Outcome, String> {
        let dst_name = base(src);
        if let Err(e) = summon::validate_filename(&dst_name) {
            println!("⚠️  Skipping {}: {e}", quote(&dst_name));
            return Ok(Outcome::Skipped);
        }

        // Validate the content before copying.
        println!("\nValidating {dst_name}...");
        let f = match summon::read(src).and_then(validate_profile) {
            Ok(f) => f,
            Err(e) => {
                println!("⚠️  Skipping {dst_name}: {e}");
                return Ok(Outcome::Skipped);
            }
        };
        let assets = summon::profile_assets(&f.profile);
        let place = self.place_for(&dst_name)?;
        let src_dir = src.parent().unwrap_or(root);

        // Ask for confirmation (include the assets plan if any).
        let size = f.data.len();
        println!("  File: {dst_name}");
        println!("  Size: {size} bytes ({:.1} KB)", size as f64 / 1024.0);
        println!("  Destination: {}", place.label);
        let profile_name = place.name.trim_end_matches(".profile.toml").to_string();
        if !assets.is_empty() {
            print_assets_plan(&summon::plan_assets(root, src_dir, &assets), assets.len(), &profile_name);
        }
        if self.show
            && let Err(e) = print_commands(&f)
        {
            println!("⚠️  Skipping {dst_name}: {e}");
            return Ok(Outcome::Skipped);
        }

        if !self.ui.confirm(&format!("Summon {dst_name}?")) {
            println!("⊘ Cancelled: {dst_name}");
            return Ok(Outcome::Cancelled);
        }

        if lair::same_file(&self.config_dir, place.rel(), &f.path) {
            // The deck is a link to this very file: it is already in place.
            println!("✓ Already in place: {dst_name}");
        } else {
            self.install_profile(&f, &place).map_err(|e| format!("failed to copy {dst_name}: {e}"))?;
            println!("✓ Summoned: {dst_name}");
        }

        if !assets.is_empty() {
            let mut sink = Installer { config_dir: &self.config_dir, profile_name: &profile_name };
            let done = summon::copy_assets(root, src_dir, &assets, &mut sink);
            println!(
                "  Assets: copied={}, skipped={}, missing={}, total={:.1} MB",
                done.copied,
                done.skipped,
                done.missing,
                mb(done.bytes)
            );
            log::info!(
                "Assets for {dst_name}: copied={}, skipped={}, missing={}, bytes={}",
                done.copied,
                done.skipped,
                done.missing,
                done.bytes
            );
        }
        Ok(Outcome::Summoned)
    }

    /// Validates and copies one spec file on confirmation. Unlike profiles, a
    /// spec copy failure is reported and the summon continues.
    fn summon_repo_spec(&self, src: &Path) -> Outcome {
        let dst_name = base(src);
        if let Err(e) = glyph::check_name(&dst_name) {
            println!("⚠️  Skipping {}: file name {e}", quote(&dst_name));
            return Outcome::Skipped;
        }
        let f = match summon::read(src).and_then(|f| summon::validate_spec(&f).map(|()| f)) {
            Ok(f) => f,
            Err(e) => {
                println!("⚠️  Skipping {dst_name}: {e}");
                return Outcome::Skipped;
            }
        };

        println!("  File: {dst_name}");
        println!("  Size: {} bytes", f.data.len());
        println!("  Destination: {}", lair::specs_dir(&self.config_dir).display());
        if lair::exists(&self.config_dir, Path::new(lair::SPECS_DIR_NAME).join(&dst_name)) {
            println!("  ⚠️  Warning: Will overwrite existing file");
        }
        if !self.ui.confirm(&format!("Summon spec {dst_name}?")) {
            println!("⊘ Cancelled: {dst_name}");
            return Outcome::Cancelled;
        }
        if let Err(e) = lair::install_spec(&self.config_dir, &dst_name, &mut f.data.as_slice()) {
            println!("Failed to copy {dst_name}: {e}");
            return Outcome::Failed;
        }
        println!("✓ Summoned spec: {dst_name}");
        Outcome::Summoned
    }

    /// Downloads a single profile file from an HTTP/HTTPS URL, validates it,
    /// and installs it where place says.
    fn summon_from_http(&self, source: &str, place: &Place) -> Result<(), String> {
        // Download into a quarantine so validation happens before anything
        // lands in the config dir.
        let q = summon::Quarantine::new().map_err(|e| e.to_string())?;
        let temp_path = q.dir.join("download.toml");
        println!("Downloading from {source}...");
        self.downloader.download_file(source, &temp_path)?;
        let f = summon::read(&temp_path)?;

        // Verify the pin before the TOML parser ever touches the bytes: the
        // cheap check gates the risky one.
        if !self.sha256.is_empty() {
            println!("Verifying sha256...");
            summon::verify_sha256(&f.data, &self.sha256)?;
            println!("✓ sha256 verified");
        }

        println!("Validating profile...");
        let f = validate_profile(f).map_err(|e| format!("validation failed: {e}"))?;
        if self.show {
            print_commands(&f)?;
            if !self.ui.confirm(&format!("Summon {}?", place.name)) {
                return Err(CANCELLED.into());
            }
        }
        self.install_profile(&f, place).map_err(|e| format!("failed to finalize file: {e}"))?;
        println!("✓ Summoned: {}", place.name);
        log::info!("Successfully summoned profile: {} from {source}", place.name);
        Ok(())
    }
}

/// Where a summoned deck lands.
struct Place {
    loc: Location,
    /// The file's name there: an existing copy's spelling, else its own.
    name: String,
    /// The destination in words, for the prompt.
    label: String,
}

impl Place {
    /// The file's name inside the config dir.
    fn rel(&self) -> PathBuf {
        match self.loc {
            Location::Equipped => PathBuf::from(&self.name),
            _ => Path::new(lair::INVENTORY_DIR_NAME).join(&self.name),
        }
    }

    fn path(&self, config_dir: &Path) -> PathBuf {
        config_dir.join(self.rel())
    }
}

/// Says in words where a summoned deck lands: over the deck you already
/// have, equipped or stashed, or as a new deck: equipped, or in the inventory
/// once MAX_EQUIPPED are.
fn destination_label(loc: Location, name: &str, replaces: bool) -> String {
    match (replaces, loc) {
        (true, Location::Inventory) => format!("replaces {name} in the inventory"),
        (true, _) => format!("replaces your equipped {name}"),
        (false, Location::Inventory) => format!("inventory ({MAX_EQUIPPED} profiles are equipped)"),
        (false, _) => "equipped".to_string(),
    }
}

/// Says so when none of the usual SSH keys is set up.
fn warn_if_no_ssh_keys() {
    let Some(ssh_dir) = summon::missing_ssh_keys() else { return };
    println!("⚠️  Warning: No SSH keys found in {}", ssh_dir.display());
    println!("   For private repositories, you may need to:");
    println!("   1. Generate SSH keys: ssh-keygen -t ed25519 -C \"your_email@example.com\"");
    println!("   2. Add the public key to your Git hosting service (GitHub/GitLab/etc.)");
    println!("   3. Or use HTTPS URL instead: https://github.com/user/repo.git\n");
}

/// summon::validate_profile, saying so when the deck is unusually large.
fn validate_profile(f: File) -> Result<File, String> {
    if f.data.len() as u64 > summon::PROFILE_WARN_SIZE {
        println!("⚠️  Warning: Profile is unusually large ({} KB). Validating...", f.data.len() / 1024);
    }
    summon::validate_profile(f)
}

fn base(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Shows the user what the repository contains.
fn print_found_files(profile_files: &[PathBuf], spec_files: &[PathBuf]) {
    println!("\nFound {} file(s) in repository:", profile_files.len() + spec_files.len());
    let rows: Vec<Vec<String>> = profile_files
        .iter()
        .map(|p| vec![base(p), "profile".to_string()])
        .chain(spec_files.iter().map(|p| vec![base(p), "spec".to_string()]))
        .collect();
    table(&mut std::io::stdout(), &["File", "Type"], &rows);
    println!();
}

/// Puts each allowed asset into the profile's assets folder, through lair.
struct Installer<'a> {
    config_dir: &'a Path,
    profile_name: &'a str,
}

impl AssetSink for Installer<'_> {
    fn install(&mut self, rel: &Path, r: &mut dyn Read, executable: bool) -> Result<(), String> {
        lair::install_asset(self.config_dir, self.profile_name, rel, r, executable).map_err(|e| e.to_string())
    }

    fn large(&mut self, name: &str, size: u64, in_folder: bool) {
        let kind = if in_folder { "Large asset file" } else { "Large asset" };
        println!("  ⚠️  {kind}: {name} ({:.1} MB)", mb(size));
    }
}

/// Shows what the profile's declared assets would copy, so the user confirms
/// with the full picture.
fn print_assets_plan(plans: &[AssetPlan], declared: usize, profile_name: &str) {
    print!("{}", assets_plan_text(plans, declared, profile_name));
}

fn assets_plan_text(plans: &[AssetPlan], declared: usize, profile_name: &str) -> String {
    let mut out = format!("  Assets declared: {declared}\n");
    out.push_str(&format!("  Plan (destination under ~/.config/rako/assets/{profile_name}/):\n"));
    let (mut bytes, mut files, mut executable, mut missing, mut refused) = (0u64, 0, 0, 0, 0);
    for p in plans {
        let status = if p.is_dir { "dir" } else { "file" };
        let dest = Path::new("~/.config/rako/assets").join(profile_name).join(&p.dest_rel);
        let dest = dest.display();
        if p.refused {
            out.push_str(&format!("    - {} [refused: outside the repository]\n", p.asset_rel));
            refused += 1;
            continue;
        }
        if p.missing {
            out.push_str(&format!("    - {} ({status}) -> {dest} [missing]\n", p.asset_rel));
            missing += 1;
            continue;
        }
        let note = executable_note(p);
        if p.is_dir {
            out.push_str(&format!(
                "    - {} ({status}, {} files{note}, {:.1} MB) -> {dest}\n",
                p.asset_rel,
                p.file_count,
                mb(p.bytes)
            ));
        } else {
            out.push_str(&format!("    - {} ({status}{note}, {:.1} MB) -> {dest}\n", p.asset_rel, mb(p.bytes)));
        }
        bytes += p.bytes;
        files += p.file_count;
        executable += p.executable;
    }
    out.push_str(&format!(
        "  Assets summary: planned_files={files}, executable={executable}, planned_bytes={:.1} MB, missing={missing}, refused={refused}\n",
        mb(bytes)
    ));
    out.push_str(&format!(
        "  Note: No per-asset prompts. Missing and refused assets are skipped. Limits: {} files, total ≤ {} MB, per-file ≤ {} MB.\n",
        summon::ASSET_MAX_FILE_COUNT,
        summon::ASSET_MAX_TOTAL_BYTES / (1024 * 1024),
        summon::ASSET_MAX_FILE_BYTES / (1024 * 1024)
    ));
    out
}

/// Says how many of p's files arrive executable, if any.
fn executable_note(p: &AssetPlan) -> String {
    match (p.executable, p.is_dir) {
        (0, _) => String::new(),
        (n, true) => format!(", {n} executable"),
        (_, false) => ", executable".to_string(),
    }
}

/// Lists every command the checked deck f holds, as written and for every
/// platform, so the user reads them before confirming (--show).
fn print_commands(f: &File) -> Result<(), String> {
    print!("{}", commands_text(f)?);
    Ok(())
}

fn commands_text(f: &File) -> Result<String, String> {
    let cmds = f.commands()?;
    let mut out = String::new();
    if let Some(shell) = &f.profile.shell {
        out.push_str(&format!("  Shell: {}\n", visible(shell)));
    }
    out.push_str(&format!("  Commands ({}), as written:\n", cmds.len()));
    for c in cmds {
        let mut place = c.cell.clone();
        if !c.item.is_empty() {
            place.push_str(&format!(" › {}", c.item));
        }
        if !c.platform.is_empty() {
            place.push_str(&format!(" [{}]", c.platform));
        }
        out.push_str(&format!("    {}\n", visible(&place)));
        for line in visible(&c.text).split('\n') {
            out.push_str(&format!("      {line}\n"));
        }
    }
    Ok(out)
}

/// Escapes what a terminal would not show as itself (control characters such
/// as ESC or carriage return, direction overrides, odd spaces), so a deck
/// cannot hide part of a command from the reader. Line breaks and tabs stay.
fn visible(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\n' || c == '\t' || is_print(c) {
            out.push(c);
        } else {
            let q = quote(&c.to_string());
            out.push_str(&q[1..q.len() - 1]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::lair::testdir::{DECK, TestDir};

    /// Answers every prompt the same way and remembers what was asked.
    struct FakeUi {
        answer: bool,
        asked: Rc<RefCell<Vec<String>>>,
    }

    impl Ui for FakeUi {
        fn confirm(&self, prompt: &str) -> bool {
            self.asked.borrow_mut().push(prompt.to_string());
            self.answer
        }
    }

    /// "Downloads" fixed bytes.
    struct FakeDownloader(Vec<u8>);

    impl FileDownloader for FakeDownloader {
        fn download_file(&self, _: &str, dest_path: &Path) -> Result<(), String> {
            std::fs::write(dest_path, &self.0).map_err(|e| e.to_string())
        }
    }

    /// "Clones" by copying a folder's top-level files; its HEAD is fixed.
    struct FakeCloner {
        from: PathBuf,
        head: String,
    }

    impl RepoCloner for FakeCloner {
        fn clone_repo(&self, _: &str, dest_dir: &Path) -> Result<(), String> {
            for entry in std::fs::read_dir(&self.from).unwrap().flatten() {
                std::fs::copy(entry.path(), dest_dir.join(entry.file_name())).unwrap();
            }
            Ok(())
        }

        fn check_git_available(&self) -> Result<(), String> {
            Ok(())
        }

        fn checkout(&self, _: &Path, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn head(&self, _: &Path) -> Result<String, String> {
            Ok(self.head.clone())
        }
    }

    struct World {
        tmp: TestDir,
        asked: Rc<RefCell<Vec<String>>>,
    }

    impl World {
        fn new() -> World {
            let tmp = TestDir::new();
            tmp.mkdir("rako");
            tmp.mkdir("repo");
            World { tmp, asked: Rc::default() }
        }

        fn cfg(&self) -> PathBuf {
            self.tmp.join("rako")
        }

        fn summoner(&self, answer: bool, download: &str) -> Summoner {
            Summoner {
                config_dir: self.cfg(),
                downloader: Box::new(FakeDownloader(download.as_bytes().to_vec())),
                cloner: Box::new(FakeCloner { from: self.tmp.join("repo"), head: "a".repeat(40) }),
                ui: Box::new(FakeUi { answer, asked: self.asked.clone() }),
                sha256: String::new(),
                rev: String::new(),
                show: false,
            }
        }

        fn repo(&self) -> String {
            self.tmp.join("repo").to_string_lossy().into_owned()
        }
    }

    const HTTPS: &str = "https://example.com/decks/git.profile.toml";

    #[test]
    fn http_summon_equips_a_new_deck() {
        let w = World::new();
        w.summoner(true, DECK).summon(HTTPS).unwrap();
        assert_eq!(w.tmp.read("rako/git.profile.toml"), DECK);
        assert_eq!(*w.asked.borrow(), ["Proceed with download?"]);
        assert!(w.cfg().join("inventory").is_dir());
    }

    // A deck replaces the copy you already have, wherever it is, keeping
    // that copy's spelling; once nine are equipped a new one waits in the
    // inventory.
    #[test]
    fn a_summoned_deck_lands_where_place_says() {
        let w = World::new();
        w.tmp.write("rako/inventory/Git.profile.toml", "old");
        w.summoner(true, DECK).summon(HTTPS).unwrap();
        assert_eq!(w.tmp.read("rako/inventory/Git.profile.toml"), DECK);
        assert!(!w.cfg().join("git.profile.toml").exists());

        let w = World::new();
        for i in 0..9 {
            w.tmp.write(&format!("rako/d{i}.profile.toml"), DECK);
        }
        let s = w.summoner(true, DECK);
        assert_eq!(s.place_for("git.profile.toml").unwrap().label, "inventory (9 profiles are equipped)");
        s.summon(HTTPS).unwrap();
        assert!(w.cfg().join("inventory/git.profile.toml").exists());
        assert_eq!(s.place_for("d3.profile.toml").unwrap().label, "replaces your equipped d3.profile.toml");
    }

    #[test]
    fn nothing_lands_when_the_user_declines_or_the_deck_is_invalid() {
        let w = World::new();
        assert_eq!(w.summoner(false, DECK).summon(HTTPS).unwrap_err(), CANCELLED);
        let err = w.summoner(true, "x = [").summon(HTTPS).unwrap_err();
        assert!(err.starts_with("validation failed: invalid TOML format"), "{err}");
        let err = w.summoner(true, "x = 1\ny = 1\n").summon(HTTPS).unwrap_err();
        assert!(err.contains("needs at least one command"), "{err}");
        assert!(!w.cfg().join("git.profile.toml").exists());
    }

    // The pin is verified before the TOML parser ever touches the bytes.
    #[test]
    fn sha256_pins_a_download() {
        use sha2::{Digest, Sha256};
        let w = World::new();
        let mut s = w.summoner(true, DECK);
        s.sha256 = "0".repeat(64);
        assert!(s.summon(HTTPS).unwrap_err().starts_with("sha256 MISMATCH"));
        assert!(!w.cfg().join("git.profile.toml").exists());

        s.sha256 = hex::encode(Sha256::digest(DECK.as_bytes())).to_uppercase();
        s.summon(HTTPS).unwrap();
        assert!(w.cfg().join("git.profile.toml").exists());
    }

    // An unencrypted address must be pinned; each pin belongs to one kind of
    // source; a folder has nothing to pin.
    #[test]
    fn pins_and_sources_must_fit() {
        let w = World::new();
        let pinned = |sha: &str, rev: &str| {
            let mut s = w.summoner(true, DECK);
            (s.sha256, s.rev) = (sha.to_string(), rev.to_string());
            s
        };
        let (sha, rev) = ("a".repeat(64), "a".repeat(40));
        let err = pinned("", "").summon("http://example.com/git.profile.toml").unwrap_err();
        assert!(err.contains("is not encrypted") && err.contains("--sha256"), "{err}");
        pinned(&hex::encode(<sha2::Sha256 as sha2::Digest>::digest(DECK.as_bytes())), "")
            .summon("http://example.com/git.profile.toml")
            .unwrap();
        assert!(pinned("", &rev).summon(HTTPS).unwrap_err().starts_with("--rev pins git clones"));

        let err = pinned("", "").summon("git://example.com/r.git").unwrap_err();
        assert!(err.contains("is not encrypted") && err.contains("--rev"), "{err}");
        assert!(pinned(&sha, "").summon("https://example.com/r.git").unwrap_err().starts_with("--sha256 pins single-file"));
        assert!(pinned("", "").summon("ext::sh -c x.git").unwrap_err().contains("rako clones only"));
        assert!(pinned(&sha, "").summon(&w.repo()).unwrap_err().starts_with("--sha256 and --rev verify downloads"));
        assert!(w.asked.borrow().len() == 1, "only the pinned download asked: {:?}", w.asked.borrow());
    }

    #[test]
    fn a_download_without_a_deck_name_becomes_personal() {
        let w = World::new();
        w.summoner(true, DECK).summon("https://example.com/raw/abcdef").unwrap();
        assert!(w.cfg().join("personal.profile.toml").exists());
    }

    #[test]
    fn git_summon_offers_every_top_level_file() {
        let w = World::new();
        w.tmp.write("repo/a.profile.toml", DECK);
        w.tmp.write("repo/b.profile.toml", DECK);
        w.tmp.write("repo/bad.profile.toml", "x = [");
        w.tmp.write("repo/dev.spec.toml", "profiles = [\"a\"]\n");
        w.tmp.write("repo/broken.spec.toml", "x = 1\n");
        w.summoner(true, "").summon("https://example.com/r.git").unwrap();
        assert!(w.cfg().join("a.profile.toml").exists() && w.cfg().join("b.profile.toml").exists());
        assert!(!w.cfg().join("bad.profile.toml").exists());
        assert!(w.cfg().join("specs/dev.spec.toml").exists() && !w.cfg().join("specs/broken.spec.toml").exists());
        assert_eq!(
            *w.asked.borrow(),
            ["Proceed with cloning?", "Summon a.profile.toml?", "Summon b.profile.toml?", "Summon spec dev.spec.toml?"]
        );
    }

    #[test]
    fn the_pinned_commit_is_verified_before_any_file_is_looked_at() {
        let w = World::new();
        w.tmp.write("repo/a.profile.toml", DECK);
        let mut s = w.summoner(true, "");
        s.rev = "b".repeat(40);
        let err = s.summon("https://example.com/r.git").unwrap_err();
        assert!(err.starts_with("commit MISMATCH\n  pinned bbbb"), "{err}");
        assert!(!w.cfg().join("a.profile.toml").exists());
        s.rev = "A".repeat(40);
        s.summon("https://example.com/r.git").unwrap();
        assert!(w.cfg().join("a.profile.toml").exists());
    }

    #[test]
    fn folder_summon_copies_decks_and_their_assets() {
        let w = World::new();
        let deck = format!("assets = [\"run.sh\", \"../outside.txt\", \"gone.txt\"]\n{DECK}");
        w.tmp.write("repo/tool.profile.toml", &deck);
        w.tmp.write("repo/run.sh", "#!/bin/sh\n");
        w.tmp.write("outside.txt", "secret");
        w.summoner(true, "").summon(&w.repo()).unwrap();
        assert_eq!(w.tmp.read("rako/tool.profile.toml"), deck);
        assert_eq!(w.tmp.read("rako/assets/tool/run.sh"), "#!/bin/sh\n");
        assert_eq!(std::fs::read_dir(w.cfg().join("assets/tool")).unwrap().count(), 1, "nothing from outside the folder");
        assert_eq!(*w.asked.borrow(), ["Summon tool.profile.toml?"], "a folder is not asked about as a whole");
    }

    #[test]
    fn folder_summon_refuses_the_config_dir_and_empty_folders() {
        let w = World::new();
        let err = w.summoner(true, "").summon(&w.repo()).unwrap_err();
        assert!(err.starts_with("no .profile.toml or .spec.toml files found in"), "{err}");

        w.tmp.write("rako/inventory/x.profile.toml", DECK);
        for inside in ["rako", "rako/inventory", "."] {
            let dir = w.tmp.join(inside).to_string_lossy().into_owned();
            let err = w.summoner(true, "").summon(&dir).unwrap_err();
            assert!(err.contains("is or holds rako's config dir"), "{inside}: {err}");
        }
    }

    #[test]
    fn declining_every_file_is_an_error_and_bad_names_are_skipped() {
        let w = World::new();
        w.tmp.write("repo/a.profile.toml", DECK);
        w.tmp.write("repo/odd\u{200d}.profile.toml", DECK);
        let err = w.summoner(false, "").summon(&w.repo()).unwrap_err();
        assert_eq!(err, "no items summoned (all cancelled by user)");
        assert_eq!(*w.asked.borrow(), ["Summon a.profile.toml?"]);
    }

    // The deck is a link to the very file being summoned: it is in place.
    #[cfg(unix)]
    #[test]
    fn a_deck_linked_to_its_source_stays_a_link() {
        let w = World::new();
        let src = w.tmp.write("repo/a.profile.toml", DECK);
        std::os::unix::fs::symlink(&src, w.cfg().join("a.profile.toml")).unwrap();
        w.summoner(true, "").summon(&w.repo()).unwrap();
        assert!(std::fs::symlink_metadata(w.cfg().join("a.profile.toml")).unwrap().file_type().is_symlink());
    }

    // --show: a deck cannot hide part of a command from the reader.
    #[test]
    fn show_lists_every_command_with_its_odd_characters_visible() {
        let deck = "x = 1\ny = 1\nshell = \"fish\"\n[[commands]]\nname = \"Up\"\ncommand = { macos = \"brew upgrade\", linux_arch = \"pacman -Syu\" }\n[[commands]]\nname = \"F\"\n[[commands.items]]\nname = \"two\"\ncommand = \"echo a\\necho b\\u00a0c\"\n";
        let f = summon::validate_profile(File { data: deck.as_bytes().to_vec(), ..File::default() }).unwrap();
        assert_eq!(
            commands_text(&f).unwrap(),
            "  Shell: fish\n  Commands (3), as written:\n    Up [linux_arch]\n      pacman -Syu\n    Up [macos]\n      brew upgrade\n    F › two\n      echo a\n      echo b\\u00a0c\n"
        );
        assert_eq!(visible("a\x1b[2Jb\rc\u{202e}d\te"), "a\\x1b[2Jb\\rc\\u202ed\te");
    }

    #[test]
    fn the_asset_plan_tells_refused_missing_and_executable_apart() {
        let plan = |rel: &str| AssetPlan { asset_rel: rel.into(), dest_rel: rel.into(), ..AssetPlan::default() };
        let plans = [
            AssetPlan { file_count: 1, bytes: 1024 * 1024, executable: 1, ..plan("run.sh") },
            AssetPlan { is_dir: true, file_count: 3, bytes: 512 * 1024, executable: 2, ..plan("scripts") },
            AssetPlan { missing: true, ..plan("gone.txt") },
            AssetPlan { refused: true, ..plan("../x") },
        ];
        let text = assets_plan_text(&plans, 4, "tool");
        for want in [
            "  Assets declared: 4\n  Plan (destination under ~/.config/rako/assets/tool/):\n",
            "    - run.sh (file, executable, 1.0 MB) -> ~/.config/rako/assets/tool/run.sh\n",
            "    - scripts (dir, 3 files, 2 executable, 0.5 MB) -> ~/.config/rako/assets/tool/scripts\n",
            "    - gone.txt (file) -> ~/.config/rako/assets/tool/gone.txt [missing]\n",
            "    - ../x [refused: outside the repository]\n",
            "  Assets summary: planned_files=4, executable=3, planned_bytes=1.5 MB, missing=1, refused=1\n",
            "Limits: 500 files, total ≤ 50 MB, per-file ≤ 5 MB.\n",
        ] {
            assert!(text.contains(want), "missing {want:?} in:\n{text}");
        }
    }
}
