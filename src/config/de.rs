//! TOML decoding layer: case-insensitive keys (BurntSushi behavior) and the
//! polymorphic `command` field (string or table of platform variants).
//! Mirrors drako's internal/config/types.go UnmarshalTOML + load.go.

use toml::Value;

use super::types::{AppSettings, Command, CommandItem, InputConfig, ProfileFile};

/// Parse a *.profile.toml document. `target` is the platform variant key
/// (from platform::detect_runtime_target) used to resolve command variants.
pub fn parse_profile(text: &str, target: &str) -> Result<ProfileFile, String> {
    let root = parse_root(text)?;
    let mut p = ProfileFile {
        x: get_int(&root, "x"),
        y: get_int(&root, "y"),
        theme: get_str(&root, "theme"),
        header_art: get_str_opt(&root, "header_art"),
        shell: get_str_opt(&root, "shell"),
        assets: get_str_arr_opt(&root, "assets"),
        commands: Vec::new(),
    };
    if let Some(Value::Array(raw)) = root.get("commands") {
        for entry in raw {
            p.commands.push(decode_command(entry, target)?);
        }
    }
    Ok(p)
}

/// Parse config.toml content. The caller expands env vars first.
pub fn parse_settings(text: &str) -> Result<AppSettings, String> {
    let root = parse_root(text)?;
    let mut s = AppSettings {
        default_shell: get_str(&root, "default_shell"),
        numb_modifier: get_str(&root, "numb_modifier"),
        profile: get_str(&root, "profile"),
        lock_timeout_minutes: get_int_opt(&root, "lock_timeout_minutes"),
        auto_lock_enabled: get_bool_opt(&root, "auto_lock_enabled"),
        env_whitelist: get_str_arr_opt(&root, "env_whitelist").unwrap_or_default(),
        env_blocklist: get_str_arr_opt(&root, "env_blocklist").unwrap_or_default(),
        theme: get_str(&root, "theme"),
        keys: InputConfig::default(),
    };
    if let Some(Value::Table(keys)) = root.get("keys") {
        s.keys = InputConfig {
            disable_wasd_bindings: get_bool_opt(keys, "disable_wasd_bindings").unwrap_or(false),
            disable_vim_bindings: get_bool_opt(keys, "disable_vim_bindings").unwrap_or(false),
            explain: get_str(keys, "explain"),
            inventory: get_str(keys, "inventory"),
            path_grid_mode: get_str(keys, "path_grid_mode"),
            lock: get_str(keys, "lock"),
            profile_prev: get_str(keys, "profile_prev"),
            profile_next: get_str(keys, "profile_next"),
            edit_file: get_str(keys, "edit_file"),
            leader: get_str(keys, "leader"),
            ..InputConfig::default()
        };
    }
    Ok(s)
}

