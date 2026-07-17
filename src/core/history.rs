//! history.log: one line per launched command, rotated at 1MB.
//! Mirrors drako's internal/core/logging.go.

use std::io::Write;
use std::path::Path;

use crate::paths;

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Append one command run to history.log in the config dir:
/// "[timestamp] <selected> (exec: <what actually ran>)". Best-effort —
/// logging failures never stop an execution.
pub fn log_execution(selected: &str, executed: &str) {
    let Ok(config_dir) = paths::config_dir() else { return };
    if std::fs::create_dir_all(&config_dir).is_err() {
        return;
    }
    let log_path = paths::history_file(&config_dir);
    rotate_log_if_needed(&log_path, &paths::history_archive(&config_dir), MAX_LOG_BYTES);

    let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&log_path) else {
        return;
    };
    let _ = writeln!(f, "[{}] {selected} (exec: {executed})", timestamp());
}

/// "YYYY-MM-DD HH:MM:SS" in local time, computed from the epoch without
/// pulling in a datetime crate (UTC offset from libc localtime is skipped;
/// history timestamps are informational only, so UTC is acceptable).
fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_epoch(secs)
}

/// Civil date-time from epoch seconds (UTC).
pub fn format_epoch(secs: u64) -> String {
    let days = secs / 86_400;
    let (h, m, s) = ((secs % 86_400) / 3600, (secs % 3600) / 60, secs % 60);
    // Howard Hinnant's civil_from_days.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02} {h:02}:{m:02}:{s:02}")
}

/// Rename path to archive_path if path exceeds max_bytes, overwriting any
/// previous backup.
pub fn rotate_log_if_needed(path: &Path, archive_path: &Path, max_bytes: u64) {
    let Ok(info) = std::fs::metadata(path) else { return };
    if info.len() > max_bytes {
        let _ = std::fs::remove_file(archive_path);
        if let Err(e) = std::fs::rename(path, archive_path) {
            log::warn!("failed to rotate log {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_formatting() {
        assert_eq!(format_epoch(0), "1970-01-01 00:00:00");
        assert_eq!(format_epoch(1_752_710_400), "2025-07-17 00:00:00");
    }

    #[test]
    fn rotation_at_threshold() {
        let dir = std::env::temp_dir().join(format!("rako-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("h.log");
        let archive = dir.join("h.log.old");

        std::fs::write(&log, "small").unwrap();
        rotate_log_if_needed(&log, &archive, 100);
        assert!(log.exists() && !archive.exists());

        std::fs::write(&log, vec![b'x'; 200]).unwrap();
        rotate_log_if_needed(&log, &archive, 100);
        assert!(!log.exists() && archive.exists());
    }
}
