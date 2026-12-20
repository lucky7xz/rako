//! drako's timer_leak_test.go. Its other two tests check that a Go timer
//! goroutine ends when interrupted; rako's timers are Cmd::After values the
//! loop runs, so there is nothing to leak.

use super::setup::{cell, grid, model_with};
use crate::tui::model::{Mode, Msg};

// A timeout from an earlier arming must not cut a newer sequence short.
#[test]
fn stale_timeouts_are_ignored() {
    let mut m = model_with(grid(2, 2, vec![cell("one", "true", 0, "a"), cell("two", "true", 1, "a")]), Mode::Grid);
    m.quick_nav(0);
    let stale = Msg::NavTimeout(m.grid_nav.nav_seq);
    m.grid_nav.cancel();
    m.quick_nav(0); // armed again
    m.update(stale);
    assert!(m.grid_nav.nav_pending, "a stale nav timeout ended the new quick-nav sequence");

    m.arm_leader();
    let stale = Msg::LeaderTimeout(m.leader.seq);
    m.leader.pending = false;
    m.arm_leader();
    m.update(stale);
    assert!(m.leader.pending, "a stale leader timeout disarmed the new leader sequence");
}
