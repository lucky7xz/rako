use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use cap_std::fs::OpenOptions;

use super::files::{set_mode, set_permissions};
use super::paths::{HISTORY_ARCHIVE_NAME, HISTORY_FILE_NAME, LOG_ARCHIVE_NAME, LOG_FILE_NAME};
use super::{Error, Lair, Result};

/// The size past which a log is rotated to its archive.
const LOG_CAP: u64 = 1024 * 1024;

/// Every log rako keeps, archives included.
pub const LOG_FILE_NAMES: [&str; 4] = [LOG_FILE_NAME, LOG_ARCHIVE_NAME, HISTORY_FILE_NAME, HISTORY_ARCHIVE_NAME];

impl Lair {
    /// Opens rako.log for appending, rotating it first once it passes 1 MB.
    /// The TUI and every CLI command log through it. The file outlives the
    /// Lair.
    pub fn open_log(&self) -> Result<std::fs::File> {
        self.rotate(LOG_FILE_NAME, LOG_ARCHIVE_NAME, LOG_CAP);
        Ok(self.open_append(LOG_FILE_NAME)?.into_std())
    }

    fn open_append(&self, name: &str) -> std::io::Result<cap_std::fs::File> {
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        set_mode(&mut options, 0o600);
        self.root.open_with(name, &options)
    }

    /// Appends one command run to history.log: "[timestamp] <selected> (exec:
    /// <what actually ran>)". Best-effort: logging failures are logged
    /// themselves but never stop an execution.
    pub fn log_execution(&self, selected: &str, executed: &str) {
        self.rotate(HISTORY_FILE_NAME, HISTORY_ARCHIVE_NAME, LOG_CAP);
        // Full command lines can hold secrets: owner-only, like shell history.
        let mut f = match self.open_append(HISTORY_FILE_NAME) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("logging error: could not open history.log: {e}");
                return;
            }
        };
        let _ = set_permissions(&f, 0o600); // a file from before it was made private keeps its old mode otherwise
        let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        if let Err(e) = f.write_all(format!("[{timestamp}] {selected} (exec: {executed})\n").as_bytes()) {
            log::warn!("logging error: could not write to history.log: {e}");
        }
    }

    /// Renames the log called name to archive once it exceeds max_bytes,
    /// overwriting any previous archive. A log that is missing or unreadable
    /// is left alone.
    fn rotate(&self, name: &str, archive: &str, max_bytes: u64) {
        let Ok(info) = self.root.metadata(name) else { return };
        if info.len() > max_bytes {
            let _ = self.root.remove_file(archive); // best effort
            if let Err(e) = self.root.rename(name, &self.root, archive) {
                log::warn!("Failed to rotate log {name}: {e}");
            }
        }
    }
}

/// Deletes rako's logs and their archives and names those it deleted. A log
/// that is not there is skipped; one that is a link loses the link, never
/// what it points to.
pub fn delete_logs(config_dir: &Path) -> (Vec<&'static str>, Result<()>) {
    let l = match Lair::open(config_dir) {
        Ok(l) => l,
        Err(e) if e.is_not_found() => return (Vec::new(), Ok(())),
        Err(e) => return (Vec::new(), Err(e)),
    };
    let (mut deleted, mut failed) = (Vec::new(), Vec::new());
    for name in LOG_FILE_NAMES {
        match l.root.remove_file(name) {
            Ok(()) => deleted.push(name),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => failed.push(format!("could not delete {name}: {e}")),
        }
    }
    let result = if failed.is_empty() { Ok(()) } else { Err(Error::Refused(failed.join("\n"))) };
    (deleted, result)
}

