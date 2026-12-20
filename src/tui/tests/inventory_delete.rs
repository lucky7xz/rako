//! drako's inventory_delete_test.go: trashing a deck takes its typed name.

use super::setup::{edit_inventory_model, key, send, typed};
use crate::equip::List;
use crate::lair::testdir::TestDir;
use crate::tui::inventory::Focus;
use crate::tui::model::Mode;

/// The files sitting in the config folder's trash.
fn trashed(dir: &TestDir) -> Vec<String> {
    std::fs::read_dir(dir.join("trash"))
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

#[test]
fn the_right_name_trashes_the_file() {
    let (mut m, dir) = edit_inventory_model();
    send(&mut m, &[key("delete")]);
    let pending = m.inventory.pending.as_ref().expect("delete should arm a confirmation");
    assert_eq!(pending.name, "eq", "prompt name");

    send(&mut m, &[typed("eq"), key("enter")]);
    assert!(!dir.join("eq.profile.toml").exists(), "the profile file should be gone from the config folder");
    let got = trashed(&dir);
    assert!(got.len() == 1 && got[0].starts_with("eq.profile.toml."), "trash = {got:?}, want one timestamped eq.profile.toml");
    assert!(m.inventory.state.visible.is_empty(), "visible = {:?}, want empty", m.inventory.state.visible);
    assert!(m.inventory.pending.is_none(), "the confirmation should be cleared after deleting");
}

#[test]
fn a_wrong_name_deletes_nothing() {
    let (mut m, dir) = edit_inventory_model();
    send(&mut m, &[key("delete"), typed("nope"), key("enter")]);
    assert!(dir.join("eq.profile.toml").exists(), "the profile file must survive a mistyped name");
    assert!(trashed(&dir).is_empty(), "trash = {:?}, want empty", trashed(&dir));
    assert!(!m.inventory.status.is_empty(), "a mismatch should say so");
}

#[test]
fn esc_cancels() {
    let (mut m, dir) = edit_inventory_model();
    send(&mut m, &[key("delete"), typed("eq"), key("esc")]);
    assert!(m.inventory.pending.is_none(), "esc should disarm the confirmation");
    assert!(dir.join("eq.profile.toml").exists(), "the profile file must survive a cancel");
}

#[test]
fn backspace_edits_the_typed_name() {
    let (mut m, _dir) = edit_inventory_model();
    send(&mut m, &[key("delete"), typed("eqx"), key("backspace")]);
    assert_eq!(m.inventory.pending.as_ref().unwrap().typed, "eq");
}

// 'q' leaves the inventory normally, so it has to stop doing that while a
// name is being typed or no profile containing one could be confirmed.
#[test]
fn q_types_a_letter_instead_of_leaving() {
    let (mut m, _dir) = edit_inventory_model();
    send(&mut m, &[key("delete"), key("q")]);
    assert_eq!(m.mode, Mode::Inventory, "q must not leave the inventory while a name is being typed");
    assert_eq!(m.inventory.pending.as_ref().map(|p| p.typed.as_str()), Some("q"), "q should have been typed into the prompt");
}

#[test]
fn the_name_is_matched_loosely() {
    let (mut m, dir) = edit_inventory_model();
    // normalize_name lowercases and strips the suffix, so both are accepted.
    send(&mut m, &[key("delete"), typed("EQ.profile.toml"), key("enter")]);
    assert!(!dir.join("eq.profile.toml").exists(), "a differently-cased name with the suffix should still match");
}

#[test]
fn guards() {
    // Glassroot is a no-op.
    let (mut m, _dir) = edit_inventory_model();
    m.glassroot_mode = true;
    send(&mut m, &[key("delete")]);
    assert!(m.inventory.pending.is_none(), "glassroot must not arm a delete");

    // A held item blocks it.
    let (mut m, _dir) = edit_inventory_model();
    m.inventory.state.pick_up_item(List::Visible, 0).unwrap();
    send(&mut m, &[key("delete")]);
    assert!(m.inventory.pending.is_none(), "a delete must not arm mid-drag");
    assert!(m.inventory.status.contains("held item"), "status = {:?}, want it to mention the held item", m.inventory.status);

    // The anchored profile is refused.
    let (mut m, _dir) = edit_inventory_model();
    m.profile.pivot_name = "eq".into();
    send(&mut m, &[key("delete")]);
    assert!(m.inventory.pending.is_none(), "the anchored profile must not be deletable");
    assert!(m.inventory.status.contains("Anchored profile"), "status = {:?}, want it to mention the anchor", m.inventory.status);

    // A button row arms nothing.
    let (mut m, _dir) = edit_inventory_model();
    m.inventory.focus = Focus::Apply;
    send(&mut m, &[key("delete")]);
    assert!(m.inventory.pending.is_none(), "the button rows have no profile to delete");
}
