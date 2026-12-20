//! drako's key_log_test.go.

use super::setup::{cell, grid, key, model_with, typed};
use crate::tui::model::{Mode, Msg};
use std::sync::{Mutex, OnceLock};

/// Everything logged in this test process. The logger is global, so it is
/// installed once and holds what every thread logs.
fn captured() -> &'static Mutex<String> {
    static LOG: OnceLock<Mutex<String>> = OnceLock::new();
    static INSTALLED: OnceLock<()> = OnceLock::new();
    struct Capture;
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            if let Ok(mut s) = captured().lock() {
                s.push_str(&format!("{}\n", record.args()));
            }
        }
        fn flush(&self) {}
    }
    INSTALLED.get_or_init(|| {
        log::set_boxed_logger(Box::new(Capture)).expect("no other logger in the test process");
        log::set_max_level(log::LevelFilter::Trace);
    });
    LOG.get_or_init(|| Mutex::new(String::new()))
}

// What is typed or pasted is not written to the log: a pasted password would
// land in rako.log.
#[test]
fn keys_are_not_logged() {
    let log = captured();
    let mut m = model_with(grid(2, 2, vec![cell("A", "true", 0, "a")]), Mode::Grid);
    m.update(Msg::Key(typed("hunter2")));
    m.update(Msg::Key(key("x")));
    let got = log.lock().unwrap().clone();
    assert!(!got.contains("hunter2") && !got.contains("Key pressed"), "typed text reached the log:\n{got}");
}
