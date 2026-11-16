//! Signals sent to rako itself. While a command runs, Ctrl-C and Ctrl-\
//! already reach it through the terminal; TERM and HUP are passed on to it.
//! With no command running, any of them asks rako to end.

use std::process::Command;

use super::RunError;

#[cfg(unix)]
mod imp {
    use std::sync::Mutex;
    use std::sync::Once;
    use std::sync::atomic::{AtomicI32, Ordering};

    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
    use signal_hook::iterator::Signals;

    /// The running command's process id, while one runs.
    static CHILD: Mutex<Option<u32>> = Mutex::new(None);
    /// The first signal that told rako to end; 0 while none has.
    static ENDED_BY: AtomicI32 = AtomicI32::new(0);
    static WATCH: Once = Once::new();

    pub fn watch() {
        WATCH.call_once(|| {
            // Registered before any command starts, so no signal can take
            // rako's default exit while one runs.
            let Ok(mut signals) = Signals::new([SIGINT, SIGQUIT, SIGTERM, SIGHUP]) else {
                return;
            };
            std::thread::spawn(move || {
                for sig in signals.forever() {
                    let child = *CHILD.lock().unwrap_or_else(|e| e.into_inner());
                    match (child, sig) {
                        // The terminal sent it to the command too.
                        (Some(_), SIGINT | SIGQUIT) => {}
                        (Some(pid), _) => {
                            if let Ok(signal) = Signal::try_from(sig) {
                                let _ = kill(Pid::from_raw(pid as i32), signal);
                            }
                            let _ = ENDED_BY.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
                        }
                        (None, _) => {
                            let _ = ENDED_BY.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
                        }
                    }
                }
            });
        });
    }

    pub fn set_child(pid: Option<u32>) {
        *CHILD.lock().unwrap_or_else(|e| e.into_inner()) = pid;
    }

    pub fn ended_by() -> Option<i32> {
        match ENDED_BY.load(Ordering::SeqCst) {
            0 => None,
            sig => Some(128 + sig),
        }
    }

    #[cfg(test)]
    pub fn forget() {
        ENDED_BY.store(0, Ordering::SeqCst);
    }
}

#[cfg(not(unix))]
mod imp {
    pub fn watch() {}
    pub fn set_child(_: Option<u32>) {}
    pub fn ended_by() -> Option<i32> {
        None
    }
}

/// Starts listening for the signals that ask rako to end. Call it once, early;
/// later calls do nothing.
pub fn watch_signals() {
    imp::watch();
}

/// Says whether rako was told to end, and with which exit code: 128 + the
/// signal's number.
pub fn told_to_end() -> Option<i32> {
    imp::ended_by()
}

/// Runs cmd and keeps rako alive until it exits. After a TERM or HUP the
/// result is ToldToEnd, however the command ended.
pub(super) fn run_relayed(cmd: &mut Command) -> Result<(), RunError> {
    imp::watch();
    let mut child = cmd.spawn().map_err(RunError::Start)?;
    imp::set_child(Some(child.id()));
    let status = child.wait();
    imp::set_child(None);
    if let Some(code) = imp::ended_by() {
        return Err(RunError::ToldToEnd { code });
    }
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(RunError::Exit(status)),
        Err(e) => Err(RunError::Start(e)),
    }
}

/// Tests that run commands share the process's signals: one at a time, each
/// starting with no signal remembered.
#[cfg(all(test, unix))]
pub(super) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    imp::forget();
    guard
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    // Ctrl-C reaches rako and the command alike; rako must outlive it.
    #[test]
    fn outlives_interrupt() {
        let _guard = test_lock();
        let result = run_relayed(&mut sh("kill -INT $PPID; sleep 0.2; exit 3"));
        assert!(matches!(result, Err(RunError::Exit(s)) if s.code() == Some(3)), "{result:?}");
    }

    // TERM sent to rako is passed on to the command, and the result says rako
    // is to end too.
    #[test]
    fn passes_term_and_ends() {
        let _guard = test_lock();
        // The command would run 5 s and exit 0; only a passed-on TERM ends it early.
        let start = Instant::now();
        let result = run_relayed(&mut sh("kill -TERM $PPID; exec sleep 5"));
        assert!(matches!(result, Err(RunError::ToldToEnd { code: 143 })), "{result:?}");
        assert!(start.elapsed() < Duration::from_secs(3), "the command was not ended by the passed-on TERM");
    }

    #[test]
    fn hang_up_ends() {
        let _guard = test_lock();
        let result = run_relayed(&mut sh("kill -HUP $PPID; exec sleep 5"));
        assert!(matches!(result, Err(RunError::ToldToEnd { code: 129 })), "{result:?}");
    }

    // With no command running, a signal asks rako itself to end.
    #[test]
    fn a_signal_with_no_command_is_remembered() {
        let _guard = test_lock();
        watch_signals();
        assert_eq!(told_to_end(), None);
        let _ = Command::new("sh").args(["-c", "kill -TERM $PPID"]).status();
        let start = Instant::now();
        while told_to_end().is_none() && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(told_to_end(), Some(143));
    }
}
