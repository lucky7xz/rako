//! drako's lap_test.go: what a relaunch after a command carries over.

use super::setup::{deck, key, model_in, setup_in};
use crate::lair::testdir::TestDir;
use crate::tui::model::{Mode, Msg, Session};
use crate::tui::update::initial_model;
use std::path::PathBuf;

/// A folder holding one good and one broken profile.
fn lap_config() -> TestDir {
    let dir = TestDir::new();
    dir.write("good.profile.toml", "x = 1\ny = 1\n[[commands]]\nname = \"hi\"\ncommand = \"echo hi\"\nrow = 0\ncol = \"a\"\n");
    dir.write("broken.profile.toml", "x = [oops\n");
    dir
}

// An error the user dismissed stays dismissed when a command run relaunches
// the TUI, instead of popping up again (and dropping into rescue) every lap.
#[test]
fn a_dismissed_error_stays_dismissed_across_laps() {
    let dir = lap_config();
    let mut first = model_in(dir.path());
    assert_eq!(first.mode, Mode::Info, "setup: lap 1 should show the broken profile");
    first.update(Msg::Key(key("enter"))); // dismiss
    let second = initial_model(setup_in(dir.path(), false), first.session());
    assert_eq!(second.mode, Mode::Grid, "lap 2 re-showed the dismissed error");
}

// A profile that broke again after being fixed is news: its error shows again.
#[test]
fn a_rebroken_profile_shows_again_next_lap() {
    let dir = lap_config();
    let old = PathBuf::from("/elsewhere/old.profile.toml");
    let mut carried = Session::default();
    carried.acknowledged.insert(old.clone());
    let m = initial_model(setup_in(dir.path(), false), carried);
    assert_eq!(m.mode, Mode::Info, "an error not acknowledged before must show");
    assert!(!m.profile.acknowledged.contains(&old), "an acknowledgment for a file no longer broken must be dropped");
}

/// Equipped profiles alpha and work, nothing broken.
fn two_decks() -> TestDir {
    let dir = TestDir::new();
    for name in ["alpha", "work"] {
        dir.write(&format!("{name}.profile.toml"), &deck(&format!("{name}-cell")));
    }
    dir
}

// Stashing the session's profile says so once, accurately: rako moved to
// another equipped deck. Later reloads must not say it again.
#[test]
fn a_gone_session_profile_is_said_once() {
    let dir = two_decks();
    let mut m = initial_model(setup_in(dir.path(), false), Session { profile: "work".into(), ..Session::default() });
    assert_eq!(m.active_profile_name(), "work", "setup");
    m.profile.session_profile = "work".into(); // as an explicit switch leaves it
    std::fs::rename(dir.join("work.profile.toml"), dir.join("inventory/work.profile.toml")).unwrap();

    m.update(Msg::ConfigChanged(PathBuf::new()));
    let want = "work is no longer equipped · now on alpha";
    assert!(m.mode == Mode::Grid && m.profile.status_message == want, "{:?}, status {:?}; want the grid and {want:?}", m.mode, m.profile.status_message);

    m.profile.status_message.clear(); // its time is up
    m.update(Msg::ConfigChanged(PathBuf::new())); // any later change
    assert_eq!(m.profile.status_message, "", "a later reload said it again");
}

// config.toml can name a deck that was later stashed; nothing rewrites it, so
// every load asks for it again. A fresh start says so; a reload and a lap of
// the same session, which were never on that deck, do not.
#[test]
fn an_unequipped_config_profile_is_said_at_the_start() {
    let dir = two_decks();
    model_in(dir.path()); // bootstraps config.toml
    let cfg = dir.join("config.toml");
    let raw = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("profile = \"work\"\n{raw}")).unwrap();
    std::fs::rename(dir.join("work.profile.toml"), dir.join("inventory/work.profile.toml")).unwrap();

    let mut m = model_in(dir.path());
    let want = "work is not equipped · now on alpha";
    assert!(m.mode == Mode::Grid && m.profile.status_message == want, "{:?}, status {:?}; want the grid and {want:?}", m.mode, m.profile.status_message);
    m.profile.status_message.clear(); // its time is up
    m.update(Msg::ConfigChanged(PathBuf::new()));
    assert_eq!(m.profile.status_message, "", "a reload said it again");
    let lap = initial_model(setup_in(dir.path(), false), m.session());
    assert_eq!(lap.profile.status_message, "", "the next lap said it again");
}

// after_edit applies the same glassroot policy as every other reload: zero
// equipped profiles would expose the rescue grid, so the session ends.
#[test]
fn after_edit_in_glassroot_rejects_an_empty_bundle() {
    let dir = two_decks();
    let mut m = initial_model(setup_in(dir.path(), true), Session::default());
    assert!(!m.quitting, "setup: two good decks should start a glassroot session");
    for e in std::fs::read_dir(dir.path()).unwrap().flatten() {
        if e.file_name().to_string_lossy().ends_with(".profile.toml") {
            std::fs::remove_file(e.path()).unwrap(); // bootstrap added core next to alpha and work
        }
    }
    m.after_edit(None, &dir.join("alpha.profile.toml"));
    assert!(m.quitting && m.exit_code == 1, "glassroot kept running on the rescue grid (quitting = {})", m.quitting);
}
