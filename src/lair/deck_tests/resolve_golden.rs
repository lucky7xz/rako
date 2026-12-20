//! drako's resolve_golden_test.go, with its golden in testdata/resolve.golden.

use std::fmt::Write;

use super::platform::decode_on;
use crate::lair::bootstrap::shipped_files;
use crate::profile::File;
use crate::tomlx::{self, Table, Value};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/lair/testdata/resolve.golden");

/// Every chain host can hand the loader today, written out by hand: the
/// golden pins resolution, so it must not follow the code it pins.
const GOLDEN_CHAINS: &[&[&str]] = &[
    &["linux_debian", "linux_generic"], &["linux_arch", "linux_generic"],
    &["linux_fedora", "linux_generic"], &["linux_suse", "linux_generic"],
    &["linux_void", "linux_generic"], &["linux_nixos", "linux_generic"],
    &["linux_alpine", "linux_generic"], &["linux_termux", "linux_generic"],
    &["linux_generic"],
    &["linux_immutable", "linux_debian", "linux_generic"], &["linux_immutable", "linux_arch", "linux_generic"],
    &["linux_immutable", "linux_fedora", "linux_generic"], &["linux_immutable", "linux_suse", "linux_generic"],
    &["linux_immutable", "linux_void", "linux_generic"], &["linux_immutable", "linux_nixos", "linux_generic"],
    &["linux_immutable", "linux_alpine", "linux_generic"],
    &["linux_immutable", "linux_generic"],
    &["macos"], &["windows"], &["freebsd"],
];

fn short(key: &str) -> &str {
    match key {
        "linux_debian" => "deb",
        "linux_arch" => "arch",
        "linux_fedora" => "fed",
        "linux_suse" => "suse",
        "linux_void" => "void",
        "linux_nixos" => "nix",
        "linux_alpine" => "alp",
        "linux_termux" => "tmx",
        "freebsd" => "bsd",
        "linux_immutable" => "imm",
        "linux_generic" => "gen",
        "macos" => "mac",
        "windows" => "win",
        other => other,
    }
}

/// Reports whether chain i starts a new group of columns: plain Linux, then
/// immutable, then the other OSes.
fn new_group(i: usize) -> bool {
    let group = |chain: &[&str]| match chain[0] {
        "linux_immutable" => "immutable",
        "macos" | "windows" | "freebsd" => "os",
        _ => "linux",
    };
    i > 0 && group(GOLDEN_CHAINS[i]) != group(GOLDEN_CHAINS[i - 1])
}

// Pins which platform key every command text of every shipped deck lands on,
// under every chain. A change to detection, chains or pick shows up as a diff
// of testdata/resolve.golden; one made on purpose is accepted with
// RAKO_UPDATE_GOLDEN=1.
#[test]
fn resolution_golden() {
    let mut decks: Vec<(&str, &[u8])> = shipped_files().filter(|(rel, _)| rel.ends_with(".profile.toml")).collect();
    // As drako globs them: the config root's, then inventory's, each sorted.
    decks.sort_by_key(|(rel, _)| (rel.contains('/'), *rel));
    assert!(!decks.is_empty(), "no shipped decks found");

    let mut b = String::new();
    b.push_str("# Which platform key each command text of a shipped deck resolves to, per chain.\n");
    b.push_str("# Regenerate: RAKO_UPDATE_GOLDEN=1 cargo test resolution_golden\n");
    b.push_str("# Value: the key whose text runs; - = no command. Plain strings are only counted.\n");
    b.push_str("# Chains: each key alone; i+ = linux_immutable in front of it.\n");
    let mut header = String::from("#\n#        ");
    for (i, chain) in GOLDEN_CHAINS.iter().enumerate() {
        if new_group(i) {
            header.push_str("| ");
        }
        let label = match chain[0] {
            "linux_immutable" => format!("i+{}", short(chain[1])),
            first => short(first).to_string(),
        };
        let _ = write!(header, "{label:<7}");
    }
    b.push_str(header.trim_end_matches(' '));
    b.push('\n');
    for (rel, raw) in decks {
        write_deck_golden(&mut b, rel, raw);
    }

    if std::env::var_os("RAKO_UPDATE_GOLDEN").is_some() {
        std::fs::write(GOLDEN, &b).unwrap();
        return;
    }
    let want = std::fs::read_to_string(GOLDEN).unwrap_or_else(|e| panic!("{e} (run with RAKO_UPDATE_GOLDEN=1 to create it)"));
    let (gl, wl): (Vec<&str>, Vec<&str>) = (b.split('\n').collect(), want.split('\n').collect());
    for i in 0..gl.len().max(wl.len()) {
        let (g, w) = (gl.get(i).copied().unwrap_or(""), wl.get(i).copied().unwrap_or(""));
        assert_eq!(g, w, "resolution changed at {GOLDEN} line {} (intended? rerun with RAKO_UPDATE_GOLDEN=1 and review the diff)", i + 1);
    }
}

