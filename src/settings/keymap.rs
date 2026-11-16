//! The key table: which key does what on which screen. It is the one
//! description of rako's keys. The TUI acts on it (a screen's handler asks
//! act), the key sheet prints it, and rako check reads it to say which
//! bindings cannot work.
//!
//! A screen's binds stand in the order they are asked: the first that claims
//! a key gets it. That order only shows when two binds claim one key, which
//! is what rako check warns about.

use super::{Config, InputConfig};

/// What a screen does with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Action {
    #[default]
    NoAction,
    Quit, // ctrl+c
    LockSession,
    Help,
    PinDeck,
    SwitchDeck, // the modifier chord, alt+1-9
    PickDeck,   // the leader, then 1-9
    PrevDeck,
    NextDeck,
    Leader,
    Batch, // the leader, then b
    Jump,  // 1-9
    Back,  // q, esc
    OpenInventory,
    PathMode,
    Move,    // any direction
    MoveV,   // up, down
    MoveH,   // left, right
    Descend, // down, from the path bar into the folders below it
    Explain,
    Confirm, // enter, space
    Mark,
    Launch,
    Search,
    ToggleHidden,
    Specs,
    Edit,
    Trash,
    Scroll,
    Copy,
    Close,
}

/// One line of the table: these keys do this.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bind {
    /// Its name under [keys] in config.toml; "" for a key rako fixes.
    pub setting: &'static str,
    /// As the terminal names them.
    pub keys: Vec<String>,
    /// Claims every key: what the screen does with the rest.
    pub any: bool,
    pub act: Action,
    /// How the key sheet writes the keys; "" writes keys.
    pub show: String,
    /// The key sheet's words for it.
    pub does: &'static str,
    /// Glassroot blocks it.
    pub gated: bool,
}

impl Bind {
    /// The keys as the key sheet writes them.
    pub fn label(&self) -> String {
        if self.show.is_empty() { self.keys.join(" ") } else { self.show.clone() }
    }

    fn claims(&self, key: &str) -> bool {
        self.any || self.keys.iter().any(|k| k == key)
    }
}

/// A state of the TUI with its own answer to a key.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    /// As rako check calls it.
    pub name: &'static str,
    /// The key sheet section it is listed in.
    pub sheet: &'static str,
    /// What q does here, for the footer; "" when q is not its own key.
    pub q: &'static str,
    pub binds: Vec<Bind>,
}

impl Screen {
    /// The bind that gets key on this screen: the first to claim it.
    pub fn find(&self, key: &str) -> Option<&Bind> {
        self.binds.iter().find(|b| b.claims(key))
    }

    /// What key does on this screen.
    pub fn act(&self, key: &str) -> Action {
        self.find(key).map_or(Action::NoAction, |b| b.act)
    }

    /// The screen's first bind for act, for the key sheet.
    pub fn bind(&self, act: Action) -> Option<&Bind> {
        self.binds.iter().find(|b| b.act == act)
    }
}

/// Names a screen of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenId {
    /// Every state where the keyboard is not the table's: a text field, the
    /// lock screen, a message any key dismisses. Only the keys that work
    /// everywhere remain.
    Typing,
    Grid,
    GridLeader, // the grid, after the leader key
    Folder,
    FolderLeader,  // a folder, after the leader key
    FolderMarking, // a folder, marking items for a batch
    BatchMarking,  // the grid, marking cells for a batch
    BatchLayout,   // the batch layout dialog
    PathBar,
    PathChildren,
    Inventory,
    InventorySpecs, // the inventory's spec picker
    ExplainPopup,
}

impl ScreenId {
    /// Every screen, in the table's order.
    pub const ALL: [ScreenId; 13] = [
        ScreenId::Typing,
        ScreenId::Grid,
        ScreenId::GridLeader,
        ScreenId::Folder,
        ScreenId::FolderLeader,
        ScreenId::FolderMarking,
        ScreenId::BatchMarking,
        ScreenId::BatchLayout,
        ScreenId::PathBar,
        ScreenId::PathChildren,
        ScreenId::Inventory,
        ScreenId::InventorySpecs,
        ScreenId::ExplainPopup,
    ];
}

fn fixed(keys: &[&str], act: Action, show: &str, does: &'static str) -> Bind {
    Bind { keys: keys.iter().map(|k| k.to_string()).collect(), act, show: show.to_string(), does, ..Bind::default() }
}

fn set(setting: &'static str, key: &str, act: Action, does: &'static str) -> Bind {
    Bind { setting, keys: vec![key.to_string()], act, does, ..Bind::default() }
}

fn gate(mut b: Bind) -> Bind {
    b.gated = true;
    b
}

