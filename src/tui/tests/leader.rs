//! drako's leader_test.go: the leader key, then a digit or b.

use super::setup::{key, switch_test_model};
use crate::tui::model::{Mode, Model, Msg};

/// Stubs the batch gate: whether rako can reach a multiplexer at all.
fn with_backend(m: &mut Model, available: bool) {
    m.batch_backend = if available { |_| Ok(()) } else { |_| Err("Batch needs tmux or herdr installed".into()) };
}

/// Drives one key through the grid-mode handler.
fn press(m: &mut Model, name: &str) {
    m.update_grid_mode(&key(name));
}

#[test]
fn leader_then_digit_switches_profile() {
    let (mut m, _dir) = switch_test_model();
    press(&mut m, "m");
    assert!(m.leader.pending, "the leader press must arm the sequence");
    press(&mut m, "2");
    assert_eq!(m.active_profile_name(), "beta", "m,2 should switch to beta");
    assert!(!m.leader.pending, "the sequence must disarm after the continuation");
}

#[test]
fn leader_then_b_enters_batch_mode() {
    let (mut m, _dir) = switch_test_model();
    with_backend(&mut m, true);
    press(&mut m, "m");
    press(&mut m, "b");
    assert_eq!(m.mode, Mode::Batch, "m,b should enter batch mode");
}

#[test]
fn leader_batch_without_tmux() {
    let (mut m, _dir) = switch_test_model();
    with_backend(&mut m, false);
    press(&mut m, "m");
    press(&mut m, "b");
    assert_ne!(m.mode, Mode::Batch, "batch must not start without tmux");
    assert!(m.profile.status_message.to_lowercase().contains("tmux"), "the status should explain the tmux gate, got {:?}", m.profile.status_message);
}

#[test]
fn a_mismatch_is_swallowed() {
    let (mut m, _dir) = switch_test_model();
    press(&mut m, "m");
    // q would quit; inside a pending sequence it must be inert.
    press(&mut m, "q");
    assert!(!m.quitting, "an unmatched continuation must be swallowed, not act");
    assert!(!m.leader.pending, "a mismatch must disarm the sequence");
}

#[test]
fn the_timeout_disarms() {
    let (mut m, _dir) = switch_test_model();
    press(&mut m, "m");
    m.update(Msg::LeaderTimeout(m.leader.seq));
    assert!(!m.leader.pending, "the timeout must disarm the sequence");
}

#[test]
fn alt_digit_still_switches() {
    let (mut m, _dir) = switch_test_model();
    m.update(Msg::Key(key("alt+2")));
    assert_eq!(m.active_profile_name(), "beta", "alt+2 should still switch to beta");
}

#[test]
fn glassroot_blocks_batch_only() {
    let (mut m, _dir) = switch_test_model();
    with_backend(&mut m, true);
    m.glassroot_mode = true;
    press(&mut m, "m");
    press(&mut m, "b");
    assert_ne!(m.mode, Mode::Batch, "batch mode must be unavailable in glassroot");
    press(&mut m, "m");
    press(&mut m, "2");
    assert_eq!(m.active_profile_name(), "beta", "profile switching stays allowed in glassroot");
}
