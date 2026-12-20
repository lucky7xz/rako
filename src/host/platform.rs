//! Platform detection for per-platform command variants: which variant key
//! (linux_debian, macos, windows, …) describes the machine rako is running on.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::proc;
use crate::registry::{self, PLATFORM, PROBE_ORDER};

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

/// Where detection looks. The machine's own places outside tests; a test
/// hands its own, so nothing global is swapped.
struct Probes<'a> {
    markers: Vec<PathBuf>,
    /// The kernel's list of this process's mounts.
    mountinfo: PathBuf,
    /// The directory whose mount decides.
    usr: PathBuf,
    /// Where the distro describes itself.
    os_release: PathBuf,
    /// The environment variable is set and not empty.
    env: &'a dyn Fn(&str) -> bool,
    /// The program is on PATH.
    on_path: &'a dyn Fn(&str) -> bool,
}

impl Probes<'_> {
    fn system() -> Probes<'static> {
        Probes {
            markers: IMMUTABLE_MARKERS.iter().map(PathBuf::from).collect(),
            mountinfo: "/proc/self/mountinfo".into(),
            usr: "/usr".into(),
            os_release: "/etc/os-release".into(),
            env: &|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()),
            on_path: &|name| proc::look_path(name).is_some(),
        }
    }
}

/// Reports whether the distro's package manager is not the way software gets
/// installed here: a marker says so, or /usr is mounted read-only. The
/// read-only check covers what the markers miss (openSUSE Aeon, Kalpa,
/// MicroOS) and what comes next. Without a /usr it does not apply: Android
/// mounts / read-only, and Termux lives in its own prefix.
fn is_immutable(p: &Probes) -> bool {
    if p.markers.iter().any(|m| std::fs::metadata(m).is_ok()) {
        return true;
    }
    if std::fs::metadata(&p.usr).is_err() {
        return false;
    }
    std::fs::read_to_string(&p.mountinfo).is_ok_and(|data| usr_read_only(&data))
}

/// Reports whether the mount holding /usr is read-only. The one holding it is
/// a mount at /usr, else the one at /; of several at the same point the last,
/// which lies on top. Only the mount's own options count: the filesystem's
/// (after " - ") say nothing about this mount.
fn usr_read_only(mountinfo: &str) -> bool {
    let (mut best, mut ro) = ("", false);
    for line in mountinfo.split('\n') {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 {
            continue;
        }
        let (point, opts) = (f[4], f[5]);
        if point != "/" && point != "/usr" || point.len() < best.len() {
            continue;
        }
        (best, ro) = (point, opts.split(',').any(|o| o == "ro"));
    }
    ro
}

/// This machine's chain: the platform keys to try, most specific first,
/// ending where the registry says. Asked once per process: the host cannot
/// change under us.
pub fn targets() -> &'static [String] {
    static TARGETS: OnceLock<Vec<String>> = OnceLock::new();
    TARGETS.get_or_init(|| detect_runtime_targets(std::env::consts::OS, &Probes::system()))
}

/// Builds the chain for os (std::env::consts::OS). An immutable host puts
/// linux_immutable in front: brew replaces its package manager, but it is
/// still a Fedora or Arch box underneath, so the base distro's chain follows
/// for every cell that isn't installing something.
fn detect_runtime_targets(os: &str, p: &Probes) -> Vec<String> {
    match os {
        "windows" => registry::chain(PLATFORM, "windows"),
        "macos" => registry::chain(PLATFORM, "macos"),
        "freebsd" => registry::chain(PLATFORM, "freebsd"),
        // a rako built in Termux reports android
        "linux" | "android" => {
            let chain = registry::chain(PLATFORM, detect_linux_distro(p));
            if is_immutable(p) { [vec![IMMUTABLE_KEY.to_string()], chain].concat() } else { chain }
        }
        _ => registry::chain(PLATFORM, "linux_generic"),
    }
}

