//! drako's glassroot_test.go.

use super::setup::{cell, grid, key, model_with};
use crate::lair::{ConfigBundle, ProfileInfo, ProfileParseError};
use crate::tui::model::{Cmd, DetailState, Mode, Model, Msg};
use crate::tui::update::glassroot_rejects_bundle;

/// A grid-mode model with known bindings for every restricted action, in or
/// out of glassroot.
fn glassroot_model(glassroot: bool) -> Model {
    let mut cfg = grid(1, 1, vec![cell("A", "true", 0, "a")]);
    (cfg.keys.inventory, cfg.keys.path_grid_mode, cfg.keys.lock) = ("i".into(), "tab".into(), "r".into());
    let mut m = model_with(cfg, Mode::Grid);
    m.glassroot_mode = glassroot;
    m
}

// The glassroot property: every restricted key is a complete no-op — the
// mode does not change and no command is issued. One table guards the whole
// gate.
#[test]
fn glassroot_blocks_restricted_keys() {
    for (name, k) in [("inventory", "i"), ("path mode", "tab"), ("lock toggle", "r")] {
        let mut m = glassroot_model(true);
        let locked_before = m.profile.locked.clone();
        let cmds = m.update(Msg::Key(key(k)));
        assert_eq!(m.mode, Mode::Grid, "{name}: the key must be a no-op");
        assert!(cmds.is_empty(), "{name}: a blocked key issued {cmds:?}");
        assert_eq!(m.profile.locked, locked_before, "{name}: the anchor changed");
    }
    // Sanity: the same keys do act outside glassroot, so the table above is
    // testing the gate, not dead bindings.
    let mut m = glassroot_model(false);
    m.update(Msg::Key(key("i")));
    assert_eq!(m.mode, Mode::Inventory, "the inventory key works without glassroot");
    let mut m = glassroot_model(false);
    m.update(Msg::Key(key("tab")));
    assert_eq!(m.mode, Mode::Path, "the path key works without glassroot");
}

#[test]
fn glassroot_blocks_clipboard() {
    let mut m = glassroot_model(true);
    (m.mode, m.previous_mode) = (Mode::Info, Mode::Grid);
    m.active_detail = Some(DetailState { value: "secret".into(), ..DetailState::default() });
    let cmds = m.update_info_mode(&key("y"));
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::Copy(_))), "a clipboard command in glassroot: {cmds:?}");
    assert_eq!(m.mode, Mode::Info, "y is ignored, the popup stays");
}

// A broken profile in glassroot ends the session through the normal
// shutdown, with exit code 1.
#[test]
fn glassroot_fail_quits_with_exit_code() {
    let mut m = glassroot_model(true);
    let cmds = m.fail_glassroot();
    assert!(m.quitting && m.exit_code == 1, "quitting={} exit_code={}, want true/1", m.quitting, m.exit_code);
    assert_eq!(cmds, [Cmd::Quit]);
}

// Glassroot refuses to show a bundle with broken profiles (TOML details) or
// zero equipped profiles (the rescue grid's config-editing cells).
#[test]
fn glassroot_rejects_bundles() {
    let kiosk = || vec![ProfileInfo { name: "kiosk".into(), ..ProfileInfo::default() }];
    for (name, bundle, want) in [
        ("healthy", ConfigBundle { profiles: kiosk(), ..ConfigBundle::default() }, false),
        (
            "broken profile",
            ConfigBundle {
                profiles: kiosk(),
                broken: vec![ProfileParseError { name: "bad".into(), ..ProfileParseError::default() }],
                ..ConfigBundle::default()
            },
            true,
        ),
        ("zero profiles (rescue grid)", ConfigBundle::default(), true),
    ] {
        assert_eq!(glassroot_rejects_bundle(&bundle), want, "{name}");
    }
}

// The explain popup offers copy only where copy works.
#[test]
fn info_help_names_copy_only_where_allowed() {
    let (plain, scrolling) = glassroot_model(true).info_help();
    assert!(!format!("{plain}{scrolling}").contains("copy"), "glassroot help offers copy: {plain:?} / {scrolling:?}");
    let (plain, scrolling) = glassroot_model(false).info_help();
    assert!(plain.contains("y copy") && scrolling.contains("y copy"), "help does not offer copy: {plain:?} / {scrolling:?}");
}
