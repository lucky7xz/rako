//! rako check: lint a profile file for authoring mistakes the loader
//! deliberately tolerates at runtime. Mirrors drako's internal/config/check.go.
//!
//! Checks work on the RAW decoded TOML, not on Command structs — decoding a
//! Command resolves platform variants for the machine running the check,
//! which would hide exactly the class of bug (a misspelled variant key) this
//! exists to catch. Keys are case-sensitive here except x/y, same as drako.

use toml::Value;

use super::grid::letter_to_column;
use super::platform::VARIANT_KEYS;

/// One problem found in a profile file.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub msg: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Level::Error => "error",
            Level::Warning => "warning",
        })
    }
}

/// Lint raw profile TOML. Never touches the filesystem and is independent of
/// the platform it runs on.
pub fn check_profile(src: &str) -> Vec<Finding> {
    let raw: toml::Table = match src.parse() {
        Ok(t) => t,
        Err(e) => return vec![parse_error_finding(src, &e)],
    };

    let mut fs = Vec::new();
    let (x, y) = (raw_int(&raw, "x"), raw_int(&raw, "y"));

    let cmds = raw_tables(raw.get("commands"));
    if cmds.is_empty() {
        fs.push(errorf("no [[commands]] found".into()));
        return fs;
    }

    let mut seen_names: Vec<String> = Vec::new();
    let mut seen_cells: Vec<(String, String)> = Vec::new(); // cell -> first claimant
    for (i, cmd) in cmds.iter().enumerate() {
        let name = get_str(cmd, "name").trim().to_string();
        let mut label = format!("command {name:?}");
        if name.is_empty() {
            label = format!("command #{}", i + 1);
            fs.push(warnf(format!(
                "{label} has no name — its cell renders empty and can never be selected"
            )));
        } else if seen_names.contains(&name) {
            fs.push(errorf(format!(
                "duplicate command name {name:?} — cells are looked up by name, so one of them can never run"
            )));
        }
        seen_names.push(name.clone());

        // Cell address: parse the column, resolve 'z'/-1 against the grid
        // when its size is known, then check bounds and collisions.
        let col_str = get_str(cmd, "col");
        let mut row = get_int(cmd, "row");
        if col_str.is_empty() {
            fs.push(errorf(format!("{label} has no col")));
        } else {
            match letter_to_column(&col_str) {
                Err(e) => fs.push(errorf(format!("{label}: invalid col {col_str:?}: {e}"))),
                Ok(mut col) => {
                    if col == -1 && x > 0 {
                        col = x - 1;
                    }
                    if row == -1 && y > 0 {
                        row = y - 1;
                    }
                    if x > 0 && col >= x {
                        fs.push(errorf(format!(
                            "{label} sits in column {col_str:?} but the grid is only {x} wide (x = {x})"
                        )));
                    }
                    if y > 0 && row >= y {
                        fs.push(errorf(format!(
                            "{label} sits in row {row} but the grid is only {y} tall (y = {y})"
                        )));
                    }
                    let cell = if col < 0 {
                        format!("z{row}")
                    } else {
                        format!("{}{row}", (b'A' + col as u8) as char)
                    };
                    match seen_cells.iter().find(|(c, _)| *c == cell) {
                        Some((_, first)) => fs.push(errorf(format!(
                            "{label} and command {first:?} share cell {cell} — only the last one placed is visible"
                        ))),
                        None => seen_cells.push((cell, name.clone())),
                    }
                }
            }
        }

        let items = raw_tables(cmd.get("items"));
        fs.extend(check_command_value(&label, cmd.get("command"), !items.is_empty()));

        if items.len() > 9 {
            fs.push(warnf(format!(
                "{label} has {} items — dropdowns support at most 9",
                items.len()
            )));
        }
        for (j, item) in items.iter().enumerate() {
            let iname = get_str(item, "name").trim().to_string();
            let mut ilabel = format!("{label}, item {iname:?}");
            if iname.is_empty() {
                ilabel = format!("{label}, item #{}", j + 1);
                fs.push(warnf(format!("{ilabel} has no name")));
            }
            fs.extend(check_command_value(&ilabel, item.get("command"), false));
        }
    }
    fs
}

