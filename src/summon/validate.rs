//! Validation of summoned files: everything that arrives via summon is
//! untrusted input and must pass these checks before it lands in inventory.
//! Mirrors drako's cli/summon_validate.go.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::config::de;
use crate::config::discover::validate_profile_file as validate_parsed_profile;
use crate::config::platform::detect_runtime_target;

pub const PROFILE_WARN_SIZE: u64 = 500 * 1024; // warn if larger
pub const PROFILE_MAX_SIZE: u64 = 2 * 1024 * 1024; // reject if larger

/// Whether s is exactly n hexadecimal characters.
pub fn is_hex_string(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Hash path and compare (case-insensitively) against the expected digest.
pub fn verify_file_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("could not open file for verification: {e}"))?;
    let got = hex::encode(Sha256::digest(&data));
    if !got.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "sha256 MISMATCH\n  expected {}\n  got      {got}\nnothing was written to the inventory",
            expected.to_lowercase()
        ));
    }
    Ok(())
}

/// Whether a file is a valid rako profile (size, TOML, grid checks).
pub fn validate_profile_file(path: &Path) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| format!("failed to stat file: {e}"))?.len();
    if size > PROFILE_MAX_SIZE {
        return Err(format!("file too large ({size} bytes, max {PROFILE_MAX_SIZE} bytes). This is not a valid profile"));
    }
    if size > PROFILE_WARN_SIZE {
        println!("⚠️  Warning: Profile is unusually large ({} KB). Validating...", size / 1024);
    }

    let data = std::fs::read_to_string(path).map_err(|e| format!("failed to read file: {e}"))?;
    let profile = de::parse_profile(&data, &detect_runtime_target())
        .map_err(|e| format!("invalid TOML format: {e}"))?;
    let problems = validate_parsed_profile(&profile, &data);
    if !problems.is_empty() {
        return Err(format!("invalid profile: {}", problems.join("; ")));
    }
    Ok(())
}

/// Whether the filename is a valid profile name.
pub fn validate_filename(filename: &str) -> Result<(), String> {
    if !filename.ends_with(".profile.toml") {
        return Err(format!("filename must end with .profile.toml (got: {filename})"));
    }
    Ok(())
}

/// Whether a file is a valid rako spec (TOML with a profiles list).
pub fn validate_spec_file(path: &Path) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > PROFILE_MAX_SIZE {
        return Err("file too large".into());
    }
    let data = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let table: toml::Table = data.parse().map_err(|e| format!("invalid TOML: {e}"))?;
    match table.get("profiles") {
        Some(toml::Value::Array(_)) => Ok(()),
        Some(_) => Err("missing or invalid 'profiles' list".into()),
        None => Err("missing 'profiles' key".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, content: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rako-validate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn sha256_verification() {
        let p = tmp("hash.toml", b"hello");
        // sha256("hello")
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        verify_file_sha256(&p, good).unwrap();
        verify_file_sha256(&p, &good.to_uppercase()).unwrap();
        let err = verify_file_sha256(&p, &"0".repeat(64)).unwrap_err();
        assert!(err.contains("sha256 MISMATCH"), "{err}");
    }

    #[test]
    fn profile_and_spec_validation() {
        let good = tmp("good.profile.toml", b"x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"c\"\ncol = \"a\"\n");
        validate_profile_file(&good).unwrap();
        let bad = tmp("bad.profile.toml", b"x = 0\ny = 1\n");
        assert!(validate_profile_file(&bad).is_err());

        validate_filename("x.profile.toml").unwrap();
        assert!(validate_filename("x.toml").is_err());

        let spec = tmp("s.spec.toml", b"profiles = [\"a\"]\n");
        validate_spec_file(&spec).unwrap();
        let nospec = tmp("n.spec.toml", b"other = 1\n");
        assert!(validate_spec_file(&nospec).is_err());
        let badlist = tmp("b.spec.toml", b"profiles = 5\n");
        assert!(validate_spec_file(&badlist).is_err());
    }
}
