//! drako's broken_queue_test.go: broken decks are shown one by one, then
//! the rescue grid.

use std::path::{Path, PathBuf};

use super::setup::{cell, fresh_config_dir, grid, key, model_in, model_with};
use crate::lair::{self, ConfigBundle, ProfileInfo, ProfileParseError};
use crate::lair::testdir::TestDir;
use crate::settings::Config;
use crate::tui::model::{Mode, Model, Msg};

fn broken_err(name: &str) -> ProfileParseError {
    ProfileParseError { name: name.into(), path: format!("/tmp/{name}.profile.toml").into(), err: "SYNTAX ERROR: boom".into() }
}

fn queue_model(errs: Vec<ProfileParseError>) -> Model {
    let mut m = model_with(grid(1, 1, Vec::new()), Mode::Grid);
    m.profile.pending_errors = errs;
    m.profile.error_queue_active = true;
    m
}

fn title(m: &Model) -> String {
    m.active_detail.as_ref().map(|d| d.title.clone()).unwrap_or_default()
}

fn acked(m: &Model, name: &str) -> bool {
    m.profile.acknowledged.contains(&PathBuf::from(format!("/tmp/{name}.profile.toml")))
}

#[test]
fn presents_the_first_error() {
    let mut m = queue_model(vec![broken_err("alpha"), broken_err("beta")]);
    m.present_next_broken_profile();
    assert_eq!(m.mode, Mode::Info);
    assert!(title(&m).contains("alpha"), "the popup should present alpha, got {:?}", title(&m));
    assert_eq!(m.profile.pending_errors.len(), 1, "the queue should have consumed one entry");
    assert!(acked(&m, "alpha"), "a presented error must be marked acknowledged");
}

#[test]
fn skips_acknowledged() {
    let mut m = queue_model(vec![broken_err("alpha"), broken_err("beta")]);
    m.profile.acknowledged.insert("/tmp/alpha.profile.toml".into());
    m.present_next_broken_profile();
    assert!(title(&m).contains("beta"), "an acknowledged alpha must be skipped, got {:?}", title(&m));
}

#[test]
fn exhaustion_enters_rescue() {
    let mut m = queue_model(Vec::new()); // an active queue, nothing pending
    m.present_next_broken_profile();
    assert_eq!(m.mode, Mode::Grid, "the grid after exhaustion");
    assert!(!m.profile.error_queue_active, "the queue must deactivate once exhausted");
    assert!(!m.config.commands.is_empty(), "exhausting an active queue applies the rescue config (helper commands)");
}

#[test]
fn ack_walks_to_rescue() {
    let mut m = queue_model(vec![broken_err("alpha"), broken_err("beta")]);
    m.present_next_broken_profile();
    m.update_info_mode(&key("enter"));
    assert!(title(&m).contains("beta"), "the first ack should present beta, got {:?}", title(&m));
    m.update_info_mode(&key("enter"));
    assert!(
        m.mode == Mode::Grid && !m.profile.error_queue_active,
        "the second ack should exhaust the queue into the grid, mode = {:?} active = {}",
        m.mode,
        m.profile.error_queue_active
    );
}

// Exiting rescue reloads the config; with a broken config.toml the bundle
// still reports that error, but it was acknowledged on the way in. A drain
// that shows nothing must keep the config just applied instead of bouncing
// straight back into rescue.
#[test]
fn all_acknowledged_keeps_the_reloaded_config() {
    let mut m = queue_model(vec![broken_err("alpha")]);
    m.profile.acknowledged.insert("/tmp/alpha.profile.toml".into());
    let mut reloaded = grid(1, 1, vec![cell("my cell", "true", 0, "a")]);
    reloaded.apply_defaults();
    m.apply_config(reloaded);
    m.present_next_broken_profile();
    let names: Vec<_> = m.config.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["my cell"], "nothing was shown, so the reloaded config must survive");
    assert!(!m.profile.error_queue_active, "the queue must deactivate once exhausted");
}

// A profile that was fixed and later breaks again must be shown again, not
// skipped as already seen.
#[test]
fn apply_bundle_clears_acknowledged_once_fixed() {
    let mut m = queue_model(Vec::new());
    m.profile.acknowledged.insert("/tmp/alpha.profile.toml".into());
    let base = crate::settings::defaults();
    m.apply_bundle(&ConfigBundle { base: base.clone(), config: base, ..ConfigBundle::default() }); // nothing broken: alpha is fixed
    m.profile.pending_errors = vec![broken_err("alpha")];
    m.present_next_broken_profile();
    assert!(title(&m).contains("alpha"), "a re-broken alpha should be shown again, got {:?}", title(&m));
}

#[test]
fn apply_bundle_adopts_the_bundle() {
    let mut base = grid(1, 1, Vec::new());
    base.apply_defaults();
    let mut effective = base.clone();
    effective.commands = vec![cell("noop", "true", 0, "a")];
    let mut m = model_with(Config::default(), Mode::Grid);
    m.apply_bundle(&ConfigBundle {
        base,
        config: effective,
        profiles: ["alpha", "work"].map(|n| ProfileInfo { name: n.into(), ..ProfileInfo::default() }).to_vec(),
        active_index: 1,
        config_dir: "/tmp/cfg".into(),
        locked_name: "work".into(),
        ..ConfigBundle::default()
    });
    assert_eq!(m.active_profile_name(), "work");
    assert!(m.profile.locked && m.profile.pivot_name == "work", "the anchor was not adopted");
    assert_eq!(m.config.commands.len(), 1, "the effective config was not applied");
}

