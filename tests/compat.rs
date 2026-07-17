//! Conformance corpus: every deck drako ships must parse and validate with
//! rako's decoder, for every platform target. Runs against the drako
//! reference checkout when present (it is gitignored, dev machines only).

use std::path::PathBuf;

use rako::config::{check, de, platform};

fn corpus_files() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("drako/internal/config/bootstrap");
    if !root.is_dir() {
        return Vec::new();
    }
    let mut files = Vec::new();
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.to_string_lossy().ends_with(".profile.toml") {
                files.push(path);
            }
        }
    }
    files
}

#[test]
fn drako_shipped_decks_parse_for_every_target() {
    let files = corpus_files();
    if files.is_empty() {
        eprintln!("drako reference checkout not found; corpus test skipped");
        return;
    }
    assert!(files.len() >= 4, "expected core + inventory decks, found {files:?}");
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        for target in platform::VARIANT_KEYS {
            let p = de::parse_profile(&text, target)
                .unwrap_or_else(|e| panic!("{} failed for {target}: {e}", file.display()));
            assert!((1..=9).contains(&p.x), "{}: x={}", file.display(), p.x);
            assert!((1..=9).contains(&p.y), "{}: y={}", file.display(), p.y);
            assert!(!p.commands.is_empty(), "{}: no commands", file.display());
        }
    }
}

#[test]
fn drako_shipped_decks_pass_check() {
    let files = corpus_files();
    if files.is_empty() {
        eprintln!("drako reference checkout not found; corpus test skipped");
        return;
    }
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let errors: Vec<_> = check::check_profile(&text)
            .into_iter()
            .filter(|f| f.level == check::Level::Error)
            .collect();
        assert!(errors.is_empty(), "{}: {errors:?}", file.display());
    }
}

#[test]
fn core_deck_resolves_commands_on_this_machine() {
    let core = corpus_files().into_iter().find(|p| p.ends_with("core.profile.toml"));
    let Some(core) = core else {
        eprintln!("drako reference checkout not found; corpus test skipped");
        return;
    };
    let text = std::fs::read_to_string(core).unwrap();
    let target = platform::detect_runtime_target();
    let p = de::parse_profile(&text, &target).unwrap();
    // The core deck is a variant deck: on any supported platform at least one
    // cell must resolve to a non-empty command.
    assert!(
        p.commands.iter().any(|c| !c.command.is_empty() || !c.items.is_empty()),
        "core deck resolved to nothing on {target}"
    );
}
