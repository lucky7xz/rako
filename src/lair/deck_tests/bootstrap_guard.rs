//! drako's bootstrap_guard_test.go.

use super::platform::{decode_on, keys, shipped};
use crate::lair::testdir::TestDir;

// The core profile's windows variants run under powershell.exe: cmd-style
// %VAR% expansion and retired subcommands must not creep back in.
#[test]
fn core_profile_windows_variants() {
    let raw = String::from_utf8_lossy(shipped("core.profile.toml"));
    for banned in ["%APPDATA%", "rako internal"] {
        assert!(!raw.contains(banned), "core.profile.toml contains {banned:?}, which does not work under powershell");
    }
}

// Install common tools says by its exit status whether everything is ready:
// 0 when every tool installed, non-zero when one is missing. Its summary used
// to end on `[ -n "$skipped" ] && …`, which made a full success exit 1.
#[cfg(unix)]
#[test]
fn install_common_tools_exit_status() {
    use std::os::unix::fs::PermissionsExt;

    let script = |target: &str| -> String {
        let pf = decode_on(shipped("core.profile.toml"), &keys(&[target]));
        pf.commands
            .iter()
            .flat_map(|c| &c.items)
            .find(|it| it.name == "Install common tools")
            .unwrap_or_else(|| panic!("{target}: no Install common tools item"))
            .command
            .clone()
    };
    // run gives the script a PATH of stubs only: sudo runs its arguments,
    // and the key's package manager fails for the tool named in fail_tool
    // and succeeds otherwise.
    let run = |target: &str, manager: &str, fail_tool: &str| -> (i32, String) {
        let (dir, home) = (TestDir::new(), TestDir::new());
        let stub = |name: &str, body: &str| {
            let path = dir.write(name, &format!("#!/bin/sh\n{body}\n"));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub("sudo", r#"exec "$@""#);
        stub(manager, &format!(r#"case "$*" in *{fail_tool}*) exit 1;; esac; exit 0"#));
        let out = std::process::Command::new("/bin/bash")
            .args(["-c", &script(target)])
            .env_clear()
            .env("PATH", dir.path())
            .env("HOME", home.path())
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.code().unwrap_or(-1), text)
    };

    for (target, manager) in [
        ("linux_debian", "apt-get"),
        ("linux_arch", "pacman"),
        ("linux_fedora", "dnf"),
        ("linux_suse", "zypper"),
        ("linux_void", "xbps-install"),
        ("linux_alpine", "apk"),
        ("linux_termux", "pkg"),
        ("linux_nixos", "nix"),
    ] {
        let (code, out) = run(target, manager, "no-such-tool");
        assert_eq!(code, 0, "{target}, everything installs: exit {code}, want 0\n{out}");
        let (code, out) = run(target, manager, "fzf");
        assert!(code != 0 && out.contains("Missing: fzf"), "{target}, fzf fails: exit {code}, want non-zero and a Missing line\n{out}");
    }
}
