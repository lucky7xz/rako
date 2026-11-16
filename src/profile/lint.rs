//! rako check: lint a profile file for authoring mistakes the loader
//! deliberately tolerates at runtime. The loader stays permissive so a typo
//! never bricks a deck mid-session; this is the strict gate for authors.
//!
//! Checks work on the raw decoded TOML, not on Command values: decoding a
//! Command resolves platform variants for one machine, which would hide
//! exactly the class of bug (a misspelled variant key) this exists to catch.

use std::fmt;

use super::{decode, flaws};
use crate::glyph;
use crate::text::quote;
use crate::tomlx::{self, Table, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Error => "error",
            Level::Warning => "warning",
        })
    }
}

/// One problem found in a profile file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub msg: String,
}

pub(crate) fn errorf(msg: String) -> Finding {
    Finding { level: Level::Error, msg }
}

pub(crate) fn warnf(msg: String) -> Finding {
    Finding { level: Level::Warning, msg }
}

/// What each Linux variant key means: the /etc/os-release ids (matched by
/// prefix) that select it. To add a distro, append its id to the right list
/// or add an entry; the key then joins the vocabulary below and host detects
/// it.
pub const DISTRO_KEYWORDS: &[(&str, &[&str])] = &[
    ("linux_arch", &["arch", "manjaro", "endeavouros", "cachy", "garuda", "omarchy"]),
    ("linux_debian", &["debian", "ubuntu", "pop", "mint", "kali", "mx", "zorin", "elementary", "neon"]),
    ("linux_fedora", &["fedora", "rhel", "centos", "nobara"]),
    ("linux_nixos", &["nixos"]),
    ("linux_suse", &["suse", "opensuse", "sles"]),
    ("linux_void", &["void"]),
];

/// The closed vocabulary for command variant tables, sorted: every distro
/// key, plus the generic fallbacks. linux_immutable is listed by hand: host
/// probes it from the filesystem, not from /etc/os-release.
pub fn variant_keys() -> Vec<&'static str> {
    let mut keys = vec!["linux_generic", "linux_immutable", "macos", "windows"];
    keys.extend(DISTRO_KEYWORDS.iter().map(|(k, _)| *k));
    keys.sort_unstable();
    keys
}

/// What the loader says about the deck: what it refuses (errors), and the
/// flaws it loads the deck with. Check asks the loader's own rules, so the
/// two cannot disagree.
fn loader_findings(src: &[u8]) -> Vec<Finding> {
    // The loader's verdict does not depend on the platform.
    match decode(src, &[]) {
        Err(e) => vec![errorf(e)],
        Ok((pf, problems)) => problems.into_iter().map(errorf).chain(flaws(&pf)).collect(),
    }
}

/// Checks raw profile TOML for authoring mistakes. It never touches the
/// filesystem and is independent of the platform it runs on.
pub fn lint(src: &[u8]) -> Vec<Finding> {
    let raw = match tomlx::parse_lined(src) {
        Ok(raw) => raw,
        Err((Some(line), msg)) => return vec![errorf(format!("TOML parse error at line {line}: {msg}"))],
        Err((None, msg)) => return vec![errorf(format!("TOML parse error: {msg}"))],
    };

    let cmds = tomlx::tables(raw_key(&raw, "commands"));
    if cmds.is_empty() {
        return vec![errorf("no [[commands]] found".to_string())];
    }
    let mut fs = loader_findings(src);
    fs.extend(check_drawn("profile", &raw, &["header_art"]));

    for (i, cmd) in cmds.iter().enumerate() {
        let name = str_of(cmd, "name").trim();
        let label = if name.is_empty() {
            format!("command #{}", i + 1) // flaws says the name is missing
        } else {
            format!("command {}", quote(name))
        };
        fs.extend(check_fields(&label, cmd, CELL_FIELDS));
        fs.extend(check_drawn(&label, cmd, &["name", "description"]));

        let items = tomlx::tables(cmd.get("items"));
        fs.extend(check_command_value(&label, cmd.get("command"), !items.is_empty()));
        fs.extend(check_danger(&label, cmd));

        if items.len() > 9 {
            fs.push(warnf(format!(
                "{label} has {} items — the digit keys reach only the first 9; the rest are picked with the cursor",
                items.len()
            )));
        }
        for (j, item) in items.iter().enumerate() {
            let iname = str_of(item, "name").trim();
            let ilabel = if iname.is_empty() {
                format!("{label}, item #{}", j + 1)
            } else {
                format!("{label}, item {}", quote(iname))
            };
            fs.extend(check_fields(&ilabel, item, ITEM_FIELDS));
            fs.extend(check_drawn(&ilabel, item, &["name", "description"]));
            fs.extend(check_command_value(&ilabel, item.get("command"), false));
            fs.extend(check_danger(&ilabel, item));
        }
    }
    fs
}

