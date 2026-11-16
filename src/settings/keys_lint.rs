//! What rako check says about [keys]. It reads the key table (keymap.rs), the
//! one the TUI acts on, so a warning here is what the TUI will do. Nothing
//! here changes a binding; these are warnings for the person editing
//! config.toml.

use std::collections::BTreeMap;

use super::Config;
use crate::profile::{Finding, Level};
use crate::text::{is_print, quote};

/// Checks the bindings of c, which must have its defaults applied.
pub fn key_findings(c: &Config) -> Vec<Finding> {
    let mut fs = Vec::new();
    let mut warn = |msg: String| fs.push(Finding { level: Level::Warning, msg });
    let screens = c.screens();

    // A setting that is not a key press can never be reached.
    let mut keys: BTreeMap<&str, &str> = BTreeMap::new();
    for b in screens.iter().flat_map(|s| &s.binds) {
        if !b.setting.is_empty() {
            keys.insert(b.setting, &b.keys[0]);
        }
    }
    for (name, key) in &keys {
        if let Some(why) = unknown_key(key) {
            warn(format!("keys.{name} = {}: {why}, so this action cannot be reached", quote(key)));
        }
    }

    // Two binds on one key: the screen gives it to the first, the other never
    // acts there. One warning per pair, naming every screen where they meet.
    struct Clash<'a> {
        key: &'a str,
        winner: &'a str,
        loser: &'a str,
        does: &'a str, // what rako uses the key for, when one side is rako's own
        screens: Vec<&'a str>,
    }
    let mut found: Vec<Clash> = Vec::new();
    for s in &screens {
        for b in &s.binds {
            for key in &b.keys {
                let Some(first) = s.find(key) else { continue };
                if first.act == b.act && first.setting == b.setting
                    || first.setting.is_empty() && b.setting.is_empty()
                    || unknown_key(key).is_some()
                {
                    continue;
                }
                let at = found
                    .iter()
                    .position(|cl| cl.key == key && cl.winner == first.setting && cl.loser == b.setting)
                    .unwrap_or_else(|| {
                        found.push(Clash {
                            key,
                            winner: first.setting,
                            loser: b.setting,
                            does: if first.setting.is_empty() { first.does } else { b.does },
                            screens: Vec::new(),
                        });
                        found.len() - 1
                    });
                if !found[at].screens.contains(&s.name) {
                    found[at].screens.push(s.name);
                }
            }
        }
    }
    for cl in &found {
        let place = cl.screens.join(", ");
        let (key, name) = (quote(cl.key), key_name(cl.key));
        if cl.winner.is_empty() {
            warn(format!(
                "keys.{} = {key}: rako uses {name} itself ({}), so keys.{} does nothing on {place}",
                cl.loser, cl.does, cl.loser
            ));
        } else if cl.loser.is_empty() {
            warn(format!(
                "keys.{} = {key}: rako uses {name} itself ({}), which stops working on {place}",
                cl.winner, cl.does
            ));
        } else {
            warn(format!(
                "keys.{} and keys.{} are both {key}: on {place} only keys.{} acts",
                cl.winner, cl.loser, cl.winner
            ));
        }
    }

    let key = &c.keys.session_lock;
    if key.chars().count() != 1 {
        warn(format!("keys.session_lock = {}: must be one character, pressed with {}", quote(key), c.numb_modifier));
    }
    let m = &c.numb_modifier;
    if m != "alt" && m != "ctrl" {
        warn(format!(
            "numb_modifier = {}: not a modifier rako can receive (use \"alt\"), so {m}+1-9 and the session lock cannot be reached",
            quote(m)
        ));
    }
    fs
}

fn key_name(key: &str) -> &str {
    if key == " " { "space" } else { key }
}

const NAMED_KEYS: &[&str] = &[
    "tab",
    "enter",
    "esc",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pgup",
    "pgdown",
    "up",
    "down",
    "left",
    "right",
];