/// Identifies the base distro: from the environment (Termux, which has no
/// os-release and an apt of its own), else from os-release, else from the
/// native package manager on PATH.
fn detect_linux_distro(p: &Probes) -> &'static str {
    if let Some(key) = PLATFORM.iter().find(|k| !k.env.is_empty() && (p.env)(k.env)) {
        return key.name;
    }
    if let Ok(data) = std::fs::read_to_string(&p.os_release) {
        let key = distro_from_os_release(&data);
        if key != "linux_generic" {
            return key;
        }
    }
    distro_from_path(p.on_path)
}

/// Names the distro by the first native package manager found on PATH, in
/// PROBE_ORDER; linux_generic when there is none.
fn distro_from_path(on_path: &dyn Fn(&str) -> bool) -> &'static str {
    PROBE_ORDER
        .iter()
        .filter_map(|name| registry::find(PLATFORM, name))
        .find(|key| on_path(key.probe))
        .map_or("linux_generic", |key| key.name)
}

/// Matches ID, then each ID_LIKE entry, by prefix against the registry's
/// distro keys in registry order: a URL or name that holds another family's
/// keyword never decides.
fn distro_from_os_release(data: &str) -> &'static str {
    let mut fields: HashMap<&str, String> = HashMap::new();
    for line in data.split('\n') {
        if let Some((k, v)) = line.trim().split_once('=') {
            fields.insert(k, v.trim_matches(['"', '\'']).to_lowercase());
        }
    }
    let id = fields.get("ID").map(String::as_str).unwrap_or_default();
    let like = fields.get("ID_LIKE").map(String::as_str).unwrap_or_default();
    for id in std::iter::once(id).chain(like.split_whitespace()) {
        for key in PLATFORM {
            if !id.is_empty() && key.ids.iter().any(|kw| id.starts_with(kw)) {
                return key.name;
            }
        }
    }
    "linux_generic"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::TestDir;

    const NOTHING: &dyn Fn(&str) -> bool = &|_| false;

    /// Probes that find nothing: no marker, no os-release, an empty
    /// environment and PATH, and a /usr that exists, held by mounts.
    fn probes<'a>(dir: &TestDir, mounts: &str) -> Probes<'a> {
        Probes {
            markers: vec![dir.join("absent")],
            mountinfo: dir.write("mountinfo", mounts),
            usr: dir.path().to_path_buf(),
            os_release: dir.join("os-release"),
            env: NOTHING,
            on_path: NOTHING,
        }
    }

    // Immutability is probed from the filesystem rather than matched against
    // a distro list, so one marker covers a whole family: /run/ostree-booted
    // is every Fedora Atomic image, not just the one that prompted this.
    #[test]
    fn is_immutable_detects_each_marker() {
        for name in ["ostree-booted", "steamos-readonly"] {
            let dir = TestDir::new();
            let mut p = probes(&dir, MOUNTS_UBUNTU);
            // Present alongside one that does not exist: any marker is enough.
            p.markers.push(dir.write(name, ""));
            assert!(is_immutable(&p), "{name}: not immutable with the marker present");
        }
    }

    #[test]
    fn is_immutable_false_without_markers() {
        let dir = TestDir::new();
        assert!(!is_immutable(&probes(&dir, MOUNTS_UBUNTU)), "immutable with no marker present");
    }

    // Mount tables shaped after each system's (written for these tests, not
    // captured): mount id, parent, device, root, mount point, mount options,
    // then the filesystem's own after " - ".

    // The filesystem's errors=remount-ro must not read as a read-only mount.
    const MOUNTS_UBUNTU: &str = "26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw,errors=remount-ro
27 26 0:5 / /dev rw,nosuid shared:2 - devtmpfs udev rw
";
    // ostree before composefs: / writable, /usr a read-only bind mount.
    const MOUNTS_SILVERBLUE: &str = "63 1 0:33 /root/ostree/deploy/fedora/deploy/abc.0 / rw,relatime shared:1 - btrfs /dev/sda3 rw,seclabel
