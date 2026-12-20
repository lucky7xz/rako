//! drako's immutable_test.go.

use super::platform::{chain, decode_on, keys, shipped};

// The immutable key is an override, not a replacement: cells that install
// something get brew, everything else still answers from the base distro.
#[test]
fn immutable_overrides_only_what_it_defines() {
    let p = decode_on(
        br#"
x = 1
y = 1
[[commands]]
name = "Packages"
col = "a"
row = 0
command = { linux_immutable = "brew install x", linux_arch = "pacman -S x" }
[[commands]]
name = "Not packages"
col = "b"
row = 0
command = { linux_arch = "arch-only", linux_generic = "generic" }
[[commands]]
name = "Generic only"
col = "c"
row = 0
command = { linux_generic = "generic" }
"#,
        &keys(&["linux_immutable", "linux_arch", "linux_generic"]),
    );
    for (c, want) in p.commands.iter().zip(["brew install x", "arch-only", "generic"]) {
        assert_eq!(c.command, want, "{}", c.name);
    }
}

// A mutable Arch box must never pick up an immutable variant.
#[test]
fn non_immutable_ignores_immutable_variant() {
    let p = decode_on(
        br#"
x = 1
y = 1
[[commands]]
name = "Packages"
col = "a"
row = 0
command = { linux_immutable = "brew install x", linux_arch = "pacman -S x" }
"#,
        &chain("linux_arch"),
    );
    assert_eq!(p.commands[0].command, "pacman -S x", "want the arch variant");
}

// On an image-managed host the distro's package manager is not how software
// gets installed, so no resolved command may reach for one — including via
// the linux_generic probe, which would find the base distro's manager.
#[test]
fn core_deck_never_uses_a_system_package_manager_when_immutable() {
    // A Steam Deck: immutable, Arch underneath.
    let p = decode_on(shipped("core.profile.toml"), &keys(&["linux_immutable", "linux_arch", "linux_generic"]));
    let managers = ["apt", "dnf", "pacman", "zypper", "xbps", "rpm-ostree"];
    let mut brew_cells = 0;
    let mut check = |name: &str, cmd: &str| {
        if !cmd.contains("brew") {
            return; // not a package cell on this platform
        }
        brew_cells += 1;
        for pm in managers {
            assert!(!cmd.contains(pm), "{name}: reaches for {pm} on an immutable host:\n{cmd}");
        }
    };
    for c in &p.commands {
        check(&c.name, &c.command);
        for item in &c.items {
            check(&format!("{} > {}", c.name, item.name), &item.command);
        }
    }
    // Guard the guard: without this the test would pass on a deck that had
    // lost its brew variants entirely.
    assert!(brew_cells >= 4, "found {brew_cells} brew-backed cells, want at least 4");
}
