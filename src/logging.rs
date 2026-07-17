//! File logger for the `log` facade: rako.log in the config dir, rotated at
//! 1MB, never written to the user's terminal (stdout stays pipe-clean).

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use crate::core::history::{format_epoch, rotate_log_if_needed};
use crate::paths;

struct FileLogger {
    file: Mutex<std::fs::File>,
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{} {} {}", format_epoch(secs), record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Open rako.log (rotating first if oversized) and install it as the global
/// logger. Failures are silent: logging must never break the app.
pub fn init(config_dir: &Path) {
    let log_path = paths::log_file(config_dir);
    rotate_log_if_needed(&log_path, &paths::log_archive(config_dir), 1024 * 1024);
    let Ok(file) = std::fs::OpenOptions::new().append(true).create(true).open(&log_path) else {
        return;
    };
    let logger = Box::new(FileLogger { file: Mutex::new(file) });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}