const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

impl Config {
    /// The key table for one screen under this config, which must have its
    /// defaults applied.
    pub fn screen(&self, id: ScreenId) -> Screen {
        use Action::*;
        let k = &self.keys;
        let m = &self.numb_modifier;

        let all = |sets: &[&Vec<String>]| -> Vec<String> { sets.iter().flat_map(|s| s.iter().cloned()).collect() };
        let move_v = |does| Bind {
            keys: all(&[&k.nav_up, &k.nav_down]),
            act: MoveV,
            show: k.move_label("↑↓", "ws", "kj"),
            does,
            ..Bind::default()
        };
        let move_h = |does| Bind {
            keys: all(&[&k.nav_left, &k.nav_right]),
            act: MoveH,
            show: k.move_label("←→", "ad", "hl"),
            does,
            ..Bind::default()
        };
        let move_any = || Bind {
            keys: all(&[&k.nav_up, &k.nav_down, &k.nav_left, &k.nav_right]),
            act: Move,
            show: k.move_label("←↑↓→", "wasd", "hjkl"),
            does: "move",
            ..Bind::default()
        };
        let back = |does| fixed(&["q", "esc"], Back, "esc q", does);
        let confirm = |does| fixed(&["enter", " "], Confirm, "enter", does);

        // These work wherever you are, typing included.
        let always = vec![
            fixed(&["ctrl+c"], Quit, "", "quit"),
            fixed(&[&format!("{m}+{}", k.session_lock)], LockSession, "", "lock session"),
        ];
        let help = || set("help", &k.help, Help, "this sheet");
        // These act on the deck in use, so they belong to the grid alone.
        let decks = || {
            vec![
                gate(set("lock", &k.lock, PinDeck, "anchor profile")),
                Bind {
                    keys: DIGITS.iter().map(|d| format!("{m}+{d}")).collect(),
                    act: SwitchDeck,
                    show: format!("{m}+1-9"),
                    does: "switch profile",
                    ..Bind::default()
                },
                set("profile_prev", &k.profile_prev, PrevDeck, "previous profile"),
                set("profile_next", &k.profile_next, NextDeck, "next profile"),
            ]
        };
        let leader = || set("leader", &k.leader, Leader, "leader");
        let explain = || set("explain", &k.explain, Explain, "explain");
        let mark = || fixed(&[" "], Mark, "space", "mark");
        let launch = |does| fixed(&["enter"], Launch, "", does);
        let jump = |show, does| fixed(&DIGITS, Jump, show, does);
        let path_keys = || vec![set("path_search", &k.path_search, Search, "search")];
        let path_rest = || {
            vec![
                set("path_grid_mode", &k.path_grid_mode, PathMode, "back to grid"),
                confirm("cd"),
                set("toggle_hidden", &k.toggle_hidden, ToggleHidden, "hidden files"),
            ]
        };
        let path_back = || fixed(&["q", "esc"], Back, &format!("{} esc q", k.path_grid_mode), "back to grid");
        let leader_b = |does| gate(fixed(&["b"], Batch, &format!("{} b", k.leader), does));

        let (name, sheet, q, binds): (_, _, _, Vec<Vec<Bind>>) = match id {
            ScreenId::Typing => ("a text field", "GRID", "quit", vec![]),
            ScreenId::Grid => (
                "the grid",
                "GRID",
                "quit",
                vec![
                    vec![help()],
                    decks(),
                    vec![
                        leader(),
                        jump("1-9 1-9", "jump: column, row"),
                        fixed(&["q"], Back, "", "quit"),
                        gate(set("inventory", &k.inventory, OpenInventory, "inventory")),
                        gate(set("path_grid_mode", &k.path_grid_mode, PathMode, "path mode")),
                        move_any(),
                        explain(),
                        confirm("run cell, open folder"),
                    ],
                ],
            ),
            ScreenId::GridLeader => (
                "the grid",
                "GRID",
                "quit",
                vec![
                    decks(),
                    vec![
                        fixed(&DIGITS, PickDeck, &format!("{} 1-9", k.leader), "switch profile"),
                        leader_b("batch mode"),
                    ],
                ],
            ),
            ScreenId::Folder => (
                "a folder",
                "FOLDER",
                "close",
                vec![vec![
                    help(),
                    leader(),
                    jump("1-9", "jump to item"),
                    back("close"),
                    move_v("select"),
                    explain(),
                    confirm("run"),
                ]],
            ),
            ScreenId::FolderLeader => ("a folder", "FOLDER", "close", vec![vec![leader_b("batch these")]]),
            ScreenId::FolderMarking => (
                "a folder",
                "BATCH",
                "cancel",
                vec![vec![
                    help(),
                    leader(),
                    back("cancel"),
                    mark(),
                    launch("lay out"),
                    jump("1-9", "jump to item"),
                    move_v("select"),
                    explain(),
                ]],
            ),
            ScreenId::BatchMarking => (
                "batch mode",
                "BATCH",
                "cancel",
                vec![vec![
                    help(),
                    jump("1-9 1-9", "jump: column, row"),
                    back("cancel"),
                    mark(),
                    launch("lay out, launch"),
                    move_any(),
                ]],
            ),
            ScreenId::BatchLayout => (
                "the batch layout",
                "BATCH",
                "back",
                vec![vec![help(), back("back"), launch("launch"), move_h("pick layout field"), move_v("adjust it")]],
            ),
            ScreenId::PathBar => (
                "path mode",
                "PATH",
                "back",
                vec![
                    vec![help(), path_back()],
                    path_keys(),
                    vec![
                        move_h("pick folder"),
                        Bind {
                            keys: k.nav_down.clone(),
                            act: Descend,
                            show: k.move_label("↓", "s", "j"),
                            does: "children",
                            ..Bind::default()
                        },
                    ],
                    path_rest(),
                ],
            ),
            ScreenId::PathChildren => (
                "path mode",
                "PATH",
                "back",
                vec![vec![help(), path_back()], path_keys(), vec![move_v("pick child")], path_rest()],
            ),
            ScreenId::Inventory => (
                "the inventory",
                "INVENTORY",
                "back",
                vec![vec![
                    help(),
                    back("back"),
                    move_v("switch list"),
                    move_h("move along"),
                    set("path_grid_mode", &k.path_grid_mode, Specs, "specs"),
                    set("edit_file", &k.edit_file, Edit, "edit"),
                    set("delete", &k.delete, Trash, "trash"),
                    confirm("lift, place"),
                ]],
            ),
            ScreenId::InventorySpecs => (
                "the spec picker",
                "INVENTORY",
                "back",
                vec![vec![
                    help(),
                    set("path_grid_mode", &k.path_grid_mode, Back, "close"),
                    back("close"),
                    move_v("pick spec"),
                    confirm("stage"),
                ]],
            ),
            ScreenId::ExplainPopup => (
                "the explain popup",
                "EXPLAIN",
                "",
                vec![vec![
                    fixed(&["pgup", "pgdown"], Scroll, "pgup pgdn", "scroll"),
                    gate(fixed(&["y"], Copy, "", "copy")),
                    Bind { any: true, act: Close, show: "any key".into(), does: "close", ..Bind::default() },
                ]],
            ),
        };

        let mut s = Screen { name, sheet, q, binds: always };
        s.binds.extend(binds.into_iter().flatten());
        s
    }

