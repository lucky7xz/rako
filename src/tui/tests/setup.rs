//! drako's setup_test.go: the Setup app::run would build, and keys replayed
//! through update.

use std::path::Path;

use crate::host;
use crate::launch::Selection;
use crate::profile::{Command, CommandItem};
use crate::settings::Config;
use crate::tui::key::Key;
use crate::tui::model::{Cmd, Mode, Model, Msg, Session, Setup};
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

/// A model on cfg (defaults filled in) in mode, with nothing loaded from disk:
/// drako's Model{Config: cfg, styles: BuildStyles(cfg, ""), gridNav: …}.
pub(super) fn model_with(mut cfg: Config, mode: Mode) -> Model {
    cfg.apply_defaults();
    // A folder that is never there: no themes.toml is read.
    let setup = Setup { config_dir: "/nonexistent/rako-test".into(), ..Setup::default() };
    let mut m = Model::empty(setup);
    m.apply_config(cfg);
    m.mode = mode;
    m
}

/// A config of x by y with these cells.
pub(super) fn grid(x: i64, y: i64, commands: Vec<Command>) -> Config {
    Config { x, y, commands, ..Config::default() }
}

/// A cell at col and row that runs command.
pub(super) fn cell(name: &str, command: &str, row: i64, col: &str) -> Command {
    Command { name: name.into(), command: command.into(), row, col: col.into(), ..Command::default() }
}

/// A folder cell at col and row holding items (name, command).
pub(super) fn folder(name: &str, row: i64, col: &str, items: &[(&str, &str)]) -> Command {
    let items = items
        .iter()
        .map(|(n, c)| CommandItem { name: n.to_string(), command: c.to_string(), ..CommandItem::default() })
        .collect();
    Command { name: name.into(), row, col: col.into(), items, ..Command::default() }
}

/// The selection of the first cell called name, or of item n (1-based) of
/// its folder; a cell the config lacks selects past the end.
pub(super) fn pick_named(m: &Model, name: &str, item: usize) -> Selection {
    let n = m.config.commands.iter().position(|c| c.name == name).map_or(m.config.commands.len() + 1, |i| i + 1);
    Selection { n, item }
}

/// The key called name, as update gets it.
pub(super) fn key(name: &str) -> Key {
    Key::named(name)
}

/// An inventory with one equipped profile (eq) and one stashed (st), read
/// from a folder of its own; the folder lives as long as the TestDir (drako's
/// editInventoryModel).
pub(super) fn edit_inventory_model() -> (Model, crate::lair::testdir::TestDir) {
    let dir = crate::lair::testdir::TestDir::new();
    let valid = "x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncol = \"A\"\nrow = 0\n";
    dir.write("eq.profile.toml", valid);
    dir.write("inventory/st.profile.toml", valid);
    let mut cfg = Config::default();
    (cfg.keys.edit_file, cfg.keys.delete, cfg.keys.lock) = ("e".into(), "delete".into(), "r".into());
    let mut m = model_with(cfg, Mode::Inventory);
    m.profile.config_dir = dir.path().to_path_buf();
    m.inventory = crate::tui::inventory::InventoryModel::init(dir.path());
    (m, dir)
}

/// Drives keys through the top-level update, as the loop does.
pub(super) fn send(m: &mut Model, keys: &[Key]) {
    for k in keys {
        m.update(Msg::Key(k.clone()));
    }
}

/// What typing text sends.
pub(super) fn typed(text: &str) -> Key {
    Key::typed(text)
}

/// A config folder bootstrapped the way a first launch does it.
pub(super) fn fresh_config_dir() -> crate::lair::testdir::TestDir {
    let dir = crate::lair::testdir::TestDir::new();
    let s = setup_in(dir.path(), false);
    crate::lair::load_config(&s.config_dir, &s.targets, &s.profile).unwrap();
    dir
}

/// A one-cell deck called name, its cell called cell.
pub(super) fn deck(cell: &str) -> String {
    format!("x = 1\ny = 1\n[[commands]]\nname = \"{cell}\"\ncommand = \"true\"\nrow = 0\ncol = \"a\"\n")
}

/// Profiles alpha and beta, each a 1x1 file in a folder of its own, on
/// alpha; the folder lives as long as the TestDir (drako's switchTestModel).
pub(super) fn switch_test_model() -> (Model, crate::lair::testdir::TestDir) {
    let dir = crate::lair::testdir::TestDir::new();
    let mut m = model_with(Config { x: 1, y: 1, ..Config::default() }, Mode::Grid);
    for name in ["alpha", "beta"] {
        let rel = format!("{name}.profile.toml");
        dir.write(&rel, "x = 1\ny = 1\n");
        m.profile.profiles.push(crate::lair::ProfileInfo {
            name: name.into(),
            path: dir.join(&rel),
            profile: crate::profile::File { x: 1, y: 1, ..crate::profile::File::default() },
            ..crate::lair::ProfileInfo::default()
        });
    }
    m.profile.base = m.config.clone();
    (m, dir)
}
