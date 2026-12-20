//! drako's session_test.go: a lap comes back to the cell it left.

use super::setup::{cell, grid, key, model_with, switch_test_model};
use crate::tui::model::{DetailState, Mode, Model, Session, Setup};

/// A 3x2 deck. The cell names are what a Session carries.
fn session_model() -> Model {
    model_with(
        grid(3, 2, vec![
            cell("update", "echo 1", 0, "a"),
            cell("monitor", "echo 2", 0, "b"),
            cell("finder", "echo 3", 0, "c"),
            cell("bandwidth", "echo 4", 1, "b"),
        ]),
        Mode::Grid,
    )
}

/// Where the cell called name is, so the tests never hard-code coordinates
/// the grid builder is free to change.
fn at(m: &Model, name: &str) -> (usize, usize) {
    for (row, cells) in m.grid_nav.grid.iter().enumerate() {
        if let Some(col) = cells.iter().position(|c| c == name) {
            return (row, col);
        }
    }
    panic!("no cell named {name:?} in {:?}", m.grid_nav.grid);
}

fn cursor(m: &Model) -> (usize, usize) {
    (m.grid_nav.cursor_row, m.grid_nav.cursor_col)
}

// The whole point: run a command from the middle of a deck and come back.
#[test]
fn round_trip() {
    let mut before = session_model();
    let pos = at(&before, "bandwidth");
    (before.grid_nav.cursor_row, before.grid_nav.cursor_col) = pos;
    let s = before.session();
    assert_eq!(s.cell, "bandwidth");

    let mut after = session_model(); // the fresh model app builds next lap
    after.restore(&s);
    assert_eq!(cursor(&after), pos, "the cursor after restore");
}

// Why a name is carried and not a coordinate: the config is re-read every
// lap, so the cell may have moved by the time you return.
#[test]
fn follows_the_name_not_the_position() {
    let mut before = session_model();
    let pos = at(&before, "bandwidth");
    (before.grid_nav.cursor_row, before.grid_nav.cursor_col) = pos;
    let s = before.session();

    // The profile was edited while the command ran: bandwidth moved.
    let mut after = model_with(grid(3, 2, vec![cell("bandwidth", "echo 4", 0, "a"), cell("update", "echo 1", 1, "c")]), Mode::Grid);
    after.restore(&s);
    let want = at(&after, "bandwidth");
    assert_eq!(cursor(&after), want, "the cursor did not follow the name");
    // The guard against this test proving nothing: the old coordinates must
    // point somewhere else now.
    assert_ne!(want, pos, "the fixture did not move the cell, so this test asserts nothing");
}

// A cell that vanished leaves the cursor at the default rather than out of
// bounds. Same for a profile name that is gone.
#[test]
fn survives_things_that_vanished() {
    let mut after = session_model();
    after.restore(&Session { cell: "no-such-cell".into(), profile: "no-such-profile".into(), ..Session::default() });
    assert_eq!(cursor(&after), (0, 0), "the cursor moved for a cell that does not exist");
}

// The empty Session is the first lap: it restores nothing.
#[test]
fn an_empty_session_restores_nothing() {
    let mut m = session_model();
    let pos = at(&m, "monitor");
    (m.grid_nav.cursor_row, m.grid_nav.cursor_col) = pos;
    m.restore(&Session::default());
    assert_eq!(cursor(&m), pos, "the empty Session moved the cursor");
}

// An empty grid is reachable (no profiles, rescue paths), so snapshotting one
// must not index out of bounds.
#[test]
fn on_an_empty_grid() {
    let mut m = Model::empty(Setup::default());
    assert_eq!(m.session().cell, "", "the cell on an empty grid");
    m.restore(&Session { cell: "anything".into(), ..Session::default() });
    assert_eq!(cursor(&m), (0, 0), "restore moved the cursor on an empty grid");
}

// Glassroot decides a session must end before the TUI starts. restore runs
// after that gate in app, and must not be able to undo it.
#[test]
fn restore_never_revives_a_quitting_model() {
    let mut m = session_model();
    (m.quitting, m.exit_code) = (true, 1);
    m.restore(&Session { cell: "bandwidth".into(), profile: "core".into(), ..Session::default() });
    assert!(m.quitting, "restore cleared quitting: a session glassroot ended could be revived");
    assert_eq!(m.exit_code, 1, "restore changed the exit code");
}

// The profile is restored through switch_to_profile_index, not by writing
// active_index: that function also re-applies the config overlay, and
// skipping it would leave the model half-switched.
#[test]
fn restores_the_profile_properly() {
    let (mut before, _dir) = switch_test_model();
    assert!(before.switch_to_profile_index(1), "switch to beta failed");
    let s = before.session();
    assert_eq!(s.profile, "beta");

    let (mut after, _dir2) = switch_test_model(); // fresh, back on alpha
    assert_eq!(after.active_profile_name(), "alpha", "the fixture starts on alpha");
    after.restore(&s);
    assert_eq!(after.active_profile_name(), "beta", "after restore");
    // The handshake switch_to_profile_index performs. Writing active_index
    // alone would leave this empty, the half-switched state.
    assert_eq!(after.profile.session_profile, "beta", "the switch path was bypassed");
}

// A profile that is gone leaves the model on whatever it loaded, rather than
// wrapping to some other index.
#[test]
fn ignores_a_profile_that_vanished() {
    let (mut m, _dir) = switch_test_model();
    m.restore(&Session { profile: "gamma".into(), ..Session::default() });
    assert_eq!(m.active_profile_name(), "alpha", "alpha must be left untouched");
}

// The value initial_model returns when glassroot rejects a bundle: no grid,
// no profiles, already done. app returns before restore sees it, but that
// ordering is one line in another module, so restore on this model must be
// inert in every field.
#[test]
fn restore_is_inert_on_a_glassroot_rejection() {
    let mut m = Model::empty(Setup { glassroot: true, ..Setup::default() });
    (m.quitting, m.exit_code) = (true, 1);
    m.restore(&Session { cell: "bandwidth".into(), profile: "beta".into(), ..Session::default() });
    assert!(m.quitting && m.exit_code == 1, "quitting = {} exit_code = {}, want true/1 untouched", m.quitting, m.exit_code);
    assert_eq!(cursor(&m), (0, 0), "the cursor moved on an empty grid");
    assert_eq!(m.profile.session_profile, "", "a profile was switched with none loaded");
}

// A notice from the host is shown once as a popup, survives a lap it was not
// shown in, and is never shown on the lock screen.
#[test]
fn host_notices_are_shown_once() {
    let notice = DetailState { title: "Running without a log".into(), key_label: "Reason".into(), value: "nope".into(), ..DetailState::default() };

    let mut m = model_with(grid(1, 1, Vec::new()), Mode::Grid);
    m.notices = vec![notice.clone()];
    m.present_next_notice();
    assert!(
        m.mode == Mode::Info && m.active_detail.as_ref().is_some_and(|d| d.title == notice.title),
        "the notice was not shown: {:?}, {:?}",
        m.mode,
        m.active_detail
    );
    assert!(m.notices.is_empty() && m.session().notices.is_empty(), "a shown notice must be forgotten");
    m.update_info_mode(&key("enter"));
    assert!(m.mode == Mode::Grid && m.active_detail.is_none(), "any key should dismiss it back to the grid, got {:?}", m.mode);

    let mut locked = model_with(grid(1, 1, Vec::new()), Mode::Locked);
    locked.notices = vec![notice];
    locked.present_next_notice();
    assert!(locked.mode == Mode::Locked && locked.session().notices.len() == 1, "a locked screen keeps its mode; the notice waits and is carried on");
}
