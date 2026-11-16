//! Platform detection for per-platform command variants: which variant key
//! (linux_debian, macos, windows, …) describes the machine rako is running on.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::profile::DISTRO_KEYWORDS;

/// Tried ahead of the base distro on image-managed systems.
const IMMUTABLE_KEY: &str = "linux_immutable";

/// The files whose presence means the root filesystem is image-managed.
/// Capability probes rather than a distro list: the ostree marker covers the
/// whole Fedora Atomic family (Silverblue, Kinoite, Bazzite, Bluefin, Aurora),
/// not just the one distro that prompted this.
const IMMUTABLE_MARKERS: &[&str] = &[
    "/run/ostree-booted",        // ostree / rpm-ostree systems
    "/usr/bin/steamos-readonly", // SteamOS: A/B read-only root, no ostree
];

/// Reports whether the distro's package manager is not the way software gets
/// installed here.
fn is_immutable(markers: &[&Path]) -> bool {
    markers.iter().any(|m| m.exists())
}

/// The profile variant keys that describe this machine, most specific first
/// (see profile::variant_keys). Asked once per process: the host cannot
/// change under us.
pub fn targets() -> &'static [String] {
    static TARGETS: OnceLock<Vec<String>> = OnceLock::new();
    TARGETS.get_or_init(|| {
        let markers: Vec<&Path> = IMMUTABLE_MARKERS.iter().map(Path::new).collect();
        detect_runtime_targets(&markers)
    })
}

/// Lists the variant keys to try, most specific first. An immutable host
/// prepends linux_immutable: brew replaces its package manager, but it is
/// still a Fedora or Arch box underneath, so the base key stays in the chain
/// for every cell that isn't installing something.
fn detect_runtime_targets(markers: &[&Path]) -> Vec<String> {
    if cfg!(windows) {
        return vec!["windows".to_string()];
    }
    if cfg!(target_os = "macos") {
        return vec!["macos".to_string()];
    }
    if !cfg!(target_os = "linux") {
        return vec!["linux_generic".to_string()];
    }
    let base = detect_linux_distro().to_string();
    if is_immutable(markers) { vec![IMMUTABLE_KEY.to_string(), base] } else { vec![base] }
}

/// Identifies the base distro. Termux (Android) is not special-cased: it
/// lands on a Debian key or the generic fallback, and the only thing wrong
/// there is sudo, which the Sudo Switch strips.
fn detect_linux_distro() -> &'static str {
    match std::fs::read_to_string("/etc/os-release") {
        Ok(data) => distro_from_os_release(&data),
        Err(_) => "linux_generic",
    }
}

/// Matches ID, then each ID_LIKE entry, by prefix in a fixed family order: a
/// URL or name that holds another family's keyword never decides.
fn distro_from_os_release(data: &str) -> &'static str {
    let mut fields: HashMap<&str, String> = HashMap::new();
    for line in data.lines() {
        if let Some((k, v)) = line.trim().split_once('=') {
            fields.insert(k, v.trim_matches(['"', '\'']).to_lowercase());
        }
    }
    let id = fields.get("ID").map(String::as_str).unwrap_or_default();
    let like = fields.get("ID_LIKE").map(String::as_str).unwrap_or_default();
    for id in std::iter::once(id).chain(like.split_whitespace()) {
        for (key, keywords) in DISTRO_KEYWORDS {
            if !id.is_empty() && keywords.iter().any(|kw| id.starts_with(kw)) {
                return key;
            }
        }
    }
    "linux_generic"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::variant_keys;

    // The distro comes from ID, then each ID_LIKE entry, by prefix: another
    // family's keyword in a URL or name never decides.
    #[test]
    fn distro_from_os_release_cases() {
        for (content, want) in [
            ("ID=pop\nID_LIKE=\"ubuntu debian\"\nHOME_URL=\"https://pop.system76.com\"\n", "linux_debian"),
            ("ID=fedora\nHOME_URL=\"https://archive.fedoraproject.org/\"\n", "linux_fedora"),
            ("ID=cachyos\nID_LIKE=arch\n", "linux_arch"),
            ("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n", "linux_suse"),
            ("ID=bazzite\nID_LIKE=\"fedora\"\nVARIANT_ID=bazzite-deck\n", "linux_fedora"),
            ("ID=plan9\nNAME=\"popular archive\"\n", "linux_generic"),
        ] {
            assert_eq!(distro_from_os_release(content), want, "{content:?}");
        }
    }

    // Immutability is probed from the filesystem rather than matched against
    // a distro list, so one marker covers a whole family. Any marker is
    // enough; the base distro stays in the chain so cells that aren't
    // installing anything still resolve.
    #[test]
    fn immutable_marker_prepends_its_key() {
        let dir = std::env::temp_dir().join(format!("rako-host-marker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (absent, marker) = (dir.join("absent"), dir.join("ostree-booted"));
        std::fs::write(&marker, "").unwrap();

        assert!(!is_immutable(&[&absent]));
        assert!(is_immutable(&[&absent, &marker]));

        if cfg!(target_os = "linux") {
            let plain = detect_runtime_targets(&[&absent]);
            assert_eq!(plain.len(), 1, "a plain host has just the base distro");
            assert_eq!(detect_runtime_targets(&[&marker]), [IMMUTABLE_KEY.to_string(), plain[0].clone()]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Whatever this module can answer must be a key profiles may use.
    #[test]
    fn targets_use_only_profile_variant_keys() {
        let known = variant_keys();
        for key in [IMMUTABLE_KEY, "linux_generic", "macos", "windows"] {
            assert!(known.contains(&key), "{key}");
        }
        for key in targets() {
            assert!(known.contains(&key.as_str()), "{key}");
        }
    }
}