    /// The whole table, screen by screen.
    pub fn screens(&self) -> Vec<Screen> {
        ScreenId::ALL.iter().map(|&id| self.screen(id)).collect()
    }
}

impl InputConfig {
    /// Names a set of direction keys: the arrows, then the wasd and vim
    /// equivalents unless the config disables them, as init_controls does.
    fn move_label(&self, arrows: &str, wasd: &str, vim: &str) -> String {
        let mut label = arrows.to_string();
        if !self.disable_wasd {
            label.push_str(&format!(" {wasd}"));
        }
        if !self.disable_vim {
            label.push_str(&format!(" {vim}"));
        }
        label
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::defaults;
    use super::*;

    // A screen gives a key to the first bind that claims it; that order is
    // what the TUI does when a config puts two actions on one key.
    #[test]
    fn screen_gives_a_key_to_the_first_bind() {
        let mut c = defaults();
        (c.keys.explain, c.keys.lock, c.keys.inventory) = ("q".into(), "3".into(), "w".into());
        let grid = c.screen(ScreenId::Grid);
        for (key, want) in [
            ("q", Action::Back),          // rako's quit comes before explain
            ("3", Action::PinDeck),       // the deck keys come before the 1-9 jump
            ("w", Action::OpenInventory), // inventory comes before the move keys
            ("z", Action::NoAction),
        ] {
            assert_eq!(grid.act(key), want, "grid: {key:?}");
        }
    }

    // ctrl+c and the session lock work on every screen, a text field
    // included, ahead of anything a config binds.
    #[test]
    fn every_screen_keeps_the_keys_that_work_everywhere() {
        let mut c = defaults();
        (c.keys.help, c.keys.explain) = ("ctrl+c".into(), "alt+r".into());
        for s in c.screens() {
            assert_eq!((s.act("ctrl+c"), s.act("alt+r")), (Action::Quit, Action::LockSession), "{}", s.name);
        }
    }

    // Under the defaults no screen has two binds on one key.
    #[test]
    fn defaults_never_share_a_key() {
        for s in defaults().screens() {
            let mut seen: HashMap<&str, &Bind> = HashMap::new();
            for b in &s.binds {
                for k in &b.keys {
                    if let Some(first) = seen.insert(k, b) {
                        panic!("{}: {k:?} is both {:?} and {:?}", s.name, first.does, b.does);
                    }
                }
            }
        }
    }

    // The deck keys (pin, switch, previous, next) belong to the grid. Path
    // mode is about folders: neither of its two parts answers them.
    #[test]
    fn deck_keys_act_only_on_the_grid() {
        let c = defaults();
        let deck = [Action::PinDeck, Action::SwitchDeck, Action::PrevDeck, Action::NextDeck];
        for key in [c.keys.lock.as_str(), &c.keys.profile_prev, &c.keys.profile_next, "alt+2"] {
            assert!(deck.contains(&c.screen(ScreenId::Grid).act(key)), "grid: {key:?} should be a deck key");
            for id in [ScreenId::PathBar, ScreenId::PathChildren, ScreenId::Inventory, ScreenId::Folder] {
                let s = c.screen(id);
                assert!(!deck.contains(&s.act(key)), "{}: {key:?} must not act on the deck", s.name);
            }
        }
    }

    // What a glassroot guest may do is decided here, by name. The key table
    // marks what glassroot blocks (gated), so on its own a new key or screen
    // would be open to guests until someone remembered to gate it. These
    // lists turn that around: a new action or screen fails here until it is
    // either gated in the table or added on purpose.

    /// The actions a guest may use.
    const GUEST_ACTIONS: &[Action] = &[
        Action::Quit,
        Action::LockSession,
        Action::Help,
        Action::SwitchDeck, // every equipped profile is the guest's: the operator's contract
        Action::PickDeck,
        Action::PrevDeck,
        Action::NextDeck,
        Action::Leader,
        Action::Jump,
        Action::Back,
        Action::Move,
        Action::MoveV,
        Action::Explain, // shows the command text
        Action::Confirm, // runs the cell: what the kiosk is for
        Action::Scroll,
        Action::Close,
    ];

    /// The screens a guest can reach. Every other screen lies behind a gated
    /// key (batch, path mode, inventory) and is named in CLOSED_SCREENS, so a
    /// new screen has to be put in one list or the other.
    const GUEST_SCREENS: &[ScreenId] = &[
        ScreenId::Typing,
        ScreenId::Grid,
        ScreenId::GridLeader,
        ScreenId::Folder,
        ScreenId::FolderLeader,
        ScreenId::ExplainPopup,
    ];

    const CLOSED_SCREENS: &[ScreenId] = &[
        ScreenId::FolderMarking, // behind batch
        ScreenId::BatchMarking,
        ScreenId::BatchLayout,
        ScreenId::PathBar, // behind path mode
        ScreenId::PathChildren,
        ScreenId::Inventory, // behind the inventory key
        ScreenId::InventorySpecs,
    ];

    #[test]
    fn every_screen_is_decided_for_glassroot() {
        for id in ScreenId::ALL {
            assert_ne!(
                GUEST_SCREENS.contains(&id),
                CLOSED_SCREENS.contains(&id),
                "{id:?}: decide whether a glassroot guest can reach it, and list it once"
            );
        }
    }

    #[test]
    fn guest_screens_offer_only_guest_actions() {
        let cfg = defaults();
        for &id in GUEST_SCREENS {
            let s = cfg.screen(id);
            for b in &s.binds {
                assert!(
                    b.gated || GUEST_ACTIONS.contains(&b.act),
                    "{}: {:?} ({}) is open to a glassroot guest: gate it in keymap.rs or add its action to GUEST_ACTIONS",
                    s.name,
                    b.label(),
                    b.does
                );
            }
        }
    }

    // The way into each closed screen is gated; were one opened, its screens
    // would be the guest's without this test noticing.
    #[test]
    fn the_ways_into_closed_screens_are_gated() {
        let cfg = defaults();
        for (screen, act) in [
            (ScreenId::Grid, Action::OpenInventory),
            (ScreenId::Grid, Action::PathMode),
            (ScreenId::GridLeader, Action::Batch),
            (ScreenId::FolderLeader, Action::Batch),
        ] {
            let s = cfg.screen(screen);
            assert!(s.bind(act).is_some_and(|b| b.gated), "{}: {act:?} must be gated for glassroot", s.name);
        }
    }
}