/// Writes what rako logs to file, one line per message, each led by the date
/// and time. A logger set earlier stays.
pub fn log_to(file: std::fs::File) {
    struct FileLog(Mutex<std::fs::File>);

    impl log::Log for FileLog {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }

        fn log(&self, record: &log::Record) {
            let stamp = chrono::Local::now().format("%Y/%m/%d %H:%M:%S");
            if let Ok(mut f) = self.0.lock() {
                let _ = writeln!(f, "{stamp} {}", record.args());
            }
        }

        fn flush(&self) {}
    }

    if log::set_boxed_logger(Box::new(FileLog(Mutex::new(file)))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdir::TestDir;
    use super::*;

    // The rotator moves a log to its archive only once the log exceeds the
    // cap, overwrites any previous archive, and never fails when there is
    // nothing to rotate.
    #[test]
    fn rotate() {
        let tmp = TestDir::new();
        let l = Lair::open(tmp.path()).unwrap();
        l.rotate("a.log", "a.log.old", 10); // nothing there
        tmp.write("a.log", "small");
        l.rotate("a.log", "a.log.old", 10);
        assert!(tmp.join("a.log").exists() && !tmp.join("a.log.old").exists());
        tmp.write("a.log", "more than ten bytes");
        tmp.write("a.log.old", "previous");
        l.rotate("a.log", "a.log.old", 10);
        assert!(!tmp.join("a.log").exists());
        assert_eq!(tmp.read("a.log.old"), "more than ten bytes");
    }

    #[test]
    fn log_execution_appends_history() {
        let tmp = TestDir::new();
        let l = Lair::open(tmp.path()).unwrap();
        l.log_execution("hello", "bash -lc echo hi");
        l.log_execution("second", "sh -c true");
        let history = tmp.read("history.log");
        let lines: Vec<&str> = history.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with('[') && lines[0].ends_with("] hello (exec: bash -lc echo hi)"), "{}", lines[0]);
        assert!(lines[1].ends_with("] second (exec: sh -c true)"));
    }

    // history.log holds full command lines, so only its owner may read it,
    // even a file created before it was made private.
    #[cfg(unix)]
    #[test]
    fn log_execution_keeps_history_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TestDir::new();
        let path = tmp.write("history.log", "old\n");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        Lair::open(tmp.path()).unwrap().log_execution("a", "b");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(tmp.read("history.log").starts_with("old\n["));
    }

    // The TUI and the CLI share open_log, so a CLI-only user still gets
    // rotation. A log opened through the Lair outlives it.
    #[test]
    fn open_log_rotates_and_outlives_the_lair() {
        let tmp = TestDir::new();
        tmp.write("rako.log", &"x".repeat(LOG_CAP as usize + 1));
        let l = Lair::open(tmp.path()).unwrap();
        let mut f = l.open_log().unwrap();
        drop(l);
        f.write_all(b"after\n").unwrap();
        assert_eq!(tmp.read("rako.log"), "after\n");
        assert_eq!(tmp.read("rako.log.old").len(), LOG_CAP as usize + 1);
    }

    // delete_logs removes the logs that are there, rotated archives included,
    // names them, and removes a linked log's link, never its target.
    #[test]
    fn delete_logs_names_what_it_deleted() {
        let tmp = TestDir::new();
        let cfg = tmp.mkdir("rako");
        tmp.write("rako/rako.log", "x");
        tmp.write("rako/rako.log.old", "x");
        tmp.write("rako/history.log.old", "x");
        tmp.write("rako/config.toml", "kept");
        #[cfg(unix)]
        {
            tmp.write("elsewhere.log", "target");
            std::os::unix::fs::symlink(tmp.join("elsewhere.log"), cfg.join("history.log")).unwrap();
        }
        let (deleted, result) = delete_logs(&cfg);
        result.unwrap();
        #[cfg(unix)]
        {
            assert_eq!(deleted, ["rako.log", "rako.log.old", "history.log", "history.log.old"]);
            assert_eq!(tmp.read("elsewhere.log"), "target");
        }
        assert!(!cfg.join("rako.log").exists() && cfg.join("config.toml").exists());
        assert!(delete_logs(&cfg).0.is_empty(), "nothing left to delete");
        assert!(delete_logs(&tmp.join("missing")).1.is_ok());
    }
}
