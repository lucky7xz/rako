//! Validation of summoned files: everything that arrives via summon is
//! untrusted input and must pass these checks before it lands in the
//! inventory.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::File;
use crate::localpath::is_local;
use crate::tomlx::{self, Value};
use crate::{glyph, profile};

/// Reports whether s is exactly n hexadecimal characters.
pub fn is_hex_string(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The SHA-256 digest of data as lowercase hex.
pub fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(data).iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Compares data's hash, case-insensitively, with the expected hex digest.
pub fn verify_sha256(data: &[u8], expected: &str) -> Result<(), String> {
    let got = sha256_hex(data);
    if got.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    Err(format!(
        "sha256 MISMATCH\n  expected {}\n  got      {got}\nnothing was written to the inventory",
        expected.to_lowercase()
    ))
}

// Profile size limits
pub const PROFILE_WARN_SIZE: u64 = 500 * 1024; // 500KB - warn if larger
pub const PROFILE_MAX_SIZE: u64 = 2 * 1024 * 1024; // 2MB - reject if larger

/// Checks that f is a valid rako deck and returns it decoded.
pub fn validate_profile(mut f: File) -> Result<File, String> {
    // Validating only: no platform needed.
    let (pf, problems) = profile::decode(&f.data, &[]).map_err(|e| format!("invalid TOML format: {e}"))?;
    if !problems.is_empty() {
        return Err(format!("invalid profile: {}", problems.join("; ")));
    }
    f.profile = pf;
    Ok(f)
}

/// Checks if the filename is a valid profile name.
pub fn validate_filename(filename: &str) -> Result<(), String> {
    // Drawn on screen and typed by the user, so exactly what rako draws.
    glyph::check_name(filename).map_err(|e| format!("file name {e}"))?;
    // A plain name: separators of any OS would let it land outside the inventory.
    if filename.contains(['/', '\\']) || !is_local(Path::new(filename)) {
        return Err(format!("filename must be a plain file name (got: {filename})"));
    }
    let Some(stem) = filename.strip_suffix(".profile.toml") else {
        return Err(format!("filename must end with .profile.toml (got: {filename})"));
    };
    // The stem names the deck's assets dir: "..." would put them in the config root.
    if matches!(stem, "" | "." | "..") {
        return Err(format!("filename needs a name before .profile.toml (got: {filename})"));
    }
    Ok(())
}

/// Checks that f is a valid rako spec.
pub fn validate_spec(f: &File) -> Result<(), String> {
    let doc = tomlx::parse(&f.data).map_err(|e| format!("invalid TOML: {e}"))?;
    // Spec files hold a 'profiles' key (list of strings).
    match doc.get("profiles") {
        None => Err("missing 'profiles' key".to_string()),
        Some(Value::Array(_)) => Ok(()),
        Some(_) => Err("missing or invalid 'profiles' list".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdir::DECK;
    use super::*;

    fn file(data: &str) -> File {
        File { data: data.as_bytes().to_vec(), ..File::default() }
    }

    #[test]
    fn verify_sha256_compares_ignoring_case() {
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(b"abc", digest).is_ok());
        assert!(verify_sha256(b"abc", &digest.to_uppercase()).is_ok());
        let err = verify_sha256(b"abd", &digest.to_uppercase()).unwrap_err();
        assert!(err.starts_with("sha256 MISMATCH\n  expected ba7816bf") && err.contains("nothing was written"), "{err}");
        assert!(is_hex_string(digest, 64) && !is_hex_string(digest, 40) && !is_hex_string("zz", 2));
    }

    #[test]
    fn validate_filename_rules() {
        for ok in ["git.profile.toml", "my deck.profile.toml", "\u{5578}.profile.toml"] {
            assert_eq!(validate_filename(ok), Ok(()), "{ok}");
        }
        for (bad, want) in [
            ("git.toml", "must end with .profile.toml"),
            ("../git.profile.toml", "must be a plain file name"),
            ("a/git.profile.toml", "must be a plain file name"),
            ("a\\git.profile.toml", "must be a plain file name"),
            ("..\\..\\git.profile.toml", "must be a plain file name"),
            (".profile.toml", "needs a name before .profile.toml"),
            ("..profile.toml", "needs a name before .profile.toml"),
            ("...profile.toml", "needs a name before .profile.toml"),
            ("x\x1b[2J.profile.toml", "steers the terminal"),
            ("x\u{200d}.profile.toml", "does not draw as written"),
        ] {
            let err = validate_filename(bad).unwrap_err();
            assert!(err.contains(want), "{bad:?}: {err}");
        }
    }

    #[test]
    fn validate_profile_decodes_or_says_why() {
        let f = validate_profile(file(DECK)).unwrap();
        assert_eq!((f.profile.x, f.profile.commands.len()), (1, 1));
        assert!(validate_profile(file("x = [")).unwrap_err().starts_with("invalid TOML format: "));
        let err = validate_profile(file("x = 1\ny = 1\n")).unwrap_err();
        assert_eq!(err, "invalid profile: needs at least one command");
        let steering = "x = 1\ny = 1\n[[commands]]\nname = \"a\\u001b[2J\"\ncommand = \"x\"\n";
        assert!(validate_profile(file(steering)).unwrap_err().contains("steers the terminal"));
    }

    #[test]
    fn validate_spec_needs_a_profiles_list() {
        assert!(validate_spec(&file("profiles = [\"a\"]\n")).is_ok());
        assert!(validate_spec(&file("profiles = []\n")).is_ok());
        assert_eq!(validate_spec(&file("x = 1\n")).unwrap_err(), "missing 'profiles' key");
        assert_eq!(validate_spec(&file("profiles = \"a\"\n")).unwrap_err(), "missing or invalid 'profiles' list");
        assert!(validate_spec(&file("profiles = [")).unwrap_err().starts_with("invalid TOML: "));
    }
}
