use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The directory rako is working in.
pub fn work_dir() -> std::io::Result<PathBuf> {
    std::env::current_dir()
}

/// The user's home directory, or None when there is none to find. On Unix
/// that is $HOME, else the password database's entry for the user.
pub fn home_dir() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty())
}

/// Makes dir rako's working directory and returns where that is: reading the
/// path back resolves "..", links and relative parts.
pub fn enter(dir: &Path) -> std::io::Result<PathBuf> {
    std::env::set_current_dir(dir)?;
    std::env::current_dir()
}

/// Lists the folders inside path, by name, sorted.
pub fn dirs(path: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// The machine's name, asked once per process.
pub fn hostname() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| sysinfo::System::host_name().unwrap_or_default())
}

/// The name of the user rako runs as, asked once per process: from the
/// system's user database, else from $USER.
pub fn username() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| database_user().or_else(|| std::env::var("USER").ok()).unwrap_or_default())
}

#[cfg(unix)]
fn database_user() -> Option<String> {
    nix::unistd::User::from_uid(nix::unistd::Uid::current()).ok().flatten().map(|u| u.name)
}

#[cfg(not(unix))]
fn database_user() -> Option<String> {
    std::env::var("USERNAME").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs_lists_folders_only_sorted() {
        let tmp = std::env::temp_dir().join(format!("rako-host-dirs-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("b")).unwrap();
        std::fs::create_dir_all(tmp.join("a")).unwrap();
        std::fs::write(tmp.join("file"), "").unwrap();
        assert_eq!(dirs(&tmp).unwrap(), ["a", "b"]);
        std::fs::remove_dir_all(&tmp).unwrap();
        assert!(dirs(&tmp).is_err());
    }
}