fn str_of<'a>(m: &'a Table, key: &str) -> &'a str {
    m.get(key).and_then(Value::as_str).unwrap_or_default()
}

// The keys the loader reads, with the type each must have; "" marks a key
// checked on its own (command, items, danger).
const CELL_FIELDS: &[(&str, &str)] = &[
    ("name", "a string"),
    ("description", "a string"),
    ("col", "a string"),
    ("row", "an integer"),
    ("auto_close_execution", "a boolean"),
    ("debug_execution", "a boolean"),
    ("command", ""),
    ("items", ""),
    ("danger", ""),
];
const ITEM_FIELDS: &[(&str, &str)] = &[
    ("name", "a string"),
    ("description", "a string"),
    ("auto_close_execution", "a boolean"),
    ("debug_execution", "a boolean"),
    ("command", ""),
    ("danger", ""),
];

/// Flags keys the loader ignores and values it would read as unset.
fn check_fields(label: &str, m: &Table, fields: &[(&str, &str)]) -> Vec<Finding> {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let mut fs = Vec::new();
    for k in keys {
        let got = kind_of(&m[k.as_str()]);
        match fields.iter().find(|(name, _)| name == k) {
            None => fs.push(warnf(format!("{label}: unrecognized key {} is ignored (check for a typo)", quote(k)))),
            Some((_, want)) if !want.is_empty() && got != *want => {
                fs.push(errorf(format!("{label}: {k} must be {want}, got {got}")))
            }
            Some(_) => {}
        }
    }
    fs
}

/// Warns about labels rako draws differently from how they are written:
/// joiners and variation selectors, which terminals draw at different widths
/// (glyph::clean), and in a name, which is one line, line breaks and tabs
/// (glyph::label). Commands are not labels; they run as written.
fn check_drawn(label: &str, m: &Table, keys: &[&str]) -> Vec<Finding> {
    let mut fs = Vec::new();
    for &k in keys {
        let Some(s) = m.get(k).and_then(Value::as_str) else { continue };
        if glyph::check(s).is_err() {
            continue; // refused by the loader, reported there
        }
        let drawn = glyph::clean(s);
        if drawn != s {
            fs.push(warnf(format!(
                "{label}: {k} holds characters terminals draw at different widths (joiners, variation selectors); rako shows it as {}",
                quote(&drawn)
            )));
        }
        if k == "name" && s.contains(['\n', '\r', '\t']) {
            fs.push(warnf(format!(
                "{label}: name holds a line break or tab; a name is one line, so rako shows it as {}",
                quote(&glyph::label(s))
            )));
        }
    }
    fs
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::String(_) => "a string",
        Value::Integer(_) => "an integer",
        Value::Boolean(_) => "a boolean",
        Value::Float(_) => "a float",
        Value::Table(_) | Value::Array(_) => "a table or array",
        Value::Datetime(_) => "a date or time",
    }
}

/// Rejects a non-boolean danger: decoding treats it as true, so a
/// danger = "false" typo silently guards the cell.
fn check_danger(label: &str, m: &Table) -> Vec<Finding> {
    match m.get("danger") {
        Some(v) if !v.is_bool() => {
            vec![errorf(format!("{label}: danger must be true or false, got {}", tomlx::plain(v)))]
        }
        _ => Vec::new(),
    }
}