/// Lint one raw `command` value: a string, a variant table with only known
/// platform keys, or absent-but-has-items.
fn check_command_value(label: &str, v: Option<&Value>, has_items: bool) -> Vec<Finding> {
    match v {
        None => {
            if !has_items {
                vec![errorf(format!("{label} has neither a command nor items"))]
            } else {
                vec![]
            }
        }
        Some(Value::String(s)) => {
            if s.trim().is_empty() && !has_items {
                vec![errorf(format!("{label} has an empty command and no items"))]
            } else {
                vec![]
            }
        }
        Some(Value::Table(t)) => {
            if t.is_empty() {
                return vec![errorf(format!("{label} has an empty variant table"))];
            }
            let mut known: Vec<&str> = VARIANT_KEYS.to_vec();
            known.sort_unstable();
            let mut fs = Vec::new();
            for (k, raw) in t {
                if !known.contains(&k.as_str()) {
                    fs.push(errorf(format!(
                        "{label}: unknown variant key {k:?} (known: {})",
                        known.join(", ")
                    )));
                }
                if !matches!(raw, Value::String(_)) {
                    fs.push(errorf(format!(
                        "{label}: variant {k:?} must be a string, got {}",
                        raw.type_str()
                    )));
                }
            }
            fs
        }
        Some(other) => vec![errorf(format!(
            "{label}: command must be a string or a table of platform variants, got {}",
            other.type_str()
        ))],
    }
}

fn parse_error_finding(src: &str, e: &toml::de::Error) -> Finding {
    let msg = e.message();
    match e.span() {
        Some(span) => {
            let line = src[..span.start.min(src.len())].matches('\n').count() + 1;
            errorf(format!("TOML parse error at line {line}: {msg}"))
        }
        None => errorf(format!("TOML parse error: {msg}")),
    }
}

fn errorf(msg: String) -> Finding {
    Finding { level: Level::Error, msg }
}

fn warnf(msg: String) -> Finding {
    Finding { level: Level::Warning, msg }
}

