use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher as _};

use super::{Error, Result};

/// Lets a burst of writes (an editor's truncate, then write) finish before
/// reloading, so the reload never reads a half-written profile.
const SETTLE_DELAY: Duration = Duration::from_millis(150);

/// A running watch; it ends when this is dropped.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

/// Reports .toml changes in config_dir to changed, with the path that
/// changed, until the returned Watcher is dropped. One watcher serves every
/// lap of the TUI, so none leak and no change lands in a gap.
pub fn watch(config_dir: &Path, changed: impl Fn(PathBuf) + Send + 'static) -> Result<Watcher> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let refuse = |e: notify::Error| Error::refused(format!("could not watch {}: {e}", config_dir.display()));
    let mut inner = notify::recommended_watcher(tx).map_err(refuse)?;
    inner.watch(config_dir, RecursiveMode::NonRecursive).map_err(refuse)?;
    log::info!("Watching for config changes in: {}", config_dir.display());

    let config_dir = config_dir.to_path_buf();
    std::thread::spawn(move || {
        let mut last: Option<PathBuf> = None;
        loop {
            // While a change waits, a quiet period reports it; any new change restarts the period.
            let event = match &last {
                Some(_) => rx.recv_timeout(SETTLE_DELAY),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match event {
                Ok(Ok(event)) => {
                    if let Some(path) = config_change(&event, &config_dir) {
                        last = Some(path);
                    }
                }
                Ok(Err(e)) => log::warn!("File watcher error: {e}"),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(path) = last.take() {
                        log::info!("Detected change in: {}", path.file_name().unwrap_or_default().to_string_lossy());
                        changed(path);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return, // the Watcher was dropped
            }
        }
    });
    Ok(Watcher { _inner: inner })
}

/// The .toml directly in config_dir that changed. Removes and renames catch a
/// profile trashed out from under an active session.
fn config_change(event: &notify::Event, config_dir: &Path) -> Option<PathBuf> {
    let relevant = match event.kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(notify::event::ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
        _ => false,
    };
    if !relevant {
        return None;
    }
    event
        .paths
        .iter()
        .find(|p| p.extension().is_some_and(|ext| ext == "toml") && p.parent() == Some(config_dir))
        .cloned()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Instant;

    use super::super::testdir::TestDir;
    use super::*;

    fn collect(rx: &mpsc::Receiver<PathBuf>, wait: Duration) -> Vec<PathBuf> {
        let deadline = Instant::now() + wait;
        let mut got = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(path) => got.push(path),
                Err(_) => break,
            }
        }
        got
    }

    #[test]
    fn reports_toml_changes_only() {
        let tmp = TestDir::new();
        tmp.mkdir("inventory");
        let (tx, rx) = channel();
        let watcher = watch(tmp.path(), move |p| {
            let _ = tx.send(p);
        })
        .unwrap();

        tmp.write("notes.txt", "x");
        tmp.write("inventory/deep.profile.toml", "x");
        assert!(collect(&rx, Duration::from_millis(500)).is_empty(), "not a .toml directly in the folder");

        // An in-place rewrite (truncate, then write) is reported once, after
        // the file is whole.
        tmp.write("a.profile.toml", "");
        tmp.write("a.profile.toml", "x = 1\n");
        assert_eq!(collect(&rx, Duration::from_millis(800)), [tmp.join("a.profile.toml")]);

        std::fs::remove_file(tmp.join("a.profile.toml")).unwrap();
        assert_eq!(collect(&rx, Duration::from_millis(800)), [tmp.join("a.profile.toml")], "a removal is a change");

        drop(watcher);
        tmp.write("b.profile.toml", "x");
        assert!(collect(&rx, Duration::from_millis(500)).is_empty(), "a dropped watcher reports nothing");
    }

    #[test]
    fn a_missing_folder_cannot_be_watched() {
        let tmp = TestDir::new();
        assert!(watch(&tmp.join("missing"), |_| {}).is_err());
    }
}
