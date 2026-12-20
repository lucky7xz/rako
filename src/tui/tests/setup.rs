//! drako's setup_test.go: the Setup app::run would build, and keys replayed
//! through update.

use std::path::Path;

use crate::host;
use crate::tui::key::Key;
use crate::tui::model::{Cmd, Model, Msg, Session, Setup};
use crate::tui::update::initial_model;

/// The Setup app::run would build, for a config folder of the test's own
/// (drako points XDG_CONFIG_HOME at a temp folder; tests here run in threads,
/// so the folder is handed over instead).
pub(super) fn setup_in(config_dir: &Path, glassroot: bool) -> Setup {
    Setup {
        config_dir: config_dir.to_path_buf(),
        targets: host::targets().to_vec(),
        profile: String::new(),
        glassroot,
    }
}

/// A first lap's model on a fresh config folder.
pub(super) fn model_in(config_dir: &Path) -> Model {
    initial_model(setup_in(config_dir, false), Session::default())
}

/// Presses the key called name, then feeds back what update sends at once
/// (Cmd::Send), as the loop does.
pub(super) fn press(m: &mut Model, name: &str) {
    let mut queue = vec![Msg::Key(Key::named(name))];
    while let Some(msg) = queue.pop() {
        for cmd in m.update(msg) {
            if let Cmd::Send(next) = cmd {
                queue.push(next);
            }
        }
    }
}
