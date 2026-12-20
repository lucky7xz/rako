//! drako's inventory_lock_test.go: the anchored profile stays where it is.

use super::setup::{edit_inventory_model, key, send};
use crate::lair::ProfileInfo;
use crate::tui::inventory::Focus;
use crate::tui::model::Mode;

// Stashing the anchored profile would leave pivot.toml aimed at something no
// longer equipped, which drops the next launch into the rescue grid; and it
// was a way around the delete guard: stash, apply, let the reload clear the
// stale anchor, then delete freely.
#[test]
fn refuses_to_lift_the_anchored_profile() {
    let (mut m, _dir) = edit_inventory_model();
    m.profile.pivot_name = "eq".into();
    m.inventory.focus = Focus::Visible;
    send(&mut m, &[key(" ")]);
    assert!(m.inventory.state.held_item.is_none(), "the anchored profile must not be liftable");
    assert_eq!(m.inventory.state.visible, ["eq.profile.toml"], "visible must be untouched");
    let status = &m.inventory.status;
    assert!(status.contains("Anchored profile"), "status = {status:?}, want it to mention the anchor");
    // The remedy has to point at the grid, since r does not work here.
    assert!(status.contains("grid"), "status = {status:?}, want it to send the user to the grid");
}

#[test]
fn an_unanchored_profile_still_lifts() {
    let (mut m, _dir) = edit_inventory_model();
    m.profile.pivot_name = "something-else".into();
    m.inventory.focus = Focus::Visible;
    send(&mut m, &[key(" ")]);
    assert_eq!(m.inventory.state.held_item.as_deref(), Some("eq.profile.toml"), "an unanchored profile must still lift");
}

// The anchor acts on the active profile, so offering it from the inventory
// would pin something other than the item under the cursor.
#[test]
fn the_anchor_key_is_grid_only() {
    let (mut m, dir) = edit_inventory_model();
    send(&mut m, &[key("r")]);
    assert_eq!(m.profile.pivot_name, "", "the inventory must ignore r");
    assert!(!dir.join("pivot.toml").exists(), "r in the inventory must not write pivot.toml");

    let (mut m, dir) = edit_inventory_model();
    m.mode = Mode::Grid;
    m.grid_nav.grid = vec![vec!["A".into()]];
    m.profile.profiles = vec![ProfileInfo { name: "eq".into(), ..ProfileInfo::default() }];
    send(&mut m, &[key("r")]);
    assert_eq!(m.profile.pivot_name, "eq", "the grid still anchors");
    assert!(dir.join("pivot.toml").exists(), "the grid should have written pivot.toml");
}
