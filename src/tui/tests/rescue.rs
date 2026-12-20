//! drako's rescue_test.go.

use super::setup::{grid, key, model_with};
use crate::equip::InventoryState;
use crate::lair::ProfileInfo;
use crate::tui::inventory::Focus;
use crate::tui::model::Mode;

// The Rescue button shows the rescue grid, so nothing may still claim the
// deck it replaced: not the footer, not RAKO_PROFILE (active_profile_name).
#[test]
fn the_rescue_button_leaves_no_active_profile() {
    let mut m = model_with(grid(1, 1, Vec::new()), Mode::Inventory);
    m.profile.profiles = ["alpha", "beta"].map(|n| ProfileInfo { name: n.into(), ..ProfileInfo::default() }).to_vec();
    let equipped = vec!["alpha.profile.toml".to_string(), "beta.profile.toml".to_string()];
    m.inventory.state = InventoryState::new(&equipped, &[], 9);
    m.inventory.focus = Focus::Rescue;
    m.inventory.seen = [equipped, Vec::new()];

    m.update_inventory_mode(&key("enter"));
    assert_eq!(m.config.commands[0].name, "Exit Rescue Mode", "setup: the rescue grid should be showing");
    assert_eq!(m.profile.active_name(), "Rescue", "the footer names a deck over the rescue grid");
    assert_eq!(m.active_profile_name(), "", "rescue cells would run with RAKO_PROFILE set");
}
