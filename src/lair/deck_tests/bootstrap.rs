//! drako's bootstrap_test.go.

use std::collections::HashSet;

use super::platform::{chain, decode_on, keys, shipped};

/// Every Linux key a shipped deck carries texts for. Not freebsd: shipped
/// decks carry no freebsd texts until they are tested there.
const LINUX_TARGETS: &[&str] = &[
    "linux_debian", "linux_arch", "linux_fedora", "linux_suse", "linux_void",
    "linux_nixos", "linux_alpine", "linux_termux", "linux_immutable", "linux_generic",
];

fn with(extra: &[&'static str]) -> Vec<&'static str> {
    [LINUX_TARGETS, extra].concat()
}

// The embedded core deck must fully resolve on every platform rako ships
// variants for: each cell either runs something or opens a folder whose items
// all run something. A "[no command variant …]" note in any description
// means a platform was forgotten in bootstrap/core.profile.toml.
#[test]
fn embedded_core_deck_resolves_everywhere() {
    check_deck_resolves(
        "core.profile.toml",
        &with(&["macos", "windows"]),
        &["🔄 System Update", "Clean Packages", "Install common tools", "Install micro", "Install Flatpak"],
    );
}

// ssh-101 is Linux-first, with no macOS or Windows texts; on Linux it must
// resolve as fully as the core deck.
#[test]
fn embedded_ssh_deck_resolves_on_linux() {
    check_deck_resolves(
        "inventory/ssh-101.profile.toml",
        LINUX_TARGETS,
        &["Install Server", "Install Client Tools", "Install Fail2ban"],
    );
}

// jukebox carries macOS texts but no Windows ones.
#[test]
fn embedded_jukebox_deck_resolves() {
    check_deck_resolves(
        "inventory/jukebox.profile.toml",
        &with(&["macos"]),
        &["🧰 Install cliamp", "🔌 No sound?", "🧩 Extras"],
    );
}

// distrobox says on macOS and Windows that it is Linux-only.
#[test]
fn embedded_distrobox_deck_resolves_everywhere() {
    check_deck_resolves("inventory/distrobox.profile.toml", &with(&["macos", "windows"]), &["🧰 Install", "🚨 Uninstall"]);
}

/// Decodes the embedded deck at rel for each target. Install cells name their
/// package manager, so an unknown distro (linux_generic) gets none of them:
/// rako says "no command" instead of guessing. Every other cell must run
/// something everywhere.
fn check_deck_resolves(rel: &str, targets: &[&str], installs: &[&str]) {
    let installs: HashSet<&str> = installs.iter().copied().collect();
    let deck = shipped(rel);
    let mut errors = Vec::new();
    for &target in targets {
        let on = match target {
            "linux_immutable" => keys(&[target, "linux_generic"]), // on an unknown base
            _ => chain(target),
        };
        let p = decode_on(deck, &on);
        assert!(!p.commands.is_empty(), "{rel} decoded to zero commands");
        let mut check = |name: &str, command: &str, description: &str| {
            let name = name.trim();
            let unresolved = description.contains("no command variant");
            if target == "linux_generic" && installs.contains(name) {
                if !unresolved || !command.trim().is_empty() {
                    errors.push(format!("{name:?} resolves on an unknown distro; an install cell must not guess"));
                }
                return;
            }
            if unresolved || command.trim().is_empty() {
                errors.push(format!("{name:?} has no command on {target}"));
            }
        };
        for c in &p.commands {
            if c.items.is_empty() {
                check(&c.name, &c.command, &c.description);
            }
            for it in &c.items {
                check(&it.name, &it.command, &it.description);
            }
        }
    }
    assert!(errors.is_empty(), "{rel}:\n{}", errors.join("\n"));
}