/// Writes one row per variant table in the deck: its address, the key it
/// lands on under each chain, and its name.
fn write_deck_golden(b: &mut String, name: &str, raw: &[u8]) {
    let doc = tomlx::parse(raw).unwrap_or_else(|e| panic!("{name}: {e}"));
    let written = tomlx::tables(doc.get("commands"));
    let resolved: Vec<File> = GOLDEN_CHAINS
        .iter()
        .map(|chain| {
            let chain: Vec<String> = chain.iter().map(|k| k.to_string()).collect();
            let pf = decode_on(raw, &chain);
            assert_eq!(pf.commands.len(), written.len(), "{name}: cells decoded vs written");
            pf
        })
        .collect();

    let (mut rows, mut tables, mut plain) = (Vec::new(), 0, 0);
    let mut row = |addr: String, cell_name: &str, variants: Option<&Value>, text: &dyn Fn(usize) -> String| match variants {
        Some(Value::String(_)) => plain += 1,
        Some(Value::Table(v)) => {
            tables += 1;
            let mut r = format!("  {addr:<6} ");
            for (i, chain) in GOLDEN_CHAINS.iter().enumerate() {
                if new_group(i) {
                    r.push_str("| ");
                }
                let _ = write!(r, "{:<7}", landed_on(v, chain, &text(i)));
            }
            r.push_str(cell_name.trim());
            rows.push(r.trim_end_matches(' ').to_string());
        }
        _ => {}
    };
    for (c, w) in written.iter().enumerate() {
        let cell = &resolved[0].commands[c];
        row(cell.address(), &cell.name, w.get("command"), &|i| resolved[i].commands[c].command.clone());
        for (n, item) in tomlx::tables(w.get("items")).iter().enumerate() {
            row(cell.item_address(n + 1), &cell.items[n].name, item.get("command"), &|i| {
                resolved[i].commands[c].items[n].command.clone()
            });
        }
    }
    let _ = write!(b, "\n{name}: {tables} variant tables, {plain} plain\n");
    for r in rows {
        b.push_str(&r);
        b.push('\n');
    }
}

/// Names the key whose text was picked: the first key of the chain that
/// holds it. Keys with identical text are told apart by chain order alone;
/// that is enough, since they run the same thing.
fn landed_on(variants: &Table, chain: &[&str], text: &str) -> String {
    if text.is_empty() {
        return "-".to_string();
    }
    let holds = |k: &str| matches!(variants.get(k), Some(Value::String(s)) if s == text);
    if let Some(k) = chain.iter().find(|k| holds(k)) {
        return short(k).to_string();
    }
    let mut keys: Vec<&str> = variants.keys().filter(|k| holds(k)).map(|k| short(k)).collect();
    if keys.is_empty() {
        return "?".to_string();
    }
    keys.sort_unstable();
    keys.join("|")
}
