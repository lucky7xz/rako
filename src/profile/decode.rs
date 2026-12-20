use std::collections::BTreeMap;

use super::{Command, CommandItem, File};
use crate::glyph;
use crate::text::{quote, quote_ascii};
use crate::tomlx::{self, Fields, Table, Value};

/// Decodes a profile file the way the loader does: the error is a TOML
/// error, the problems what validation rejects. targets is the platform's
/// chain (host::targets), most specific first; each command becomes the text
/// written for the first key of it that has one. A caller that only validates
/// passes none.
pub fn decode(raw: &[u8], targets: &[String]) -> Result<(File, Vec<String>), String> {
    let doc = tomlx::parse(raw)?;
    let (written, unknown) = RawProfile::read(&doc)?;
    let pf = written.resolve(targets);
    let mut problems = validate(&pf, raw, &unknown);
    problems.extend(steering_text(&doc));
    Ok((pf, problems))
}

/// Names every string in the deck, wherever it sits and whether rako reads it
/// or not, that holds a character steering the terminal (glyph::check). A
/// deck is data: such a deck is refused, not repaired.
fn steering_text(doc: &Table) -> Vec<String> {
    fn walk(place: &str, v: &Value, problems: &mut Vec<String>) {
        match v {
            Value::String(s) => {
                if let Err(e) = glyph::check(s) {
                    problems.push(format!("{place} {e}"));
                }
            }
            Value::Table(t) => walk_table(place, t, problems),
            Value::Array(a) => {
                for (i, e) in a.iter().enumerate() {
                    walk(&join(place, &entry(e.as_table(), i)), e, problems);
                }
            }
            _ => {}
        }
    }
    fn walk_table(place: &str, t: &Table, problems: &mut Vec<String>) {
        let mut keys: Vec<&String> = t.keys().collect();
        keys.sort();
        for k in keys {
            walk(&join(place, k), &t[k.as_str()], problems);
        }
    }
    let mut problems = Vec::new();
    walk_table("", doc, &mut problems);
    problems
}

/// join and entry spell a place in the deck for a message: commands › "Tools"
/// › items › "Wipe" › command. A name is quoted with its odd characters
/// escaped, so the message itself cannot steer the terminal.
fn join(place: &str, next: &str) -> String {
    if place.is_empty() { next.to_string() } else { format!("{place} › {next}") }
}

fn entry(m: Option<&Table>, i: usize) -> String {
    match m.and_then(|m| m.get("name")).and_then(Value::as_str) {
        Some(name) if !name.is_empty() => quote_ascii(name),
        _ => format!("#{}", i + 1),
    }
}

/// A profile needs at least one command, x and y in 1-9, and no unrecognized
/// top-level keys (unknown names the typo, e.g. "ssy").
fn validate(pf: &File, raw: &[u8], unknown: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    if pf.commands.is_empty() {
        problems.push("needs at least one command".to_string());
    }
    problems.extend(validate_grid_dim("x", pf.x, raw));
    problems.extend(validate_grid_dim("y", pf.y, raw));
    if !unknown.is_empty() {
        problems.push(format!("unrecognized key(s): {} (check for a typo)", unknown.join(", ")));
    }
    problems
}

/// Tells "key absent" from "present but out of range" instead of reporting
/// the zero default as if it were typed.
fn validate_grid_dim(key: &str, val: i64, raw: &[u8]) -> Option<String> {
    if (1..=9).contains(&val) {
        return None;
    }
    Some(match find_key_line(raw, key) {
        0 => format!("{key} is missing (must be 1-9)"),
        line => format!("{key} = {val} is invalid (must be 1-9) (line {line})"),
    })
}

/// The 1-based line of a top-level `key =` assignment, matched ignoring case
/// like the decoder, or 0.
fn find_key_line(raw: &[u8], key: &str) -> usize {
    for (i, line) in String::from_utf8_lossy(raw).split('\n').enumerate() {
        let t = line.trim();
        if t.starts_with('[') {
            return 0; // the first table header ends the top level
        }
        if let Some((k, _)) = t.split_once('=')
            && k.trim().to_lowercase() == key.to_lowercase()
        {
            return i + 1;
        }
    }
    0
}