/// Recursively lowercase all table keys, replicating BurntSushi's
/// case-insensitive key matching.
pub fn lowercase_keys(v: Value) -> Value {
    match v {
        Value::Table(t) => Value::Table(
            t.into_iter()
                .map(|(k, v)| (k.to_lowercase(), lowercase_keys(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(lowercase_keys).collect()),
        other => other,
    }
}

type Table = toml::map::Map<String, Value>;

fn parse_root(text: &str) -> Result<Table, String> {
    let table: Table = text.parse().map_err(|e| format!("{e}"))?;
    match lowercase_keys(Value::Table(table)) {
        Value::Table(t) => Ok(t),
        _ => unreachable!("lowercase_keys preserves the value kind"),
    }
}

fn decode_command(v: &Value, target: &str) -> Result<Command, String> {
    let Value::Table(m) = v else {
        return Err("command entry must be a table".into());
    };
    let mut c = Command {
        name: get_str(m, "name"),
        description: get_str(m, "description"),
        row: get_int(m, "row"),
        col: get_str(m, "col"),
        auto_close_execution: get_bool_opt(m, "auto_close_execution"),
        debug_execution: get_bool_opt(m, "debug_execution"),
        ..Default::default()
    };
    let (cmd, note) = resolve_command_field(m.get("command"), target)
        .map_err(|e| format!("command {:?}: {e}", c.name))?;
    c.command = cmd;
    c.description = append_note(&c.description, &note);

    if let Some(Value::Array(items)) = m.get("items") {
        for raw in items {
            let Value::Table(im) = raw else {
                return Err(format!("command {:?}: items must be tables", c.name));
            };
            let mut item = CommandItem {
                name: get_str(im, "name"),
                description: get_str(im, "description"),
                auto_close_execution: get_bool_opt(im, "auto_close_execution"),
                debug_execution: get_bool_opt(im, "debug_execution"),
                ..Default::default()
            };
            let (icmd, inote) = resolve_command_field(im.get("command"), target)
                .map_err(|e| format!("command {:?}, item {:?}: {e}", c.name, item.name))?;
            item.command = icmd;
            item.description = append_note(&item.description, &inote);
            c.items.push(item);
        }
    }
    Ok(c)
}

/// Turn a decoded TOML command value (string or variant table) into a
/// resolved command string plus an optional description note.
fn resolve_command_field(v: Option<&Value>, target: &str) -> Result<(String, String), String> {
    match v {
        None => Ok((String::new(), String::new())),
        Some(Value::String(s)) => Ok((s.clone(), String::new())),
        Some(Value::Table(t)) => {
            let mut variants = Vec::with_capacity(t.len());
            for (k, raw) in t {
                let Value::String(s) = raw else {
                    return Err(format!("command variant {k:?} must be a string"));
                };
                variants.push((k.as_str(), s.as_str()));
            }
            if let Some((_, cmd)) = variants.iter().find(|(k, _)| *k == target) {
                return Ok(((*cmd).into(), String::new()));
            }
            if target.starts_with("linux_")
                && let Some((_, cmd)) = variants.iter().find(|(k, _)| *k == "linux_generic")
            {
                return Ok(((*cmd).into(), String::new()));
            }
            let mut keys: Vec<&str> = variants.iter().map(|(k, _)| *k).collect();
            keys.sort_unstable();
            Ok((
                String::new(),
                format!(
                    "[no command variant for this platform ({target}); available: {}]",
                    keys.join(", ")
                ),
            ))
        }
        Some(other) => Err(format!(
            "command must be a string or a table of platform variants, got {}",
            other.type_str()
        )),
    }
}

/// Attach a resolution note to a description.
fn append_note(desc: &str, note: &str) -> String {
    if note.is_empty() {
        desc.into()
    } else if desc.trim().is_empty() {
        note.into()
    } else {
        format!("{desc}\n\n{note}")
    }
}

fn get_str(t: &Table, key: &str) -> String {
    get_str_opt(t, key).unwrap_or_default()
}

fn get_str_opt(t: &Table, key: &str) -> Option<String> {
    match t.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn get_int(t: &Table, key: &str) -> i64 {
    get_int_opt(t, key).unwrap_or(0)
}

fn get_int_opt(t: &Table, key: &str) -> Option<i64> {
    match t.get(key) {
        Some(Value::Integer(n)) => Some(*n),
        _ => None,
    }
}

fn get_bool_opt(t: &Table, key: &str) -> Option<bool> {
    match t.get(key) {
        Some(Value::Boolean(b)) => Some(*b),
        _ => None,
    }
}

fn get_str_arr_opt(t: &Table, key: &str) -> Option<Vec<String>> {
    match t.get(key) {
        Some(Value::Array(a)) => Some(
            a.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    }
}

/// Expand $VAR and ${VAR} against the process environment; unknown variables
/// expand to the empty string (Go os.ExpandEnv semantics). A '$' not
/// followed by a variable name is kept literally.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some(&(start, '{')) => {
                chars.next();
                let rest = &s[start + 1..];
                match rest.find('}') {
                    Some(end) => {
                        let name = &rest[..end];
                        out.push_str(&std::env::var(name).unwrap_or_default());
                        for _ in 0..end + 1 {
                            chars.next();
                        }
                    }
                    None => {
                        // Unclosed brace: keep the rest literally.
                        out.push_str("${");
                        out.push_str(rest);
                        break;
                    }
                }
            }
            Some(&(start, c2)) if c2 == '_' || c2.is_ascii_alphanumeric() => {
                let rest = &s[start..];
                let end = rest
                    .find(|ch: char| ch != '_' && !ch.is_ascii_alphanumeric())
                    .unwrap_or(rest.len());
                let name = &rest[..end];
                out.push_str(&std::env::var(name).unwrap_or_default());
                for _ in 0..name.chars().count() {
                    chars.next();
                }
            }
            _ => out.push('$'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_known_and_unknown_vars() {
        unsafe { std::env::set_var("RAKO_TEST_VAR", "hello") };
        assert_eq!(expand_env("say $RAKO_TEST_VAR!"), "say hello!");
        assert_eq!(expand_env("say ${RAKO_TEST_VAR}s"), "say hellos");
        assert_eq!(expand_env("none: $RAKO_TEST_UNSET_VAR."), "none: .");
        assert_eq!(expand_env("price $ 5"), "price $ 5");
        assert_eq!(expand_env("no vars"), "no vars");
    }

    #[test]
    fn profile_keys_are_case_insensitive() {
        let p = parse_profile(
            "X = 2\nY = 3\nTheme = \"dracula\"\n[[Commands]]\nName = \"hi\"\nCommand = \"echo hi\"\nCol = \"a\"\nRow = 0\n",
            "linux_debian",
        )
        .unwrap();
        assert_eq!((p.x, p.y), (2, 3));
        assert_eq!(p.theme, "dracula");
        assert_eq!(p.commands.len(), 1);
        assert_eq!(p.commands[0].name, "hi");
        assert_eq!(p.commands[0].command, "echo hi");
    }

    #[test]
    fn string_command_passes_through() {
        let p = parse_profile(
            "x = 1\ny = 1\n[[commands]]\nname = \"n\"\ncommand = \"top\"\ncol = \"a\"\nrow = 0\n",
            "macos",
        )
        .unwrap();
        assert_eq!(p.commands[0].command, "top");
        assert_eq!(p.commands[0].auto_close_execution, None);
        assert_eq!(p.commands[0].debug_execution, None);
    }

    #[test]
    fn variant_table_resolves_target() {
        let text = "x = 1\ny = 1\n[[commands]]\nname = \"up\"\ncol = \"a\"\nrow = 0\ncommand = { linux_debian = \"apt\", linux_arch = \"pacman\", macos = \"brew\" }\n";
        assert_eq!(parse_profile(text, "linux_arch").unwrap().commands[0].command, "pacman");
        assert_eq!(parse_profile(text, "macos").unwrap().commands[0].command, "brew");
    }

    #[test]
    fn linux_generic_fallback_only_for_linux() {
        let text = "x = 1\ny = 1\n[[commands]]\nname = \"up\"\ncol = \"a\"\nrow = 0\ncommand = { linux_generic = \"gen\" }\n";
        assert_eq!(parse_profile(text, "linux_void").unwrap().commands[0].command, "gen");
        let mac = parse_profile(text, "macos").unwrap();
        assert_eq!(mac.commands[0].command, "");
        assert_eq!(
            mac.commands[0].description,
            "[no command variant for this platform (macos); available: linux_generic]"
        );
    }

    #[test]
    fn missing_variant_note_appends_to_description_sorted() {
        let text = "x = 1\ny = 1\n[[commands]]\nname = \"up\"\ncol = \"a\"\nrow = 0\ndescription = \"updates\"\ncommand = { windows = \"w\", macos = \"m\" }\n";
        let p = parse_profile(text, "linux_debian").unwrap();
        assert_eq!(p.commands[0].command, "");
        assert_eq!(
            p.commands[0].description,
            "updates\n\n[no command variant for this platform (linux_debian); available: macos, windows]"
        );
    }

    #[test]
    fn items_resolve_variants_and_flags() {
        let text = concat!(
            "x = 1\ny = 1\n",
            "[[commands]]\nname = \"folder\"\ncol = \"a\"\nrow = 0\n",
            "[[commands.items]]\nname = \"i1\"\ncommand = { linux_debian = \"apt\" }\nauto_close_execution = false\n",
            "[[commands.items]]\nname = \"i2\"\ncommand = \"plain\"\ndebug_execution = true\n",
        );
        let p = parse_profile(text, "linux_debian").unwrap();
        let items = &p.commands[0].items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].command, "apt");
        assert_eq!(items[0].auto_close_execution, Some(false));
        assert_eq!(items[1].command, "plain");
        assert_eq!(items[1].debug_execution, Some(true));
        assert_eq!(p.commands[0].command, ""); // folder cell: no own command
    }

    #[test]
    fn inline_items_array_also_works() {
        let text = "x = 1\ny = 1\n[[commands]]\nname = \"f\"\ncol = \"a\"\nrow = 0\nitems = [ { name = \"a\", command = \"x\" } ]\n";
        let p = parse_profile(text, "linux_debian").unwrap();
        assert_eq!(p.commands[0].items[0].command, "x");
    }

    #[test]
    fn bad_variant_value_errors() {
        let text = "x = 1\ny = 1\n[[commands]]\nname = \"n\"\ncol = \"a\"\nrow = 0\ncommand = { linux_debian = 5 }\n";
        let err = parse_profile(text, "linux_debian").unwrap_err();
        assert!(err.contains("linux_debian"), "{err}");
        let text2 = "x = 1\ny = 1\n[[commands]]\nname = \"n\"\ncol = \"a\"\nrow = 0\ncommand = 5\n";
        assert!(parse_profile(text2, "linux_debian").is_err());
    }

    #[test]
    fn profile_optionals_and_last_row() {
        let text = "x = 1\ny = 3\nheader_art = \"ART\"\nshell = \"fish\"\nassets = [\"a/b\"]\n[[commands]]\nname = \"n\"\ncommand = \"c\"\ncol = \"z\"\nrow = -1\n";
        let p = parse_profile(text, "linux_debian").unwrap();
        assert_eq!(p.header_art.as_deref(), Some("ART"));
        assert_eq!(p.shell.as_deref(), Some("fish"));
        assert_eq!(p.assets, Some(vec!["a/b".to_string()]));
        assert_eq!(p.commands[0].row, -1);
        assert_eq!(p.commands[0].col, "z");
    }

    #[test]
    fn settings_parse_with_keys_section() {
        let text = concat!(
            "default_shell = \"zsh\"\nprofile = \"work\"\ntheme = \"nord\"\n",
            "lock_timeout_minutes = 10\nauto_lock_enabled = false\n",
            "env_whitelist = [\"HOME\", \"PATH\"]\n",
            "[keys]\nexplain = \"x\"\ndisable_vim_bindings = true\n",
        );
        let s = parse_settings(text).unwrap();
        assert_eq!(s.default_shell, "zsh");
        assert_eq!(s.profile, "work");
        assert_eq!(s.theme, "nord");
        assert_eq!(s.lock_timeout_minutes, Some(10));
        assert_eq!(s.auto_lock_enabled, Some(false));
        assert_eq!(s.env_whitelist, vec!["HOME".to_string(), "PATH".to_string()]);
        assert_eq!(s.keys.explain, "x");
        assert!(s.keys.disable_vim_bindings);
        assert!(!s.keys.disable_wasd_bindings);
    }

    #[test]
    fn settings_empty_is_all_defaults() {
        let s = parse_settings("").unwrap();
        assert_eq!(s.default_shell, "");
        assert_eq!(s.lock_timeout_minutes, None);
        assert_eq!(s.auto_lock_enabled, None);
    }
}
