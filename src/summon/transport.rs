//! Transports for summon: how bytes get from a git repo or an HTTP URL onto
//! this machine. No validation or policy lives here.
//! Mirrors drako's cli/summon_transport.go.

use std::path::Path;

use super::validate::PROFILE_MAX_SIZE;

/// Whether the URL points to a git repository.
pub fn is_git_url(url: &str) -> bool {
    url.starts_with("git@") || url.starts_with("git://") || url.ends_with(".git")
}

/// Whether the URL uses the SSH protocol.
pub fn is_ssh_url(url: &str) -> bool {
    url.starts_with("git@") || url.starts_with("ssh://")
}

/// Warn when no SSH keys are configured (private repos will fail).
pub fn warn_if_no_ssh_keys() {
    let Some(home) = dirs::home_dir() else { return };
    let ssh_dir = home.join(".ssh");
    let has_keys = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
        .iter()
        .any(|k| ssh_dir.join(k).exists());
    if !has_keys {
        println!("⚠️  Warning: No SSH keys found in {}", ssh_dir.display());
        println!("   For private repositories, you may need to:");
        println!("   1. Generate SSH keys: ssh-keygen -t ed25519 -C \"your_email@example.com\"");
        println!("   2. Add the public key to your Git hosting service (GitHub/GitLab/etc.)");
        println!("   3. Or use HTTPS URL instead: https://github.com/user/repo.git\n");
    }
}

pub fn check_git_available() -> Result<(), String> {
    std::process::Command::new("git")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()
        .filter(|s| s.success())
        .map(|_| ())
        .ok_or_else(|| "git is not installed or not in PATH".into())
}

pub fn clone_repo(url: &str, dest_dir: &Path) -> Result<(), String> {
    println!("Cloning repository...");
    // "--" prevents argument injection if the URL starts with a hyphen.
    let status = std::process::Command::new("git")
        .args(["clone", "--"])
        .arg(url)
        .arg(dest_dir)
        .status()
        .map_err(|e| format!("failed to clone repository: {e}"))?;
    if !status.success() {
        return Err("failed to clone repository".into());
    }
    Ok(())
}

/// Resolve a checkout's HEAD commit by shelling out to git.
pub fn git_head(dir: &Path) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| format!("could not resolve the cloned HEAD commit: {e}"))?;
    if !out.status.success() {
        return Err("could not resolve the cloned HEAD commit".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Download a file from `url` to `dst_path` (30s timeout, 2MB limit, no
/// partial file survives failure). The caller stages dst_path somewhere
/// temporary and validates before anything reaches the inventory.
pub fn download_file(url: &str, dst_path: &Path) -> Result<(), String> {
    println!("Downloading from {url}...");

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .user_agent("rako-summon/1.0")
        .build()
        .into();

    let response = agent.get(url).call().map_err(|e| format!("failed to download: {e}"))?;
    if response.status() != 200 {
        return Err(format!("server returned status {}", response.status().as_u16()));
    }

    // Read limit+1 so an oversized body is detected rather than truncated.
    let mut body = Vec::new();
    let mut reader = response.into_body().into_reader();
    let mut limited = std::io::Read::take(&mut reader, PROFILE_MAX_SIZE + 1);
    std::io::Read::read_to_end(&mut limited, &mut body).map_err(|e| format!("failed to read body: {e}"))?;
    if body.len() as u64 > PROFILE_MAX_SIZE {
        return Err(format!("file too large (>{PROFILE_MAX_SIZE} bytes). This is not a valid profile"));
    }

    std::fs::write(dst_path, &body).map_err(|e| {
        let _ = std::fs::remove_file(dst_path);
        format!("failed to write file: {e}")
    })
}

/// Copy src to dst (rename might fail across partitions).
pub fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::copy(src, dst).map(|_| ()).map_err(|e| e.to_string())
}

/// Extract a filename from a URL: the last path segment, query stripped.
pub fn extract_filename_from_url(url: &str) -> String {
    // Path starts after scheme://host, or at the first '/' for bare paths.
    let after_scheme = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    let Some(slash) = after_scheme.find('/') else { return String::new() };
    let path = after_scheme[slash..].trim_end_matches('/');
    if path.is_empty() {
        return String::new();
    }
    let filename = path.rsplit('/').next().unwrap_or("");
    let filename = filename.split('?').next().unwrap_or("");
    filename.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_classification() {
        assert!(is_git_url("git@github.com:user/repo.git"));
        assert!(is_git_url("git://host/repo"));
        assert!(is_git_url("https://github.com/user/repo.git"));
        assert!(!is_git_url("https://example.com/deck.profile.toml"));
        assert!(is_ssh_url("git@github.com:u/r.git"));
        assert!(is_ssh_url("ssh://host/r"));
        assert!(!is_ssh_url("https://x"));
    }

    #[test]
    fn filename_extraction() {
        assert_eq!(extract_filename_from_url("https://x.com/a/b/deck.profile.toml"), "deck.profile.toml");
        assert_eq!(extract_filename_from_url("https://x.com/deck.profile.toml?token=1"), "deck.profile.toml");
        assert_eq!(extract_filename_from_url("https://x.com/"), "");
        assert_eq!(extract_filename_from_url("https://x.com"), "");
    }
}