// ── Platform-variant commands ────────────────────────────────────────
// A command (on a cell or a dropdown item) is either a plain string or a
// table of platform variants. Decoding keeps it as written; decode then
// picks the text for the platform it is given:
//
//   command = "echo same everywhere"
//   command = { linux_debian = "apt ...", linux_arch = "pacman ...", macos = "brew ..." }
//
// Keys come from a closed set, registry::PLATFORM. They are tried in chain
// order, which the registry decides: on an image-managed host
// linux_immutable, then the base distro, then linux_generic, so only cells
// that install something need the immutable variant. No match: the command
// stays empty (the cell renders, Enter reports "no command configured") and a
// note naming the available variants is appended to the description.

/// A command as written in a profile: plain text, or one text per platform.
#[derive(Debug, Clone, Default)]
struct CommandText {
    plain: String,
    variants: Option<BTreeMap<String, String>>, // None for the plain form
}

impl CommandText {
    /// Reads a decoded TOML command value.
    fn parse(v: Option<&Value>) -> Result<CommandText, String> {
        match v {
            None => Ok(CommandText::default()),
            Some(Value::String(s)) => Ok(CommandText { plain: s.clone(), variants: None }),
            Some(Value::Table(t)) => {
                let mut variants = BTreeMap::new();
                for (k, raw) in t {
                    let Value::String(s) = raw else {
                        return Err(format!("command variant {} must be a string", quote(k)));
                    };
                    variants.insert(k.clone(), s.clone());
                }
                Ok(CommandText { plain: String::new(), variants: Some(variants) })
            }
            Some(other) => Err(format!(
                "command must be a string or a table of platform variants, got {}",
                tomlx::type_name(other)
            )),
        }
    }

    /// Chooses the text for the first key of targets, the platform's chain,
    /// that has one. A table with no variant for them yields no command and a
    /// note saying so. With no targets at all nothing is picked and nothing
    /// noted: enough for callers that only validate.
    fn pick(&self, targets: &[String]) -> (String, String) {
        let Some(variants) = &self.variants else {
            return (self.plain.clone(), String::new());
        };
        let Some(first) = targets.first() else {
            return (String::new(), String::new());
        };
        if let Some(v) = targets.iter().find_map(|t| variants.get(t)) {
            return (v.clone(), String::new());
        }
        let keys: Vec<&str> = variants.keys().map(String::as_str).collect();
        // Name the most specific key: that is the one an author should add.
        (
            String::new(),
            format!("[no command variant for this platform ({first}); available: {}]", keys.join(", ")),
        )
    }

    /// Lists the texts for the cell (and item) they belong to, variants
    /// sorted by platform key.
    fn written(&self, cell: &str, item: &str) -> Vec<Written> {
        let w = |platform: &str, text: &str| Written {
            cell: cell.to_string(),
            item: item.to_string(),
            platform: platform.to_string(),
            text: text.to_string(),
        };
        match &self.variants {
            None if self.plain.is_empty() => Vec::new(),
            None => vec![w("", &self.plain)],
            Some(variants) => variants.iter().map(|(k, v)| w(k, v)).collect(),
        }
    }
}

/// One command text as its author wrote it, for a reader to review before
/// trusting a deck. item is "" for the cell's own command; platform is ""
/// when one text serves every platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub cell: String,
    pub item: String,
    pub platform: String,
    pub text: String,
}

/// Lists every command text in raw, each platform's variant included, in file
/// order: what the deck can run on any machine, not only this one. Cells
/// without a command (folders) are left out.
pub fn written_commands(raw: &[u8]) -> Result<Vec<Written>, String> {
    let doc = tomlx::parse(raw)?;
    let (r, _) = RawProfile::read(&doc)?;
    let mut out = Vec::new();
    for c in &r.commands {
        out.extend(c.text.written(&c.cell.name, ""));
        for ri in &c.items {
            out.extend(ri.text.written(&c.cell.name, &ri.item.name));
        }
    }
    Ok(out)
}

/// Attaches a resolution note to a description.
fn append_note(desc: &str, note: &str) -> String {
    if note.is_empty() {
        desc.to_string()
    } else if desc.trim().is_empty() {
        note.to_string()
    } else {
        format!("{desc}\n\n{note}")
    }
}

