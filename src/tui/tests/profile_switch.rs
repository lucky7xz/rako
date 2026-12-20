//! drako's profile_switch_test.go.

use super::setup::{key, switch_test_model};
use crate::lair::ProfileInfo;
use crate::tui::model::{Model, Msg, Setup};

#[test]
fn a_switch_tracks_the_session_without_touching_the_environment() {
    let before = std::env::var_os("RAKO_PROFILE");
    let (mut m, _dir) = switch_test_model();
    assert!(m.switch_to_profile_index(1), "switch to beta failed");
    assert_eq!(m.active_profile_name(), "beta");
    assert_eq!(m.profile.session_profile, "beta", "the reload handshake");
    assert_eq!(std::env::var_os("RAKO_PROFILE"), before, "switching profiles must not change the process environment");
}

#[test]
fn active_profile_name_with_no_profiles() {
    assert_eq!(Model::empty(Setup::default()).active_profile_name(), "");
}

// leader+digit past the last profile is a no-op, like modifier+digit;
// switch_to_profile_index's wraparound is for cycling only.
#[test]
fn leader_digit_past_the_last_profile_is_a_noop() {
    let (mut m, _dir) = switch_test_model();
    m.profile.active_index = 1;
    m.handle_leader_continuation(&key("3"));
    assert_eq!(m.active_profile_name(), "beta", "leader+3 with 2 profiles must stay on beta");
}

// o and p cycle through the equipped profiles, wrapping at both ends and
// skipping a profile whose file is gone.
#[test]
fn the_cycle_wraps_and_skips_missing() {
    let (mut m, dir) = switch_test_model(); // alpha, beta
    dir.write("gamma.profile.toml", "x = 1\ny = 1\n");
    m.profile.profiles.push(ProfileInfo {
        name: "gamma".into(),
        path: dir.join("gamma.profile.toml"),
        profile: crate::profile::File { x: 1, y: 1, ..crate::profile::File::default() },
        ..ProfileInfo::default()
    });
    for (k, want) in [("p", "beta"), ("p", "gamma"), ("p", "alpha"), ("o", "gamma")] {
        m.update(Msg::Key(key(k)));
        assert_eq!(m.active_profile_name(), want, "after {k}");
    }
    std::fs::remove_file(&m.profile.profiles[1].path).unwrap(); // beta's file
    m.update(Msg::Key(key("p"))); // gamma → alpha
    m.update(Msg::Key(key("p"))); // alpha → gamma: beta is skipped
    assert_eq!(m.active_profile_name(), "gamma", "p past a missing profile");
}