/// Says why key is not a key press the terminal can send rako, in the
/// spelling rako compares it with, or None when it is one.
pub(crate) fn unknown_key(key: &str) -> Option<&'static str> {
    match key {
        "space" => return Some("the space key is written \" \""),
        "ctrl+i" => return Some("the terminal sends ctrl+i as \"tab\""),
        "ctrl+m" => return Some("the terminal sends ctrl+m as \"enter\""),
        "escape" => return Some("the escape key is written \"esc\""),
        "pageup" | "pagedown" => return Some("page keys are written \"pgup\" and \"pgdown\""),
        _ => {}
    }
    let rest = key.strip_prefix("alt+").unwrap_or(key);
    let mut chars = rest.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && is_print(c)
    {
        return None;
    }
    if let Some(c) = rest.strip_prefix("ctrl+")
        && c.len() == 1
        && (c.as_bytes()[0].is_ascii_lowercase() || "@\\]^_".contains(c))
    {
        return None;
    }
    let base = rest.strip_prefix("ctrl+").unwrap_or(rest);
    let base = base.strip_prefix("shift+").unwrap_or(base);
    if NAMED_KEYS.contains(&base) {
        return None;
    }
    if let Some(n) = base.strip_prefix('f')
        && (1..=2).contains(&n.len())
        && n.bytes().all(|b| b.is_ascii_digit())
        && !n.starts_with('0')
    {
        return None;
    }
    Some("it is not a key name (examples: \"e\", \"tab\", \"ctrl+e\", \"f2\")")
}

#[cfg(test)]
mod tests {
    use super::super::lint;
    use super::*;

    fn key_warnings(src: &str) -> String {
        let fs = lint(src.as_bytes());
        assert!(fs.iter().all(|f| f.level == Level::Warning), "key findings are warnings, got {fs:?}");
        fs.into_iter().map(|f| f.msg).collect::<Vec<_>>().join("\n")
    }

    // The defaults, and the defaults with a nav set turned off, are clean.
    #[test]
    fn defaults_are_clean() {
        for src in ["", "[keys]\ndisable_wasd_bindings = true\ndisable_vim_bindings = true\n"] {
            assert_eq!(key_warnings(src), "", "config {src:?}");
        }
    }

    // The config that left no cell runnable is named by check.
    #[test]
    fn bindings_that_cannot_work() {
        let got = key_warnings(
            "numb_modifier = \"banana\"\n[keys]\nexplain = \"i\"\ninventory = \"i\"\nleader = \"q\"\nhelp = \"enter\"\npath_grid_mode = \"tabb\"\ntoggle_hidden = \"space\"\nsession_lock = \"rr\"\n",
        );
        for want in [
            "keys.inventory and keys.explain are both \"i\": on the grid only keys.inventory acts",
            "keys.leader = \"q\": rako uses q itself (quit), which stops working on the grid, a folder",
            "keys.help = \"enter\": rako uses enter itself",
            "keys.path_grid_mode = \"tabb\": it is not a key name",
            "keys.toggle_hidden = \"space\": the space key is written \" \"",
            "keys.session_lock = \"rr\": must be one character",
            "numb_modifier = \"banana\"",
        ] {
            assert!(got.contains(want), "missing {want:?} in:\n{got}");
        }
    }

    // Keys on different screens may share a key: e explains on the grid,
    // edits in the inventory and searches in path mode by default.
    #[test]
    fn screens_do_not_collide() {
        assert_eq!(key_warnings("[keys]\ndelete = \"x\"\nexplain = \"x\"\n"), "");
        // A nav key is fixed only while its set is on.
        let got = key_warnings("[keys]\nexplain = \"w\"\n");
        assert!(
            got.contains("rako uses w itself (move), so keys.explain does nothing on the grid, a folder"),
            "{got}"
        );
        assert_eq!(key_warnings("[keys]\ndisable_wasd_bindings = true\nexplain = \"w\"\n"), "");
    }

    #[test]
    fn unknown_key_knows_key_names() {
        for ok in
            ["e", "E", "?", ".", " ", "tab", "delete", "f2", "f12", "ctrl+e", "alt+e", "alt+enter", "shift+tab", "ctrl+up", "é"]
        {
            assert_eq!(unknown_key(ok), None, "{ok:?} is a key");
        }
        for bad in ["", "tabb", "space", "escape", "ctrl+m", "f0", "f123", "banana", "ctrl+", "ee"] {
            assert!(unknown_key(bad).is_some(), "{bad:?} is not a key rako can receive");
        }
    }
}