// Small typed getters for a cell's table. A value of another type reads as
// unset; rako check names it.
fn toml_str(m: &Table, key: &str) -> String {
    m.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn toml_int(m: &Table, key: &str) -> i64 {
    m.get(key).and_then(Value::as_integer).unwrap_or(0)
}

fn toml_bool(m: &Table, key: &str) -> Option<bool> {
    m.get(key).and_then(Value::as_bool)
}

/// Fails closed: a danger value that isn't a boolean counts as true.
fn toml_danger(m: &Table) -> bool {
    match m.get("danger") {
        None => false,
        Some(v) => v.as_bool().unwrap_or(true),
    }
}

/// A profile as written, before a platform is chosen. Keep its fields in sync
/// with File.
struct RawProfile {
    x: i64,
    y: i64,
    theme: String,
    header_art: Option<String>,
    shell: Option<String>,
    assets: Option<Vec<String>>,
    commands: Vec<RawCommand>,
}

impl RawProfile {
    /// Reads the document's top level. The second value is every top-level
    /// key that matched no field.
    fn read(doc: &Table) -> Result<(RawProfile, Vec<String>), String> {
        let mut f = Fields::new(doc);
        let mut r = RawProfile {
            x: f.int("x")?.unwrap_or(0),
            y: f.int("y")?.unwrap_or(0),
            theme: f.string("theme")?.unwrap_or_default(),
            header_art: f.string("header_art")?,
            shell: f.string("shell")?,
            assets: f.strings("assets")?,
            commands: Vec::new(),
        };
        match f.get("commands") {
            None => {}
            Some(Value::Array(entries)) => {
                for e in entries {
                    r.commands.push(RawCommand::read(e).map_err(|e| format!("toml: {e}"))?);
                }
            }
            Some(other) => {
                return Err(format!(
                    "toml: (last key \"commands\"): incompatible types: TOML value has type {}; destination has type slice",
                    tomlx::type_name(other)
                ));
            }
        }
        let unknown = f.unread().into_iter().map(str::to_string).collect();
        Ok((r, unknown))
    }

    /// Picks every command's text for targets.
    fn resolve(&self, targets: &[String]) -> File {
        File {
            x: self.x,
            y: self.y,
            theme: self.theme.clone(),
            header_art: self.header_art.as_deref().map(glyph::clean),
            shell: self.shell.clone(),
            assets: self.assets.clone(),
            commands: self.commands.iter().map(|c| c.resolve(targets)).collect(),
        }
    }
}

/// A cell as written: everything but its command text and its items' sits in
/// cell already.
struct RawCommand {
    cell: Command,
    text: CommandText,
    items: Vec<RawItem>,
}

/// A dropdown item as written.
struct RawItem {
    item: CommandItem,
    text: CommandText,
}

impl RawCommand {
    /// Reads a command table by hand so the command field can be either
    /// form. Keep the field list in sync with Command.
    fn read(v: &Value) -> Result<RawCommand, String> {
        let Value::Table(m) = v else {
            return Err("command entry must be a table".to_string());
        };
        let cell = Command {
            name: glyph::label(&toml_str(m, "name")),
            description: glyph::clean(&toml_str(m, "description")),
            row: toml_int(m, "row"),
            col: toml_str(m, "col"),
            auto_close_execution: toml_bool(m, "auto_close_execution"),
            debug_execution: toml_bool(m, "debug_execution"),
            danger: toml_danger(m),
            ..Command::default()
        };
        let text =
            CommandText::parse(m.get("command")).map_err(|e| format!("command {}: {e}", quote(&cell.name)))?;

        let mut items = Vec::new();
        if let Some(Value::Array(raw_items)) = m.get("items") {
            for ri in raw_items {
                let Value::Table(im) = ri else {
                    return Err(format!("command {}: items must be tables", quote(&cell.name)));
                };
                let item = CommandItem {
                    name: glyph::label(&toml_str(im, "name")),
                    description: glyph::clean(&toml_str(im, "description")),
                    auto_close_execution: toml_bool(im, "auto_close_execution"),
                    debug_execution: toml_bool(im, "debug_execution"),
                    danger: toml_danger(im),
                    ..CommandItem::default()
                };
                let text = CommandText::parse(im.get("command"))
                    .map_err(|e| format!("command {}, item {}: {e}", quote(&cell.name), quote(&item.name)))?;
                items.push(RawItem { item, text });
            }
        }
        Ok(RawCommand { cell, text, items })
    }

    /// Picks the cell's command text, and each item's, for targets.
    fn resolve(&self, targets: &[String]) -> Command {
        let mut cell = self.cell.clone();
        let (command, note) = self.text.pick(targets);
        cell.command = command;
        cell.description = append_note(&cell.description, &note);
        for ri in &self.items {
            let mut item = ri.item.clone();
            let (command, note) = ri.text.pick(targets);
            item.command = command;
            item.description = append_note(&item.description, &note);
            cell.items.push(item);
        }
        cell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chain to resolve for: one key's chain as the registry builds it
    /// (drako's pinPlatform), or several keys as given (pinPlatformChain).
    fn targets(keys: &[&str]) -> Vec<String> {
        match keys {
            [one] => crate::registry::chain(crate::registry::PLATFORM, one),
            _ => keys.iter().map(|k| k.to_string()).collect(),
        }
    }

    /// Decodes src for a platform, without validating it.
    fn decode_for(src: &str, keys: &[&str]) -> Result<File, String> {
        let doc = tomlx::parse(src.as_bytes())?;
        Ok(RawProfile::read(&doc)?.0.resolve(&targets(keys)))
    }

    fn problems_of(raw: &str) -> Vec<String> {
        decode(raw.as_bytes(), &[]).expect("fixture decodes").1
    }

    #[test]
    fn validate_valid() {
        assert_eq!(problems_of("x = 3\ny = 3\n\n[[commands]]\nname = \"a\"\n"), Vec::<String>::new());
    }

    #[test]
    fn validate_out_of_range_reports_line() {
        let msg = problems_of("x = 12\ny = 3\n\n[[commands]]\nname = \"a\"\n").join("; ");
        assert!(msg.contains("x = 12") && msg.contains("must be 1-9"), "{msg}");
        assert!(msg.contains("line 1"), "{msg}");
    }

    #[test]
    fn validate_no_commands() {
        assert!(problems_of("x = 3\ny = 3\n").join("; ").contains("command"));
    }

    // y is absent entirely, not just out of range: the message says so
    // instead of reporting the zero value as if it were written.
    #[test]
    fn validate_missing_key_reports_missing() {
        let msg = problems_of("x = 3\n\n[[commands]]\nname = \"a\"\n").join("; ");
        assert!(msg.contains("y is missing"), "{msg}");
        assert!(!msg.contains("y = 0"), "{msg}");
    }

    // A typo'd key (y -> ssy) leaves y looking "missing" AND leaves ssy
    // sitting in the file unused: both are named.
    #[test]
    fn validate_unrecognized_key_reported() {
        let msg = problems_of("x = 3\nssy = 3\n\n[[commands]]\nname = \"a\"\n").join("; ");
        assert!(msg.contains("unrecognized key(s): ssy"), "{msg}");
        assert!(msg.contains("y is missing"), "{msg}");
    }

    #[test]
    fn find_key_line_stops_at_the_first_table() {
        let raw = b"# comment\nX = 3\ny=4\n[[commands]]\nz = 1\n";
        assert_eq!(find_key_line(raw, "x"), 2);
        assert_eq!(find_key_line(raw, "y"), 3);
        assert_eq!(find_key_line(raw, "z"), 0); // z sits in a cell, not at the top
    }

    // A string that steers the terminal makes the deck invalid, wherever it
    // sits: labels, commands of any platform, items, top-level keys, keys
    // rako ignores.
    #[test]
    fn decode_refuses_steering_text() {
        for (place, deck) in [
            ("commands › \"\\x1b[2JHi\" › name", "[[commands]]\nname = \"\\u001b[2JHi\"\ncommand = \"echo\""),
            (
                "commands › \"A\" › description",
                "[[commands]]\nname = \"A\"\ndescription = \"x\\u202ey\"\ncommand = \"echo\"",
            ),
            (
                "commands › \"A\" › command › macos",
                "[[commands]]\nname = \"A\"\ncommand = { linux_arch = \"ok\", macos = \"rm\\u001b[1A\" }",
            ),
            (
                "commands › \"A\" › items › \"B\" › command",
                "[[commands]]\nname = \"A\"\n[[commands.items]]\nname = \"B\"\ncommand = \"echo \\r\"",
            ),
            ("header_art", "header_art = \"\\u001b]52;c;eA==\\u0007\"\n[[commands]]\nname = \"A\"\ncommand = \"echo\""),
            ("notes", "notes = \"\\u001b\"\n[[commands]]\nname = \"A\"\ncommand = \"echo\""),
        ] {
            let problems = problems_of(&format!("x = 1\ny = 1\n{deck}\n"));
            let want = format!("{place} contains U+");
            assert!(problems.iter().any(|p| p.starts_with(&want)), "want a problem at {place}, got {problems:?}");
        }
    }

    // Labels are kept in the form rako draws; commands run as written.
    #[test]
    fn decode_cleans_labels_not_commands() {
        let deck = "x = 1\ny = 1\nheader_art = \"👩\u{200d}🏫\"\n[[commands]]\nname = \"👩\u{200d}🏫 Grown-ups\"\ndescription = \"⚠\u{fe0f}\"\ncommand = \"echo ⚠\u{fe0f}\"\n";
        let (pf, problems) = decode(deck.as_bytes(), &[]).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        let c = &pf.commands[0];
        assert_eq!(c.name, "👩🏫 Grown-ups");
        assert_eq!(c.description, "⚠");
        assert_eq!(pf.header_art.as_deref(), Some("👩🏫"));
        assert_eq!(c.command, "echo ⚠\u{fe0f}");
    }

    const VARIANTS: &str = r#"
x = 1
y = 3
[[commands]]
name = "plain"
command = "echo same everywhere"
col = "A"
row = 0
[[commands]]
name = "varied"
command = { linux_arch = "pacman -Syu", linux_debian = "apt upgrade", macos = "brew upgrade" }
col = "A"
row = 1
[[commands]]
name = "generic-fallback"
command = { linux_generic = "generic linux", windows = "win" }
col = "A"
row = 2
"#;

    #[test]
    fn arch_resolves_its_variant() {
        let p = decode_for(VARIANTS, &["linux_arch"]).unwrap();
        assert_eq!(p.commands[0].command, "echo same everywhere");
        assert_eq!(p.commands[1].command, "pacman -Syu");
        assert_eq!(p.commands[2].command, "generic linux");
    }

    #[test]
    fn macos_resolves_its_variant_without_the_linux_fallback() {
        let p = decode_for(VARIANTS, &["macos"]).unwrap();
        assert_eq!(p.commands[1].command, "brew upgrade");
        assert_eq!(p.commands[2].command, "");
        let d = &p.commands[2].description;
        assert!(d.contains("no command variant") && d.contains("linux_generic, windows"), "{d}");
    }

    // An image-managed host tries linux_immutable, then its base distro.
    #[test]
    fn the_chain_is_tried_most_specific_first() {
        let src = "x = 1\ny = 1\n[[commands]]\nname = \"i\"\ncol = \"a\"\nrow = 0\ncommand = { linux_immutable = \"rpm-ostree\", linux_fedora = \"dnf\" }\n[[commands]]\nname = \"b\"\ncol = \"a\"\nrow = 0\ncommand = { linux_fedora = \"dnf\" }\n[[commands]]\nname = \"n\"\ncol = \"a\"\nrow = 0\ncommand = { macos = \"brew\" }\n";
        let p = decode_for(src, &["linux_immutable", "linux_fedora"]).unwrap();
        assert_eq!(p.commands[0].command, "rpm-ostree");
        assert_eq!(p.commands[1].command, "dnf");
        assert!(p.commands[2].description.contains("(linux_immutable)"), "{}", p.commands[2].description);
    }

    // A command-folder cell: every item resolves independently.
    #[test]
    fn item_variants() {
        let p = decode_for(
            r#"
x = 1
y = 1
[[commands]]
name = "folder"
description = "keeps its own description"
col = "A"
row = 0
items = [
  { name = "install", description = "d1", command = { linux_debian = "apt install x", linux_arch = "pacman -S x" } },
  { name = "plain", command = "echo hi" },
  { name = "elsewhere", command = { macos = "brew x" }, auto_close_execution = false },
]
"#,
            &["linux_debian"],
        )
        .unwrap();
        let items = &p.commands[0].items;
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].command, "apt install x");
        assert_eq!(items[1].command, "echo hi");
        assert_eq!(items[2].command, "");
        assert!(items[2].description.contains("macos"));
        assert_eq!(items[2].auto_close_execution, Some(false));
        assert_eq!(p.commands[0].description, "keeps its own description");
    }

    #[test]
    fn items_header_syntax() {
        let p = decode_for(
            "x = 1\ny = 1\n[[commands]]\nname = \"folder\"\ncol = \"A\"\nrow = 0\n\n[[commands.items]]\nname = \"one\"\ncommand = { linux_arch = \"pacman -Q\", macos = \"brew list\" }\n\n[[commands.items]]\nname = \"two\"\ncommand = \"echo hi\"\n",
            &["linux_arch"],
        )
        .unwrap();
        let items = &p.commands[0].items;
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].command.as_str(), items[1].command.as_str()), ("pacman -Q", "echo hi"));
    }

    #[test]
    fn variant_errors() {
        let err = decode_for(
            "x = 1\ny = 1\n[[commands]]\nname = \"bad\"\ncommand = { linux_arch = 42 }\ncol = \"A\"\nrow = 0\n",
            &["linux_arch"],
        )
        .unwrap_err();
        assert!(err.contains("must be a string"), "{err}");
        assert!(
            decode_for(
                "x = 1\ny = 1\n[[commands]]\nname = \"worse\"\ncommand = 42\ncol = \"A\"\nrow = 0\n",
                &["linux_arch"]
            )
            .is_err()
        );
    }

    // The manual decode must keep every field the struct carries.
    #[test]
    fn manual_decode_field_parity() {
        let p = decode_for(
            "x = 2\ny = 2\n[[commands]]\nname = \"full\"\ndescription = \"desc\"\ncommand = \"run\"\ncol = \"B\"\nrow = 1\nauto_close_execution = false\ndebug_execution = true\ndanger = true\n",
            &["linux_arch"],
        )
        .unwrap();
        assert_eq!(
            p.commands[0],
            Command {
                name: "full".into(),
                description: "desc".into(),
                command: "run".into(),
                col: "B".into(),
                row: 1,
                auto_close_execution: Some(false),
                debug_execution: Some(true),
                items: vec![],
                danger: true,
            }
        );
    }

    // A danger value that is not a boolean guards the cell.
    #[test]
    fn danger_fails_closed() {
        let p = decode_for(
            "x = 1\ny = 1\n[[commands]]\nname = \"a\"\ncommand = \"x\"\ndanger = \"false\"\n[[commands]]\nname = \"b\"\ncommand = \"x\"\ndanger = false\n",
            &[],
        )
        .unwrap();
        assert!(p.commands[0].danger);
        assert!(!p.commands[1].danger);
    }

    // The platform is an argument of decoding, not something decoding finds
    // out: the same text gives each platform its own command, and a caller
    // that only validates passes none and gets no command and no note.
    #[test]
    fn decode_takes_the_platform() {
        let src = b"\nx = 1\ny = 1\n[[commands]]\nname = \"pkg\"\ncol = \"A\"\nrow = 0\ndescription = \"install\"\ncommand = { linux_arch = \"pacman -S x\", macos = \"brew install x\" }\n";
        for (target, want) in [("linux_arch", "pacman -S x"), ("macos", "brew install x")] {
            let (pf, problems) = decode(src, &targets(&[target])).unwrap();
            assert!(problems.is_empty());
            assert_eq!(pf.commands[0].command, want);
        }
        let (pf, problems) = decode(src, &[]).unwrap();
        assert!(problems.is_empty());
        assert_eq!((pf.commands[0].command.as_str(), pf.commands[0].description.as_str()), ("", "install"));
    }

    #[test]
    fn written_commands_lists_every_variant() {
        let raw = b"x = 1\ny = 1\n[[commands]]\nname = \"Up\"\ncommand = { macos = \"brew upgrade\", linux_arch = \"pacman -Syu\" }\n[[commands]]\nname = \"Folder\"\n[[commands.items]]\nname = \"A\"\ncommand = \"echo a\"\n";
        let w = |cell: &str, item: &str, platform: &str, text: &str| Written {
            cell: cell.into(),
            item: item.into(),
            platform: platform.into(),
            text: text.into(),
        };
        assert_eq!(
            written_commands(raw).unwrap(),
            vec![
                w("Up", "", "linux_arch", "pacman -Syu"),
                w("Up", "", "macos", "brew upgrade"),
                w("Folder", "A", "", "echo a"),
            ]
        );
    }

    // The top level matches ignoring case, as the loader always has.
    #[test]
    fn top_level_keys_ignore_case() {
        let (pf, problems) =
            decode(b"X = 2\nY = 3\nTheme = \"nord\"\n[[Commands]]\nname = \"a\"\ncommand = \"echo\"\n", &[]).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((pf.x, pf.y, pf.theme.as_str(), pf.commands.len()), (2, 3, "nord", 1));
    }
}