/// Lints one raw `command` value: a string, a variant table with only known
/// platform keys, or absent-but-has-items.
fn check_command_value(label: &str, v: Option<&Value>, has_items: bool) -> Vec<Finding> {
    match v {
        None if !has_items => vec![errorf(format!("{label} has neither a command nor items"))],
        None => Vec::new(),
        Some(Value::String(s)) if s.trim().is_empty() && !has_items => {
            vec![errorf(format!("{label} has an empty command and no items"))]
        }
        Some(Value::String(_)) => Vec::new(),
        Some(Value::Table(t)) if t.is_empty() => vec![errorf(format!("{label} has an empty variant table"))],
        Some(Value::Table(t)) => {
            let known = variant_keys();
            let mut fs = Vec::new();
            for (k, raw) in t {
                if !known.contains(&k.as_str()) {
                    fs.push(errorf(format!(
                        "{label}: unknown variant key {} (known: {})",
                        quote(k),
                        known.join(", ")
                    )));
                }
                if !raw.is_str() {
                    fs.push(errorf(format!(
                        "{label}: variant {} must be a string, got {}",
                        quote(k),
                        tomlx::type_name(raw)
                    )));
                }
            }
            fs
        }
        Some(other) => vec![errorf(format!(
            "{label}: command must be a string or a table of platform variants, got {}",
            tomlx::type_name(other)
        ))],
    }
}