64 63 0:33 /root/ostree/deploy/fedora/deploy/abc.0/usr /usr ro,relatime shared:2 - btrfs /dev/sda3 rw,seclabel
";
    // ostree with composefs: / itself read-only.
    const MOUNTS_COMPOSEFS: &str = "71 1 0:31 / / ro,relatime shared:1 - overlay composefs ro,lowerdir=/run/ostree/.private/cfsroot-lower
";
    const MOUNTS_STEAMOS: &str = "25 1 259:5 / / ro,relatime shared:1 - btrfs /dev/nvme0n1p4 rw,ssd
";
    const MOUNTS_AEON: &str = "63 1 0:30 /@/.snapshots/12/snapshot / ro,relatime shared:1 - btrfs /dev/vda3 rw,ssd,subvol=/@/.snapshots/12/snapshot
";
    // Only the store is read-only; /usr sits on the writable root.
    const MOUNTS_NIXOS: &str = "24 1 254:1 / / rw,relatime shared:1 - ext4 /dev/disk/by-label/nixos rw
25 24 254:1 /nix/store /nix/store ro,relatime shared:2 - ext4 /dev/disk/by-label/nixos rw
";

    #[test]
    fn usr_read_only_cases() {
        let usr_local_ro = format!("{MOUNTS_UBUNTU}30 26 259:3 / /usr/local ro,relatime - ext4 /dev/sdb1 rw\n");
        let usr_rw_over_ro_root = format!("{MOUNTS_STEAMOS}30 25 259:3 / /usr rw,relatime - ext4 /dev/sdb1 rw\n");
        let root_remounted_rw = format!("{MOUNTS_STEAMOS}40 1 259:5 / / rw,relatime - btrfs /dev/nvme0n1p4 rw\n");
        for (name, mounts, want) in [
            ("ubuntu", MOUNTS_UBUNTU, false),
            ("silverblue", MOUNTS_SILVERBLUE, true),
            ("composefs", MOUNTS_COMPOSEFS, true),
            ("steamos", MOUNTS_STEAMOS, true),
            ("aeon", MOUNTS_AEON, true),
            ("nixos", MOUNTS_NIXOS, false),
            ("empty", "", false),
            // A read-only mount below /usr says nothing about /usr.
            ("usr/local ro", &usr_local_ro, false),
            // A writable /usr over a read-only root: /usr decides.
            ("usr rw over ro root", &usr_rw_over_ro_root, false),
            // Remounted on top: the last mount at a point is the one in use.
            ("root remounted rw", &root_remounted_rw, false),
        ] {
            assert_eq!(usr_read_only(mounts), want, "{name}");
        }
    }

    // Atomic SUSE has no marker: the read-only /usr alone makes it immutable.
    #[test]
    fn is_immutable_from_read_only_usr() {
        let dir = TestDir::new();
        assert!(is_immutable(&probes(&dir, MOUNTS_AEON)), "not immutable with /usr mounted read-only");
    }

    // Android mounts / read-only, but has no /usr: Termux is not immutable.
    #[test]
    fn is_immutable_needs_a_usr() {
        let dir = TestDir::new();
        let mut p = probes(&dir, MOUNTS_STEAMOS);
        p.usr = dir.join("absent");
        assert!(!is_immutable(&p), "immutable on a host without /usr");
    }

    // The immutable key is an override, not a replacement: it goes in front
    // of the base distro's chain, so cells that aren't installing anything
    // still resolve.
    #[test]
    fn detect_runtime_targets_chain() {
        let dir = TestDir::new();
        let mut p = probes(&dir, MOUNTS_UBUNTU);
        dir.write("os-release", "ID=arch\n");
        let plain = detect_runtime_targets("linux", &p);
        assert_eq!(plain, ["linux_arch", "linux_generic"], "plain host: the base distro's chain");

        p.markers = vec![dir.write("ostree-booted", "")];
        assert_eq!(detect_runtime_targets("linux", &p), ["linux_immutable", "linux_arch", "linux_generic"]);
        assert_eq!(detect_runtime_targets("android", &p), ["linux_immutable", "linux_arch", "linux_generic"]);

        for (os, want) in [("macos", "macos"), ("windows", "windows"), ("freebsd", "freebsd"), ("plan9", "linux_generic")] {
            assert_eq!(detect_runtime_targets(os, &p), [want], "{os}");
        }
    }

    // No /etc/os-release and no package manager: the generic fallback.
    #[test]
    fn distro_without_os_release() {
        let dir = TestDir::new();
        assert_eq!(detect_linux_distro(&probes(&dir, "")), "linux_generic");
    }

    // An os-release that names no family: the native package manager on PATH
    // decides, in registry order, and brew and nix never do.
    #[test]
    fn distro_from_path_cases() {
        let dir = TestDir::new();
        dir.write("os-release", "ID=fooos\n");
        for (path, want) in [
            (&["apt"][..], "linux_debian"),
            (&["dnf"], "linux_fedora"),
            (&["pacman"], "linux_arch"),
            (&["zypper"], "linux_suse"),
            (&["xbps-install"], "linux_void"),
            (&["apk"], "linux_alpine"),
            (&["pacman", "apt"], "linux_debian"), // two: the order decides
            (&["brew", "nix"], "linux_generic"),  // add-ons, never probed
            (&[], "linux_generic"),
        ] {
            let on_path = |name: &str| path.contains(&name);
            let p = Probes { on_path: &on_path, ..probes(&dir, "") };
            assert_eq!(detect_linux_distro(&p), want, "PATH {path:?}");
        }
    }

    // os-release that names a family wins over whatever is on PATH.
    #[test]
    fn os_release_beats_path() {
        let dir = TestDir::new();
        dir.write("os-release", "ID=fedora\n");
        let p = Probes { on_path: &|name| name == "apt", ..probes(&dir, "") };
        assert_eq!(detect_linux_distro(&p), "linux_fedora");
    }

    // Termux says so in its environment, and that beats both its own apt and
    // any os-release.
    #[test]
    fn termux_from_env() {
        let dir = TestDir::new();
        dir.write("os-release", "ID=debian\n");
        let p = Probes { on_path: &|name| name == "apt", env: &|name| name == "TERMUX_VERSION", ..probes(&dir, "") };
        assert_eq!(detect_linux_distro(&p), "linux_termux");
    }

    // Whatever this module can answer must be a registry key.
    #[test]
    fn targets_use_only_registry_keys() {
        let known = registry::names(PLATFORM);
        for key in [IMMUTABLE_KEY, "linux_generic", "linux_termux", "macos", "windows", "freebsd"] {
            assert!(known.contains(&key), "host can answer {key:?}, which is not a registry key");
        }
        for key in targets() {
            assert!(known.contains(&key.as_str()), "{key}");
        }
    }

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
            // Mint's ID is linuxmint, which the "mint" keyword never matches
            // by prefix: ID_LIKE decides, for Mint and LMDE alike.
            ("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", "linux_debian"),
            ("ID=linuxmint\nID_LIKE=debian\n", "linux_debian"),
            ("ID=nobara\nID_LIKE=\"rhel centos fedora\"\n", "linux_fedora"),
            ("ID=steamos\nID_LIKE=arch\n", "linux_arch"),
            ("", "linux_generic"),
            ("ID=alpine\n", "linux_alpine"),
            ("ID=postmarketos\nID_LIKE=alpine\n", "linux_alpine"),
            // Made up, to pin the order: ID before ID_LIKE, and ID_LIKE
            // entries in the order written.
            ("ID=ubuntu\nID_LIKE=arch\n", "linux_debian"),
            ("ID=foo\nID_LIKE=\"suse arch\"\n", "linux_suse"),
        ] {
            assert_eq!(distro_from_os_release(content), want, "{content:?}");
        }
    }
}
