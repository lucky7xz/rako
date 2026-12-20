//! drako's sudo_switch_test.go.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use regex::Regex;

use super::platform::{decode_on, keys};
use crate::lair::testdir::TestDir;
use crate::proc;

/// The anchor the Sudo Switch uses: a word only counts when it starts a command.
const SUDO_SWITCH_ANCHOR: &str = r#"(^ *|[";|&(] *|(^ *|[^a-zA-Z])(then|else|elif|if) +)"#;

fn starts_with(word: &str) -> Regex {
    Regex::new(&format!("(?m){SUDO_SWITCH_ANCHOR}{word} [a-zA-Z]")).unwrap()
}

/// A sample deck with every place a sudo can start a command, and the places
/// it must be left alone: a description, a flag form, a word that ends in sudo.
const SUDO_SAMPLE: &str = r#"[[commands]]
name = "Sample"
items = [
  { name = "one", description = "uses sudo to install", command = "sudo apt update" },
  { name = "two", command = '''
sudo pacman -S x
if sudo true; then sudo ls; fi
echo hi | sudo tee /x && sudo rm /x
for t in a b; do
    sudo apk add "$t"
done
sudo -e /etc/hosts
pseudo apt
''' },
]
"#;

fn sudo_sample_with(word: &str) -> String {
    let pairs: [(&str, String); 5] = if word.is_empty() {
        [
            (r#""sudo apt update""#, r#""apt update""#.into()),
            ("\nsudo pacman", "\npacman".into()),
            ("if sudo true; then sudo ls", "if true; then ls".into()),
            ("| sudo tee /x && sudo rm", "| tee /x && rm".into()),
            ("    sudo apk", "    apk".into()),
        ]
    } else {
        [
            (r#""sudo apt update""#, format!(r#""{word} apt update""#)),
            ("\nsudo pacman", format!("\n{word} pacman")),
            ("if sudo true; then sudo ls", format!("if {word} true; then {word} ls")),
            ("| sudo tee /x && sudo rm", format!("| {word} tee /x && {word} rm")),
            ("    sudo apk", format!("    {word} apk")),
        ]
    };
    pairs.iter().fold(SUDO_SAMPLE.to_string(), |s, (old, new)| s.replace(old, new))
}

/// The bootstrap folder, as the binary embeds it.
fn bootstrap_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lair/bootstrap")
}

// The Sudo Switch rewrites every deck in the config folder, the Core deck
// that holds it included. It runs here on a copy of every shipped deck plus
// the sample, under each shell a deck may run in: sudo → doas → sudo must
// give back every file byte for byte, and its own script must never change.
#[test]
fn sudo_switch() {
    let core = std::fs::read(bootstrap_dir().join("core.profile.toml")).unwrap();
    let script = sudo_switch_script(&core);
    for shell in ["bash", "sh", "zsh", "busybox"] {
        match proc::look_path(shell) {
            Some(bin) => sudo_switch_under(shell, &bin, &script),
            None => eprintln!("sudo_switch: {shell} not installed, skipped"),
        }
    }
}

fn sudo_switch_under(shell: &str, bin: &Path, script: &str) {
    let (home, scratch) = (TestDir::new(), TestDir::new());
    let cfg = home.join(".config/rako");
    for (rel, raw) in tomls_under(&bootstrap_dir()) {
        let dst = cfg.join(&rel);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::write(dst, raw).unwrap();
    }
    let sample = cfg.join("inventory/sample.profile.toml");
    std::fs::write(&sample, SUDO_SAMPLE).unwrap();
    let orig = sudo_switch_decks(&cfg);
    let (sudo, doas) = (starts_with("sudo"), starts_with("doas"));
    let sudo_before: usize = orig.values().map(|raw| sudo.find_iter(raw).count()).sum();

    // date gives each run its own backup name, in order. A function, because
    // busybox sh runs its own date before any on PATH.
    let counter = scratch.join("date.n");
    let date = format!(
        r#"date() {{ dn=$(cat "{c}" 2>/dev/null || echo 0); dn=$((dn + 1)); echo $dn > "{c}"; printf '20260101-%06d\n' $dn; }}"#,
        c = counter.display()
    ) + "\n";
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    let mut argv: Vec<String> = vec![bin.display().to_string(), "-c".into(), date.clone() + script];
    let applets = scratch.mkdir("applets");
    if shell == "busybox" {
        // Only busybox's own tools, as on Alpine.
        for a in ["sh", "sed", "grep", "find", "sort", "awk", "wc", "tr", "cp", "mkdir", "ls", "dirname", "cat"] {
            std::os::unix::fs::symlink(bin, applets.join(a)).unwrap();
        }
        path = applets.clone().into_os_string();
        argv = vec![bin.display().to_string(), "sh".into(), "-c".into(), date + script];
    }
    let run = |input: &str| -> String {
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .env_clear()
            .env("PATH", &path)
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{shell}, input {input:?}: {}\n{text}", out.status);
        text
    };
    let backups = || -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(&cfg)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("sudo-backup-"))
            .map(|e| e.path())
            .collect();
        found.sort();
        found
    };
    let same = |step: &str, want: &BTreeMap<String, String>| {
        let got = sudo_switch_decks(&cfg);
        for (rel, w) in want {
            assert_eq!(got.get(rel), Some(w), "{shell}, {step}: {rel} differs from the original");
        }
        assert_eq!(got.len(), want.len(), "{shell}, {step}: decks");
    };
    let count_all = |re: &Regex| -> usize { sudo_switch_decks(&cfg).values().map(|raw| re.find_iter(raw).count()).sum() };
    let own_script = |step: &str| {
        let raw = std::fs::read(cfg.join("core.profile.toml")).unwrap();
        assert_eq!(sudo_switch_script(&raw), script, "{shell}, {step}: the Sudo Switch changed its own script");
    };
    let sample_is = |step: &str, want: &str| {
        assert_eq!(std::fs::read_to_string(&sample).unwrap(), want, "{shell}, {step}: sample deck");
    };

    // 5) cancel and 2) with no doas anywhere change nothing.
    let out = run("5\n");
    assert!(out.contains("Cancelled."), "{shell}, cancel: {out}");
    let out = run("2\n");
    assert!(out.contains("Nothing to change."), "{shell}, sudo with no doas: {out}");
    same("nothing to change", &orig);
    assert!(backups().is_empty(), "{shell}: nothing changed, yet a backup was made: {:?}", backups());

    // 1) sudo → doas.
    let out = run("1\n");
    assert!(out.contains("📦 Backup: sudo-backup-20260101-000001"), "{shell}, use doas: no backup line\n{out}");
    sample_is("use doas", &sudo_sample_with("doas"));
    assert_eq!(count_all(&sudo), 0, "{shell}, use doas: commands still start with sudo");
    assert_eq!(count_all(&doas), sudo_before, "{shell}, use doas: commands that start with doas");
    own_script("use doas");
    // The backup holds exactly the decks that had a sudo, as they were.
    let bk = cfg.join("sudo-backup-20260101-000001");
    for (rel, raw) in &orig {
        let got = std::fs::read_to_string(bk.join(rel));
        assert_eq!(sudo.is_match(raw), got.is_ok(), "{shell}, use doas: {rel} in the backup");
        if let Ok(got) = got {
            assert_eq!(&got, raw, "{shell}, use doas: backup of {rel} differs from the original");
        }
    }

    // 2) doas → sudo gives back every file byte for byte.
    run("2\n");
    same("use sudo again", &orig);

    // 3) removes both: the sample holds one of each to start with.
    let mixed = SUDO_SAMPLE.replacen("\nsudo pacman", "\ndoas pacman", 1);
    std::fs::write(&sample, &mixed).unwrap();
    run("3\n");
    sample_is("remove both", &sudo_sample_with(""));
    assert_eq!(count_all(&sudo) + count_all(&doas), 0, "{shell}, remove both: commands still start with sudo or doas");
    own_script("remove both");

    // 4) restores the newest backup, the one taken before 3.
    assert_eq!(backups().len(), 3, "{shell}: backups {:?}", backups());
    let out = run("4\n1\n");
    assert!(out.contains("✅ Restored sudo-backup-20260101-000003"), "{shell}, restore: {out}");
    let mut want = orig.clone();
    want.insert("inventory/sample.profile.toml".to_string(), mixed);
    same("restore", &want);
}

/// The Sudo Switch's Linux text in a Core deck.
fn sudo_switch_script(raw: &[u8]) -> String {
    let pf = decode_on(raw, &keys(&["linux_generic"]));
    pf.commands
        .iter()
        .flat_map(|c| &c.items)
        .find(|it| it.name == "🚨 Sudo Switch")
        .expect("no Sudo Switch item")
        .command
        .clone()
}

/// Every .toml file under dir, by its slash-separated path below it.
fn tomls_under(dir: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, skip: &dyn Fn(&str) -> bool, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                if !skip(&rel) {
                    walk(root, &path, skip, out);
                }
            } else if rel.ends_with(".toml") {
                out.insert(rel, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &|_| false, &mut out);
    out
}

/// Every deck under cfg, backups left out, by its path below cfg.
fn sudo_switch_decks(cfg: &Path) -> BTreeMap<String, String> {
    let mut decks = tomls_under(cfg);
    decks.retain(|rel, _| !rel.starts_with("sudo-backup-"));
    decks
}
