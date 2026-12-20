//! drako's inventory_apply_test.go.

use super::setup::{model_in, press};
use crate::lair::{self, testdir::TestDir};
use crate::tui::model::Msg;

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
