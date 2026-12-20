//! drako's inventory_apply_test.go. Its first test checks that keys pressed
//! before bubbletea runs Apply's command do not change what is written;
//! rako writes at the press itself, so there is no later.

use super::setup::{edit_inventory_model, key, model_in, press};
use crate::equip::List;
use crate::lair::{self, testdir::TestDir};
use crate::tui::inventory::Focus;
use crate::tui::model::{Cmd, Mode, Msg};

// A lifted profile is in neither list, so applying would stash it. Apply
// waits for the item to be placed, as edit, delete and the spec picker do.
#[test]
fn apply_is_refused_while_holding() {
    let (mut m, dir) = edit_inventory_model();
    dir.write("beta.profile.toml", "x = 1\ny = 1\n");
    m.inventory = crate::tui::inventory::InventoryModel::init(dir.path());
    let at = m.inventory.state.visible.iter().position(|f| f == "beta.profile.toml").unwrap();
    m.inventory.state.pick_up_item(List::Visible, at).unwrap(); // lift beta
    m.inventory.focus = Focus::Apply;
    let cmds = m.update_inventory_mode(&key("enter"));
    for c in cmds {
        if let Cmd::Send(msg) = c {
            m.update(msg);
        }
    }
    assert!(dir.join("beta.profile.toml").exists(), "Apply while holding beta stashed it");
    assert!(!m.inventory.status.is_empty(), "a refused Apply should say why");
}

// Apply means the user is done, so its reload closes the inventory. A file
// changing on disk leaves it open.
#[test]
fn apply_closes_the_inventory() {
    let dir = TestDir::new();
    let mut m = model_in(dir.path());
    press(&mut m, "i");
    assert_eq!(m.mode, Mode::Inventory, "i did not open the inventory");
    m.inventory.focus = Focus::Apply;
    press(&mut m, "enter");
    assert_eq!(m.mode, Mode::Grid, "after Apply, want the grid");
}

// An unreadable pivot.toml is reported, never replaced, so Apply must say
// the order wasn't saved instead of closing as if it was.
#[test]
fn apply_reports_an_unsaved_order() {
    let dir = TestDir::new();
    let mut m = model_in(dir.path());
    press(&mut m, "i");
    assert!(m.mode == Mode::Inventory && m.inventory.err.is_none(), "i did not open the inventory: {:?}, {:?}", m.mode, m.inventory.err);
    std::fs::write(lair::pivot_file(&m.profile.config_dir), "locked = [\n").unwrap();
    m.inventory.focus = Focus::Apply;
    press(&mut m, "enter");
    assert!(
        m.mode == Mode::Inventory && m.inventory.err.as_deref().is_some_and(|e| e.contains("pivot.toml")),
        "after Apply: {:?}, err = {:?}; want the unsaved order on screen",
        m.mode,
        m.inventory.err
    );
}

// Apply rearranges profiles; it does not switch them. Equipping a profile in
// front of the one on screen used to land on the newcomer, because the reload
// asked for no profile and got the first in the new order.
#[test]
fn apply_keeps_the_profile_on_screen() {
    let dir = TestDir::new();
    let mut m = model_in(dir.path());
    press(&mut m, "i");
    // Lift the first inventory profile and drop it in front of core, then Apply.
    for k in ["down", " ", "up", " ", "down", "down", "enter"] {
        press(&mut m, k);
    }
    let names: Vec<&str> = m.profile.profiles.iter().map(|p| p.name.as_str()).collect();
    assert!(names.len() == 2 && names[1] == "core", "setup: want a profile equipped in front of core, got {names:?}");
    assert_eq!(m.profile.active_name(), "core", "after Apply the screen shows the newcomer, want core, where the user was");
    // Apply's own pivot.toml write comes back through the watcher.
    m.update(Msg::ConfigChanged(lair::pivot_file(&m.profile.config_dir)));
    assert_eq!(m.profile.active_name(), "core", "after the watcher's reload");
}