/// Normalize a raw TOML value into a list of tables (both [[header]] arrays
/// and inline arrays of tables).
fn raw_tables(v: Option<&Value>) -> Vec<&toml::Table> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|e| match e {
                Value::Table(t) => Some(t),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Read an int key case-insensitively — the raw decode preserves the
/// author's casing (decks write both `x` and `X`).
fn raw_int(m: &toml::Table, key: &str) -> i64 {
    for (k, v) in m {
        if k.eq_ignore_ascii_case(key)
            && let Value::Integer(n) = v
        {
            return *n;
        }
    }
    0
}

fn get_str(m: &toml::Table, key: &str) -> String {
    match m.get(key) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn get_int(m: &toml::Table, key: &str) -> i64 {
    match m.get(key) {
        Some(Value::Integer(n)) => *n,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(fs: &[Finding]) -> Vec<&str> {
        fs.iter().filter(|f| f.level == Level::Error).map(|f| f.msg.as_str()).collect()
    }

    fn warnings(fs: &[Finding]) -> Vec<&str> {
        fs.iter().filter(|f| f.level == Level::Warning).map(|f| f.msg.as_str()).collect()
    }

    #[test]
    fn valid_deck_has_no_findings() {
        let src = "x = 2\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"echo\"\ncol = \"a\"\nrow = 0\n[[commands]]\nname = \"b\"\ncommand = { linux_debian = \"apt\", macos = \"brew\" }\ncol = \"b\"\nrow = 0\n";
        assert_eq!(check_profile(src), vec![]);
    }

    #[test]
    fn parse_error_reports_line() {
        let fs = check_profile("x = 1\ny = [broken\n");
        assert_eq!(fs.len(), 1);
        assert_eq!(fs[0].level, Level::Error);
        assert!(fs[0].msg.starts_with("TOML parse error at line 2"), "{}", fs[0].msg);
    }

    #[test]
    fn missing_commands_is_error() {
        let fs = check_profile("x = 1\ny = 1\n");
        assert_eq!(errors(&fs), vec!["no [[commands]] found"]);
    }

    #[test]
    fn unnamed_and_duplicate_names() {
        let src = "x = 3\ny = 1\n[[commands]]\ncommand = \"c\"\ncol = \"a\"\n[[commands]]\nname = \"dup\"\ncommand = \"c\"\ncol = \"b\"\n[[commands]]\nname = \"dup\"\ncommand = \"c\"\ncol = \"c\"\n";
        let fs = check_profile(src);
        assert!(
            warnings(&fs).iter().any(|m| m.contains("command #1 has no name")),
            "{fs:?}"
        );
        assert!(
            errors(&fs).iter().any(|m| m.contains("duplicate command name \"dup\"")),
            "{fs:?}"
        );
    }

    #[test]
    fn cell_findings() {
        let src = concat!(
            "x = 2\ny = 2\n",
            "[[commands]]\nname = \"nocol\"\ncommand = \"c\"\n",
            "[[commands]]\nname = \"badcol\"\ncommand = \"c\"\ncol = \"!\"\n",
            "[[commands]]\nname = \"wide\"\ncommand = \"c\"\ncol = \"c\"\nrow = 0\n",
            "[[commands]]\nname = \"tall\"\ncommand = \"c\"\ncol = \"a\"\nrow = 5\n",
            "[[commands]]\nname = \"one\"\ncommand = \"c\"\ncol = \"b\"\nrow = 1\n",
            "[[commands]]\nname = \"two\"\ncommand = \"c\"\ncol = \"z\"\nrow = -1\n",
        );
        let fs = check_profile(src);
        let es = errors(&fs);
        assert!(es.iter().any(|m| m.contains("\"nocol\" has no col")), "{es:?}");
        assert!(es.iter().any(|m| m.contains("invalid col \"!\"")), "{es:?}");
        assert!(
            es.iter().any(|m| m.contains("column \"c\" but the grid is only 2 wide (x = 2)")),
            "{es:?}"
        );
        assert!(
            es.iter().any(|m| m.contains("row 5 but the grid is only 2 tall (y = 2)")),
            "{es:?}"
        );
        // "two" resolves z/-1 to B1, colliding with "one".
        assert!(
            es.iter().any(|m| m.contains("share cell B1")),
            "{es:?}"
        );
    }

    #[test]
    fn command_value_findings() {
        let src = concat!(
            "x = 2\ny = 3\n",
            "[[commands]]\nname = \"none\"\ncol = \"a\"\nrow = 0\n",
            "[[commands]]\nname = \"empty\"\ncommand = \" \"\ncol = \"b\"\nrow = 0\n",
            "[[commands]]\nname = \"emptyvar\"\ncommand = {}\ncol = \"a\"\nrow = 1\n",
            "[[commands]]\nname = \"unknown\"\ncommand = { linux_debain = \"apt\" }\ncol = \"b\"\nrow = 1\n",
            "[[commands]]\nname = \"notstr\"\ncommand = { macos = 5 }\ncol = \"a\"\nrow = 2\n",
            "[[commands]]\nname = \"badtype\"\ncommand = 7\ncol = \"b\"\nrow = 2\n",
        );
        let es_owned: Vec<String> =
            check_profile(src).iter().filter(|f| f.level == Level::Error).map(|f| f.msg.clone()).collect();
        let es: Vec<&str> = es_owned.iter().map(|s| s.as_str()).collect();
        assert!(es.iter().any(|m| m.contains("\"none\" has neither a command nor items")), "{es:?}");
        assert!(es.iter().any(|m| m.contains("\"empty\" has an empty command and no items")), "{es:?}");
        assert!(es.iter().any(|m| m.contains("\"emptyvar\" has an empty variant table")), "{es:?}");
        assert!(
            es.iter().any(|m| m.contains("unknown variant key \"linux_debain\"")
                && m.contains("linux_arch, linux_debian, linux_fedora, linux_generic, linux_suse, linux_void, macos, windows")),
            "{es:?}"
        );
        assert!(es.iter().any(|m| m.contains("variant \"macos\" must be a string")), "{es:?}");
        assert!(
            es.iter().any(|m| m.contains("\"badtype\": command must be a string or a table of platform variants")),
            "{es:?}"
        );
    }

    #[test]
    fn folder_with_items_needs_no_command() {
        let src = "x = 1\ny = 1\n[[commands]]\nname = \"f\"\ncol = \"a\"\nrow = 0\n[[commands.items]]\nname = \"i\"\ncommand = \"c\"\n";
        assert_eq!(check_profile(src), vec![]);
    }

    #[test]
    fn item_findings() {
        let mut src = String::from("x = 1\ny = 1\n[[commands]]\nname = \"f\"\ncol = \"a\"\nrow = 0\n");
        for i in 0..10 {
            src.push_str(&format!("[[commands.items]]\nname = \"i{i}\"\ncommand = \"c\"\n"));
        }
        src.push_str("[[commands.items]]\ncommand = \"c\"\n");
        let fs = check_profile(&src);
        let ws = warnings(&fs);
        assert!(ws.iter().any(|m| m.contains("has 11 items — dropdowns support at most 9")), "{ws:?}");
        assert!(ws.iter().any(|m| m.contains("item #11 has no name")), "{ws:?}");
    }

    #[test]
    fn x_and_y_are_case_insensitive_but_commands_is_not() {
        // Uppercase X/Y still bound-check; uppercase [[Commands]] is NOT found.
        let src = "X = 1\nY = 1\n[[commands]]\nname = \"far\"\ncommand = \"c\"\ncol = \"b\"\nrow = 0\n";
        let fs = check_profile(src);
        assert!(errors(&fs).iter().any(|m| m.contains("only 1 wide (x = 1)")), "{fs:?}");

        let fs2 = check_profile("x = 1\ny = 1\n[[Commands]]\nname = \"n\"\ncommand = \"c\"\ncol = \"a\"\n");
        assert!(errors(&fs2).iter().any(|m| m.contains("no [[commands]] found")), "{fs2:?}");
    }

    #[test]
    fn variant_vocabulary_matches_platform_table() {
        // The closed vocabulary must stay in sync with platform::VARIANT_KEYS.
        let mut sorted: Vec<&str> = VARIANT_KEYS.to_vec();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec!["linux_arch", "linux_debian", "linux_fedora", "linux_generic", "linux_suse", "linux_void", "macos", "windows"]
        );
    }
}
