//! rako run-lua runs a Lua script with the interpreter built into rako (Lua
//! 5.1), so a script runs wherever rako does. The interpreter is stock: its
//! standard libraries are open and rako adds nothing to them. A script has
//! the user's full rights, like any command.

use mlua::{Lua, Variadic};

/// Processes 'rako run-lua <script.lua> [args...]'. The path is taken as
/// written. Like lua(1) it exits 0 when the script ends, 1 when it fails or
/// cannot be read; os.exit(n) in the script exits with n.
pub(super) fn handle_run_lua_command(args: &[String]) -> i32 {
    let Some(script) = args.get(2) else {
        eprintln!("rako run-lua: no script given. Usage: rako run-lua <script.lua> [args...]");
        return 1;
    };
    match run(script, &args[3..]) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("rako run-lua: {e}");
            1
        }
    }
}

fn run(script: &str, rest: &[String]) -> Result<(), String> {
    let source = std::fs::read(script).map_err(|e| format!("cannot read {script}: {e}"))?;
    let lua = Lua::new();

    // The script's arguments, as lua(1) hands them over: the arg table
    // (arg[0] is the script) and the chunk's own "...".
    let arg_table = lua.create_table().map_err(words)?;
    arg_table.raw_set(0, script).map_err(words)?;
    for (i, a) in rest.iter().enumerate() {
        arg_table.raw_set(i + 1, a.as_str()).map_err(words)?;
    }
    lua.globals().set("arg", arg_table).map_err(words)?;

    // A first line starting with # is for the shell, as in lua(1).
    let body = if source.starts_with(b"#") {
        let end = source.iter().position(|&b| b == b'\n').unwrap_or(source.len());
        [b"--".as_slice(), &source[..end], &source[end..]].concat()
    } else {
        source
    };
    let chunk = lua.load(body).set_name(format!("@{script}")).into_function().map_err(words)?;
    chunk.call::<()>(Variadic::from_iter(rest.iter().cloned())).map_err(words)
}

/// The interpreter's own words for an error, without the wrapper's labels.
fn words(e: mlua::Error) -> String {
    match e {
        mlua::Error::SyntaxError { message, .. } => message.trim().to_string(),
        mlua::Error::RuntimeError(message) => message.trim().to_string(),
        mlua::Error::CallbackError { cause, .. } => words((*cause).clone()),
        other => other.to_string().trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lair::testdir::TestDir;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn runs_a_script_with_its_arguments() {
        let tmp = TestDir::new();
        let out = tmp.join("out.txt");
        let script = tmp.write(
            "s.lua",
            "local a, b = ...\nlocal f = assert(io.open(arg[3], 'w'))\nf:write(arg[0]:match('s%.lua$'), '|', a, '|', b, '|', #arg, '|', _VERSION)\nf:close()\n",
        );
        let script = script.to_string_lossy().into_owned();
        run(&script, &strings(&["one", "two", &out.to_string_lossy()])).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "s.lua|one|two|3|Lua 5.1");
    }

    #[test]
    fn says_why_a_script_failed() {
        let tmp = TestDir::new();
        let missing = tmp.join("missing.lua").to_string_lossy().into_owned();
        assert!(run(&missing, &[]).unwrap_err().starts_with(&format!("cannot read {missing}: ")));

        let syntax = tmp.write("syntax.lua", "local = 1\n").to_string_lossy().into_owned();
        let err = run(&syntax, &[]).unwrap_err();
        assert!(err.contains("syntax.lua:1:"), "{err}");

        let fails = tmp.write("fails.lua", "\nerror('boom')\n").to_string_lossy().into_owned();
        let err = run(&fails, &[]).unwrap_err();
        assert!(err.contains("fails.lua:2: boom"), "{err}");
    }

    #[test]
    fn a_shebang_line_is_skipped_and_lines_keep_their_numbers() {
        let tmp = TestDir::new();
        let script = tmp.write("she.lua", "#!/usr/bin/env rako run-lua\nerror('here')\n").to_string_lossy().into_owned();
        assert!(run(&script, &[]).unwrap_err().contains("she.lua:2: here"));
    }

    // The shipped example writes two demo profiles that load.
    #[test]
    fn the_shipped_example_writes_profiles_that_load() {
        let tmp = TestDir::new();
        let (_, result) = crate::lair::restore_bootstrap(&tmp.join("rako"));
        result.unwrap();
        let script = tmp.join("rako/luadeck_example/demo.lua").to_string_lossy().into_owned();
        run(&script, &[]).unwrap();
        let (profiles, broken) = crate::lair::discover_profiles_with_errors(&tmp.join("rako/inventory"), &[]);
        assert!(broken.is_empty(), "{broken:?}");
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"demo-grid") && names.contains(&"demo-hello"), "{names:?}");
    }
}
