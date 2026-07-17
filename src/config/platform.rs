//! Platform detection for per-platform command variants: which variant key
//! (linux_debian, macos, windows, ...) describes this machine.
//! Mirrors drako's internal/config/platform.go.

/// Maps a runtime target key to identifying strings found in /etc/os-release.
/// Checked in this fixed order (drako iterates a Go map randomly; in practice
/// os-release only matches one family).
pub const DISTRO_KEYWORDS: &[(&str, &[&str])] = &[
    ("linux_arch", &["arch", "manjaro", "endeavouros", "cachy", "garuda", "omarchy"]),
    ("linux_fedora", &["fedora", "rhel", "centos", "nobara"]),
    ("linux_debian", &["debian", "ubuntu", "pop", "mint", "kali", "mx", "zorin", "elementary", "neon"]),
    ("linux_suse", &["suse", "opensuse", "sles"]),
    ("linux_void", &["void"]),
];

/// The closed vocabulary of variant keys accepted in deck files.
pub const VARIANT_KEYS: &[&str] = &[
    "linux_generic",
    "macos",
    "windows",
    "linux_arch",
    "linux_fedora",
    "linux_debian",
    "linux_suse",
    "linux_void",
];

/// Resolve the variant key for the machine rako is running on.
pub fn detect_runtime_target() -> String {
    if cfg!(target_os = "windows") {
        "windows".into()
    } else if cfg!(target_os = "macos") {
        "macos".into()
    } else if cfg!(target_os = "linux") {
        match std::fs::read_to_string("/etc/os-release") {
            Ok(content) => classify_os_release(&content),
            Err(_) => "linux_generic".into(),
        }
    } else {
        "linux_generic".into()
    }
}

/// Match os-release content against the keyword table.
pub fn classify_os_release(content: &str) -> String {
    let content = content.to_lowercase();
    for (key, keywords) in DISTRO_KEYWORDS {
        if keywords.iter().any(|kw| content.contains(kw)) {
            return (*key).into();
        }
    }
    "linux_generic".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_distros() {
        assert_eq!(classify_os_release("ID=arch\nNAME=\"Arch Linux\""), "linux_arch");
        assert_eq!(classify_os_release("ID=pop\nID_LIKE=\"ubuntu debian\""), "linux_debian");
        assert_eq!(classify_os_release("ID=fedora"), "linux_fedora");
        assert_eq!(classify_os_release("ID=opensuse-tumbleweed"), "linux_suse");
        assert_eq!(classify_os_release("ID=void"), "linux_void");
        assert_eq!(classify_os_release("ID=Ubuntu"), "linux_debian"); // case-insensitive
    }

    #[test]
    fn unknown_distro_is_generic() {
        assert_eq!(classify_os_release("ID=somethingelse"), "linux_generic");
        assert_eq!(classify_os_release(""), "linux_generic");
    }
}
