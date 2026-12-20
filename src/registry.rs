//! Every key rako knows, one keyset per leg: its name, how a machine is found
//! to have it, and the key to try after it. Decks, check, detection and
//! resolution all read it; none keeps a list of its own.

/// Groups of platform keys. A distro key names a Linux family and its native
/// package manager; an OS key names an operating system as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Distro,
    Os,
}

/// One value on a leg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// As decks write it: "linux_debian".
    pub name: &'static str,
    pub group: Group,
    /// The /etc/os-release ids that select it, matched by prefix.
    pub ids: &'static [&'static str],
    /// Its native package manager, looked for on PATH (see PROBE_ORDER).
    pub probe: &'static str,
    /// An environment variable set only on such a machine.
    pub env: &'static str,
    /// The key to try after it; "" ends the chain.
    pub next: &'static str,
}

/// All keys of one leg.
pub type Keyset = &'static [Key];

const fn os(name: &'static str) -> Key {
    Key { name, group: Group::Os, ids: &[], probe: "", env: "", next: "" }
}

const fn distro(name: &'static str, ids: &'static [&'static str], probe: &'static str) -> Key {
    Key { name, group: Group::Distro, ids, probe, env: "", next: "linux_generic" }
}

/// The platform keyset, sorted by name. Detection tries distro keys in this
/// order. linux_immutable has no ids: host finds it from the filesystem and
/// puts it in front of the chain. linux_termux has none either: Termux has no
/// os-release, and says so in its environment.
pub const PLATFORM: Keyset = &[
    os("freebsd"),
    distro("linux_alpine", &["alpine"], "apk"),
    distro("linux_arch", &["arch", "manjaro", "endeavouros", "cachy", "garuda", "omarchy"], "pacman"),
    distro("linux_debian", &["debian", "ubuntu", "pop", "mint", "kali", "mx", "zorin", "elementary", "neon"], "apt"),
    distro("linux_fedora", &["fedora", "rhel", "centos", "nobara"], "dnf"),
    os("linux_generic"),
    Key { name: "linux_immutable", group: Group::Distro, ids: &[], probe: "", env: "", next: "" },
    distro("linux_nixos", &["nixos"], ""),
    distro("linux_suse", &["suse", "opensuse", "sles"], "zypper"),
    Key { env: "TERMUX_VERSION", ..distro("linux_termux", &[], "") },
    distro("linux_void", &["void"], "xbps-install"),
    os("macos"),
    os("windows"),
];

/// The order host looks for native package managers on PATH, most common
/// first, when os-release names no family. brew and nix are add-ons on any
/// distro, never probed: no key means "brew", and linux_nixos texts assume
/// NixOS's own config.
pub const PROBE_ORDER: &[&str] = &["linux_debian", "linux_fedora", "linux_arch", "linux_suse", "linux_void", "linux_alpine"];

/// The keyset's names, in its order.
pub fn names(ks: Keyset) -> Vec<&'static str> {
    ks.iter().map(|k| k.name).collect()
}

/// The key called name.
pub fn find(ks: Keyset, name: &str) -> Option<&'static Key> {
    ks.iter().find(|k| k.name == name)
}

/// name, then each next in turn: the keys to try, most specific first. A name
/// the keyset lacks is a chain of its own.
pub fn chain(ks: Keyset, name: &str) -> Vec<String> {
    let mut chain = vec![name.to_string()];
    let mut key = find(ks, name);
    while let Some(k) = key.filter(|k| !k.next.is_empty()) {
        chain.push(k.next.to_string());
        if chain.len() > ks.len() {
            break; // a loop in the nexts; the registry test refuses one
        }
        key = find(ks, k.next);
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distinct(names: &[impl AsRef<str>]) -> bool {
        let mut seen: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
        seen.sort_unstable();
        seen.dedup();
        seen.len() == names.len()
    }

    // Sorted by name: detection tries distro keys in registry order, and check
    // lists the known keys in it.
    #[test]
    fn platform_is_sorted() {
        let names = names(PLATFORM);
        assert!(names.is_sorted(), "PLATFORM is not sorted by name: {names:?}");
        assert!(distinct(&names), "PLATFORM names a key twice: {names:?}");
    }

    // Every next names a key of the set, and every chain ends.
    #[test]
    fn platform_chains_end() {
        for k in PLATFORM {
            if !k.next.is_empty() {
                assert!(find(PLATFORM, k.next).is_some(), "{}: next {:?} is not a key", k.name, k.next);
            }
            let chain = chain(PLATFORM, k.name);
            assert!(distinct(&chain) && chain.len() <= PLATFORM.len(), "{}: chain {chain:?} loops", k.name);
        }
    }

    // Only distro keys are found from os-release.
    #[test]
    fn platform_groups() {
        for k in PLATFORM {
            assert!(!(k.group == Group::Os && !k.ids.is_empty()), "{}: an OS key has os-release ids", k.name);
        }
    }

    // PROBE_ORDER names exactly the keys that have a probe.
    #[test]
    fn probe_order() {
        for name in PROBE_ORDER {
            assert!(find(PLATFORM, name).is_some_and(|k| !k.probe.is_empty()), "PROBE_ORDER names {name:?}, which has no probe");
        }
        for k in PLATFORM {
            assert!(k.probe.is_empty() || PROBE_ORDER.contains(&k.name), "{} has probe {:?} but is not in PROBE_ORDER", k.name, k.probe);
        }
    }

    #[test]
    fn chains() {
        for (name, want) in [
            ("linux_debian", &["linux_debian", "linux_generic"][..]),
            ("linux_generic", &["linux_generic"]),
            ("linux_immutable", &["linux_immutable"]),
            ("macos", &["macos"]),
            ("freebsd", &["freebsd"]),
            ("plan9", &["plan9"]),
        ] {
            assert_eq!(chain(PLATFORM, name), want, "chain({name:?})");
        }
    }
}