/// Reads a top-level key the way the loader matches it: exact, else ignoring
/// case (decks write both `x` and `X`).
fn raw_key<'a>(m: &'a Table, key: &str) -> Option<&'a Value> {
    m.get(key).or_else(|| m.iter().find(|(k, _)| k.to_lowercase() == key.to_lowercase()).map(|(_, v)| v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(fs: &[Finding], level: Level, part: &str) -> bool {
        fs.iter().any(|f| f.level == level && f.msg.contains(part))
    }

    #[test]
    fn clean_deck() {
        let fs = lint(
            br#"
x = 2
y = 2
[[commands]]
name = "a"
command = "echo a"
col = "A"
row = 0
[[commands]]
name = "folder"
col = "B"
row = 1
items = [
  { name = "one", command = { linux_debian = "apt x", macos = "brew x" } },
]
"#,
        );
        assert!(fs.is_empty(), "{fs:?}");
    }

    // The real-world cases this linter exists for.
    #[test]
    fn catches_real_bugs() {
        let fs = lint(b"x = 1\ny = 1\n[[commands]]\nname = \"broken\n");
        assert!(has(&fs, Level::Error, "parse error at line"), "{fs:?}");

        let fs = lint(
            b"x = 1\ny = 1\n[[commands]]\nname = \"path\"\ncommand = { linux_generic = \"ok\", acos = \"broken silently\" }\ncol = \"A\"\nrow = 0\n",
        );
        assert!(has(&fs, Level::Error, "unknown variant key \"acos\""), "{fs:?}");

        let fs = lint(
            b"x = 1\ny = 2\n[[commands]]\nname = \"twin\"\ncommand = \"echo 1\"\ncol = \"A\"\nrow = 0\n[[commands]]\nname = \"twin\"\ncommand = \"echo 2\"\ncol = \"A\"\nrow = 1\n",
        );
        assert!(has(&fs, Level::Warning, "duplicate command name"), "{fs:?}");

        let fs = lint(
            b"x = 1\ny = 1\n[[commands]]\nname = \"first\"\ncommand = \"echo 1\"\ncol = \"A\"\nrow = 0\n[[commands]]\nname = \"second\"\ncommand = \"echo 2\"\ncol = \"a\"\nrow = 0\n",
        );
        assert!(has(&fs, Level::Error, "share cell A0"), "{fs:?}");

        let fs = lint(b"x = 1\ny = 1\n[[commands]]\nname = \"far\"\ncommand = \"echo\"\ncol = \"C\"\nrow = 5\n");
        assert!(has(&fs, Level::Error, "not on the grid"), "{fs:?}");

        let fs = lint(b"x = 1\ny = 1\n[[commands]]\nname = \"gone\"\ncommand = \"echo\"\ncol = \"A\"\nrow = -2\n");
        assert!(has(&fs, Level::Error, "invalid row -2"), "{fs:?}");
    }

    #[test]
    fn wrong_types_and_unknown_keys_the_loader_drops() {
        let fs = lint(
            br#"
x = 1
y = 1
[[commands]]
name = "typed"
command = "echo"
col = "A"
row = "0"
auto_close_execution = "false"
descripton = "typo"
items = [{ name = "i", command = "echo", Danger = true }]
"#,
        );
        for (level, msg) in [
            (Level::Error, "row must be an integer, got a string"),
            (Level::Error, "auto_close_execution must be a boolean, got a string"),
            (Level::Warning, "unrecognized key \"descripton\""),
            (Level::Warning, "item \"i\": unrecognized key \"Danger\""),
        ] {
            assert!(has(&fs, level, msg), "missing {level} {msg}: {fs:?}");
        }
    }

    #[test]
    fn danger_must_be_a_boolean() {
        let fs = lint(b"x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"x\"\ncol = \"a\"\nrow = 0\ndanger = \"false\"\n");
        assert!(has(&fs, Level::Error, "danger must be true or false, got false"), "{fs:?}");
    }

    // The loader matches [[Commands]] ignoring case, so check must find it too.
    #[test]
    fn capitalised_commands() {
        let fs = lint(b"X = 1\nY = 1\n[[Commands]]\nname = \"a\"\ncommand = \"echo\"\ncol = \"A\"\nrow = 0\n");
        assert!(fs.is_empty(), "{fs:?}");
    }

    #[test]
    fn shapes() {
        let fs = lint(b"x=1\ny=1\n[[commands]]\nname = \"empty\"\ncol = \"A\"\nrow = 0\n");
        assert!(has(&fs, Level::Error, "neither a command nor items"), "{fs:?}");

        let items = vec!["{ name = \"i\", command = \"x\" },"; 10].join("\n");
        let fs = lint(
            format!("x=1\ny=1\n[[commands]]\nname = \"big\"\ncol = \"A\"\nrow = 0\nitems = [{items}]\n").as_bytes(),
        );
        assert!(has(&fs, Level::Warning, "digit keys reach only the first 9"), "{fs:?}");

        let fs = lint(b"x = 3\ny = 1\n[[commands]]\nname = \"last col\"\ncommand = \"echo\"\ncol = \"z\"\nrow = 0\n");
        assert!(fs.is_empty(), "z column wrongly flagged: {fs:?}");

        let fs = lint(
            b"x = 1\ny = 1\n[[commands]]\nname = \"folder\"\ncol = \"A\"\nrow = 0\n\n[[commands.items]]\nname = \"one\"\ncommand = { windos = \"typo\" }\n",
        );
        assert!(has(&fs, Level::Error, "unknown variant key \"windos\""), "{fs:?}");

        let fs = lint(b"x = 1\ny = 1\n");
        assert!(has(&fs, Level::Error, "no [[commands]]"), "{fs:?}");

        let fs = lint(b"X = 1\nY = 1\n[[commands]]\nname = \"far\"\ncommand = \"echo\"\ncol = \"B\"\nrow = 0\n");
        assert!(has(&fs, Level::Error, "grid is only 1 wide"), "{fs:?}");
    }

    // A name is one line. The loader draws a line break or tab in it as a
    // space, and check says so.
    #[test]
    fn name_with_line_break_is_one_line() {
        let src = b"x = 1\ny = 1\n[[commands]]\nname = \"two\\nlines\"\ncommand = \"echo\"\ncol = \"a\"\nrow = 0\n[[commands.items]]\nname = \"tab\\there\"\ncommand = \"echo\"\n";
        let (pf, problems) = decode(src, &[]).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(pf.commands[0].name, "two lines");
        assert_eq!(pf.commands[0].items[0].name, "tab here");
        assert!(has(&lint(src), Level::Warning, "name holds a line break or tab"));
    }

    // check warns about a label drawn without some of its characters, never
    // about a command.
    #[test]
    fn warns_about_joined_labels() {
        let deck = "x = 1\ny = 1\n[[commands]]\nname = \"👩\u{200d}🏫 Grown-ups\"\ncol = \"a\"\nrow = 0\ncommand = \"echo ⚠\u{fe0f}\"\n";
        let fs = lint(deck.as_bytes());
        assert!(!fs.iter().any(|f| f.level == Level::Error), "{fs:?}");
        let warned: Vec<&Finding> = fs.iter().filter(|f| f.msg.contains("different widths")).collect();
        assert!(
            warned.len() == 1 && warned[0].msg.contains("name holds") && warned[0].msg.contains("\"👩🏫 Grown-ups\""),
            "{warned:?}"
        );
    }

    #[test]
    fn variant_keys_are_sorted_and_closed() {
        assert_eq!(
            variant_keys(),
            [
                "linux_arch",
                "linux_debian",
                "linux_fedora",
                "linux_generic",
                "linux_immutable",
                "linux_nixos",
                "linux_suse",
                "linux_void",
                "macos",
                "windows"
            ]
        );
    }
}