#[test]
fn apply_bundle_clamps_a_bad_active_index() {
    let base = crate::settings::defaults();
    let mut m = model_with(Config::default(), Mode::Grid);
    m.apply_bundle(&ConfigBundle {
        base: base.clone(),
        config: base,
        profiles: vec![ProfileInfo { name: "only".into(), ..ProfileInfo::default() }],
        active_index: 7,
        ..ConfigBundle::default()
    });
    assert_eq!(m.profile.active_index, 0, "an out-of-range index must clamp to 0");
}

// Background messages (resize, ticks) must not advance a queue already on
// screen; only the user's keypress does.
#[test]
fn waits_for_a_keypress() {
    let mut m = queue_model(vec![broken_err("alpha"), broken_err("beta"), broken_err("gamma")]);
    m.present_next_broken_profile();
    m.update(Msg::Resize(120, 40));
    assert!(title(&m).contains("alpha"), "a resize advanced the queue: showing {:?}", title(&m));
    m.update(Msg::Key(key("enter")));
    assert!(title(&m).contains("beta"), "one keypress should show beta, showing {:?}", title(&m));
    assert_eq!(m.profile.pending_errors.len(), 1, "gamma should still be pending");
}

// A clean reload under the error popup (the file got fixed) ends the queue;
// the next ordinary popup must not be mistaken for it and exit into rescue.
#[test]
fn a_clean_reload_ends_the_error_queue() {
    let mut cfg = grid(1, 1, vec![cell("hi", "echo hi", 0, "a")]);
    cfg.apply_defaults();
    let mut m = queue_model(vec![broken_err("alpha")]);
    m.apply_config(cfg.clone());
    m.present_next_broken_profile();
    m.apply_reloaded_bundle(&ConfigBundle { config: cfg, ..ConfigBundle::default() });
    m.update(Msg::Key(key("e"))); // explain "hi"
    m.update(Msg::Key(key("enter"))); // close it
    assert!(
        m.mode == Mode::Grid && m.config.commands[0].name == "hi",
        "closing an explain popup after the fix landed in {:?} on {:?}",
        m.mode,
        m.config.commands[0].name
    );
}

/// A fresh folder with a "work" deck anchored.
fn pinned_work_deck() -> TestDir {
    let dir = fresh_config_dir();
    dir.write("work.profile.toml", "x = 1\ny = 1\n[[commands]]\nname = \"hi\"\ncommand = \"echo hi\"\ncol = \"a\"\nrow = 0\n");
    lair::write_pivot_locked(dir.path(), "work").unwrap();
    dir
}

/// Writes a deck with a TOML syntax error.
fn break_deck(dir: &TestDir, name: &str) {
    dir.write(&format!("{name}.profile.toml"), "x = [\n");
}

/// Deletes the anchored deck and adds a broken one.
fn drop_work_and_break_another(dir: &TestDir) {
    std::fs::remove_file(dir.join("work.profile.toml")).unwrap();
    break_deck(dir, "bad");
}

/// The reload the watcher reports for rako's own write: clearing the dropped
/// deck's anchor in pivot.toml.
fn own_pivot_write(m: &mut Model, dir: &Path) {
    m.update(Msg::ConfigChanged(lair::pivot_file(dir)));
}

fn expect_broken_then_gone_line(m: &mut Model, line: &str) {
    assert!(title(m).contains("bad"), "want the broken-deck notice, got {:?}", title(m));
    m.update(Msg::Key(key("enter")));
    assert!(
        m.mode == Mode::Grid && m.profile.active_name() == "Rescue",
        "after the notice: {:?} on {:?}, want the Rescue grid",
        m.mode,
        m.profile.active_name()
    );
    assert!(m.profile.status_message.starts_with(line), "status line = {:?}, want it to start {line:?}", m.profile.status_message);
}

// Deleting the active deck while another is broken: the broken one gets its
// notice and the status line says the deck is gone, whether a reload or a
// new lap finds them.
#[test]
fn gone_line_with_a_broken_notice_on_reload() {
    let dir = pinned_work_deck();
    let mut m = model_in(dir.path());
    drop_work_and_break_another(&dir);
    m.update(Msg::ConfigChanged(dir.join("bad.profile.toml")));
    own_pivot_write(&mut m, dir.path());
    expect_broken_then_gone_line(&mut m, "work is no longer equipped");
}

// The watcher starts after the first lap's model, so only later laps see a
// reload for the first model's own pivot.toml write.
#[test]
fn gone_line_with_a_broken_notice_on_a_new_lap() {
    for later in [false, true] {
        let dir = pinned_work_deck();
        drop_work_and_break_another(&dir);
        let mut m = model_in(dir.path());
        if later {
            own_pivot_write(&mut m, dir.path());
        }
        expect_broken_then_gone_line(&mut m, "work is not equipped");
    }
}

// A deck that breaks while another's notice is up waits behind it.
#[test]
fn a_reload_queues_behind_the_notice_on_screen() {
    let dir = fresh_config_dir();
    break_deck(&dir, "one");
    let mut m = model_in(dir.path());
    break_deck(&dir, "two");
    m.update(Msg::ConfigChanged(dir.join("two.profile.toml")));
    for want in ["one", "two"] {
        assert!(title(&m).contains(want), "want {want}'s notice, got {:?}", title(&m));
        m.update(Msg::Key(key("enter")));
    }
    assert!(
        m.mode == Mode::Grid && m.profile.active_name() == "Rescue",
        "after both notices: {:?} on {:?}, want the Rescue grid",
        m.mode,
        m.profile.active_name()
    );
}
