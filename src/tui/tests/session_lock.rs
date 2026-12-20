//! drako's session_lock_test.go: alt+r blanks the session behind the pump.

use super::setup::{grid, key, model_with};
use crate::lair::{ConfigBundle, ProfileParseError};
use crate::tui::model::{DEFAULT_LOCK_PUMP_GOAL, Mode, Model, Msg};

fn lock_test_model() -> Model {
    model_with(grid(1, 1, Vec::new()), Mode::Grid)
}

/// Drives one key through the top-level update, which is where a binding
/// that reaches across every mode has to be caught.
fn update(m: &mut Model, name: &str) {
    m.update(Msg::Key(key(name)));
}

/// A full alternating pump through update, the path a real unlock takes.
fn pump_unlock(m: &mut Model) {
    if m.lock.pump_goal == 0 {
        m.lock.pump_goal = DEFAULT_LOCK_PUMP_GOAL;
    }
    for i in 0..m.lock.pump_goal {
        update(m, if i % 2 == 0 { "h" } else { "l" });
    }
}

#[test]
fn the_chord_locks_the_session() {
    let mut m = lock_test_model();
    update(&mut m, "alt+r");
    assert_eq!(m.mode, Mode::Locked, "alt+r should lock the session");
    assert_eq!(m.lock.progress, 0, "a fresh lock starts the slider empty");
}

// The moment you want this is the moment you are walking away: a filter box
// left open must not swallow it. It is a chord, so nothing was typing it.
#[test]
fn reachable_while_a_text_field_is_open() {
    let mut m = lock_test_model();
    m.mode = Mode::Path;
    m.path.searching = true;
    assert!(m.capturing_text(), "the fixture should be capturing text");
    update(&mut m, "alt+r");
    assert_eq!(m.mode, Mode::Locked, "alt+r must lock even mid-search");
}

// Glassroot blocks the profile anchor, the inventory and path mode, all of
// which expose config. This hides the screen and grants nothing, so a guest
// keeps it.
#[test]
fn allowed_in_glassroot() {
    let mut m = lock_test_model();
    m.glassroot_mode = true;
    update(&mut m, "alt+r");
    assert_eq!(m.mode, Mode::Locked, "glassroot must still allow the session lock");
}

// Pumping out returns you where you were, not to the grid.
#[test]
fn returns_to_the_mode_it_locked_from() {
    let mut m = lock_test_model();
    m.mode = Mode::Inventory;
    update(&mut m, "alt+r");
    assert_eq!(m.mode, Mode::Locked);
    m.exit_locked_mode();
    assert_eq!(m.mode, Mode::Inventory, "unlocking returns to the inventory it locked from");
}

// A background reload finding a broken profile must not kick the lock screen
// away: it queues the error and waits for a real unlock instead.
#[test]
fn a_broken_profile_stays_locked_until_unlock() {
    let mut m = lock_test_model();
    m.mode = Mode::Locked;
    let broken = ProfileParseError { name: "work".into(), path: "/tmp/work.profile.toml".into(), err: "boom".into() };
    m.apply_reloaded_bundle(&ConfigBundle { broken: vec![broken], ..ConfigBundle::default() });
    assert_eq!(m.mode, Mode::Locked, "a broken-profile reload must not leave the lock");
    assert_eq!(m.profile.pending_errors.len(), 1, "the error should still be queued");

    pump_unlock(&mut m);
    assert!(m.mode == Mode::Info && m.active_detail.is_some(), "unlocking should present the queued error, mode = {:?}", m.mode);
}

// Even a clean reload (nothing broken or dropped) must not leave the lock.
#[test]
fn a_clean_reload_stays_locked() {
    let mut m = lock_test_model();
    m.mode = Mode::Locked;
    m.apply_reloaded_bundle(&ConfigBundle::default());
    assert_eq!(m.mode, Mode::Locked, "a clean reload must not leave the lock");
}
