//! drako's internal/arch: no code of its own. Its test keeps rako's module
//! rules true: which modules may start processes, use the network or touch
//! files.
//!
//! The test reads rako's source with syn, walking the module tree from
//! lib.rs; whatever sits under #[cfg(test)] is left out, as Go's _test.go
//! files are. A path counts once its use aliases are resolved, so `use
//! std::fs; fs::write(..)` is std::fs::write. Arguments of macros (format!,
//! vec!, assert! …) are read as expressions too.

#![cfg(test)]

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};

/// A rule ties one thing code can do to the world to the modules allowed to
/// do it. Naming a path that starts with any of paths counts as doing it.
struct Rule {
    capability: &'static str,
    /// Full paths, matched by whole segments: "std::fs" matches
    /// std::fs::write and std::fs, not std::fsx.
    paths: &'static [&'static str],
    /// Methods taking no argument but the receiver: a Path's own way to the
    /// disk (path.exists()), which no use names.
    methods: &'static [&'static str],
    /// Macros, by name.
    macros: &'static [&'static str],
    /// Modules directly under src/.
    allowed: &'static [&'static str],
    /// When set, the rule binds just these modules and allows none of them.
    only: &'static [&'static str],
}

const NONE: &[&str] = &[];

const RULES: &[Rule] = &[
    Rule {
        capability: "start processes",
        paths: &[
            "std::process::Command",
            "std::os::unix::process",
            "std::os::windows::process",
            "nix::unistd::fork",
            "nix::unistd::execv",
            "nix::unistd::execve",
            "nix::unistd::execvp",
        ],
        methods: NONE,
        macros: NONE,
        allowed: &["proc"],
        only: NONE,
    },
    Rule {
        capability: "use the network",
        paths: &["std::net"],
        methods: NONE,
        macros: NONE,
        allowed: &["summon", "host"],
        only: NONE,
    },
    Rule {
        capability: "touch files",
        // Not tui: the screen code reaches the disk through lair and host.
        // summon owns its quarantine, multiplex its batch scripts.
        paths: &["std::fs", "std::os::unix::fs", "std::os::windows::fs", "cap_std"],
        methods: NONE,
        macros: NONE,
        allowed: &["lair", "summon", "proc", "host", "multiplex", "cli", "app"],
        only: NONE,
    },
    Rule {
        // Outside its folder rako writes only in the lines listed in
        // KNOWN_EXCEPTIONS: summon's quarantine, multiplex's batch scripts.
        // Inside it, lair writes through its cap-std Dir, the --cwd-file
        // included. Every module is checked; none is allowed.
        capability: "write a file by path",
        paths: &[
            "std::fs::write",
            "std::fs::File::create",
            "std::fs::File::create_new",
            "std::fs::OpenOptions",
            "std::fs::remove_file",
            "std::fs::remove_dir",
            "std::fs::remove_dir_all",
            "std::fs::rename",
            "std::fs::copy",
            "std::fs::create_dir",
            "std::fs::create_dir_all",
            "std::fs::DirBuilder",
            "std::fs::set_permissions",
            "std::fs::hard_link",
            "std::os::unix::fs::symlink",
            "std::os::unix::fs::chown",
            "std::os::unix::fs::lchown",
        ],
        methods: NONE,
        macros: NONE,
        allowed: NONE,
        only: NONE,
    },
    Rule {
        // lair reads rako's files through its cap-std Dir, so nothing can
        // leave the config folder; cli reaches rako's folder through lair.
        // Reading by path would step around that; the few lines that must
        // are KNOWN_EXCEPTIONS.
        capability: "read a file by path instead of through the lair's root",
        paths: &[
            "std::fs::read",
            "std::fs::read_to_string",
            "std::fs::File::open",
            "std::fs::read_dir",
            "std::fs::metadata",
            "std::fs::symlink_metadata",
            "std::fs::read_link",
            "std::fs::canonicalize",
            "std::fs::exists",
        ],
        // is_dir, is_file, is_symlink and metadata are left out: file
        // metadata answers to the same names, and syn sees no types.
        methods: &["exists", "try_exists", "symlink_metadata", "read_dir", "read_link", "canonicalize"],
        macros: NONE,
        allowed: NONE,
        only: &["lair", "cli"],
    },
    Rule {
        // Only the shells talk to the user. Everything beneath them returns
        // values and errors, so what the user is told is decided in one
        // layer.
        capability: "print to the user's terminal",
        paths: NONE,
        methods: NONE,
        macros: &["print", "println", "eprint", "eprintln"],
        allowed: &["cli", "app", "tui"],
        only: NONE,
    },
    Rule {
        // A Lua script has the user's full rights: the interpreter's own os
        // and io libraries start programs and write files, which the rules
        // above cannot see inside a dependency. So the interpreter has one
        // door, rako run-lua.
        capability: "run a Lua script",
        paths: &["mlua"],
        methods: NONE,
        macros: NONE,
        allowed: &["cli"],
        only: NONE,
    },
];

/// Pure modules hold values and decisions only: none of them appears in a
/// rule's allowed list, and of rako's own modules they may use only each
/// other. text, tomlx and localpath are rako's helpers, where drako has Go's
/// standard library.
const PURE: &[&str] = &["profile", "settings", "equip", "launch", "glyph", "registry", "text", "tomlx", "localpath", "version"];

/// Effects are the modules that touch the world. Each is audited on its own,
/// so of rako's modules they may use only pure ones, and proc: the one way
/// to start a program.
const EFFECTS: &[&str] = &["lair", "proc", "summon", "host", "multiplex"];

/// Every place the code breaks a rule today, as "module/file.rs what". The
/// list may only shrink: a step that moves an effect to its home deletes the
/// lines it has made untrue.
const KNOWN_EXCEPTIONS: &[&str] = &[
    // use the network

    // touch files

    // write a file by path: the complete list of where rako writes outside lair's root
    "lair/mod.rs std::fs::create_dir_all",      // create: the folder has to exist before it can be opened
    "lair/mod.rs std::fs::remove_dir_all",      // destroy: a folder cannot remove itself through its own handle
    "multiplex/mod.rs std::fs::DirBuilder",     // start: the batch's private folder in /tmp
    "multiplex/mod.rs std::fs::create_dir_all", // launch_in: the same folder, when a caller hands one in
    "multiplex/mod.rs std::fs::OpenOptions",    // one 0700 script per cell; each deletes itself when run
    "multiplex/mod.rs std::fs::remove_dir_all", // the folder, after a failed launch
    "summon/quarantine.rs std::fs::DirBuilder", // the quarantine's private folder in /tmp
    "summon/quarantine.rs std::fs::remove_dir_all", // drop: the quarantine, after every summon
    "summon/fetch.rs std::fs::write",           // the download, into the quarantine
    "summon/fetch.rs std::fs::remove_file",     // a failed or oversized download

    // read a file by path instead of through the lair's root
    "lair/files.rs std::fs::read",           // read: follows a file the user linked out of the folder
    "lair/files.rs std::fs::metadata",       // stat, read's twin; and explain, to recognise a linked subfolder
    "lair/linktarget.rs std::fs::read_link", // dir_link_target: whether the folder itself is a link cannot be asked through its own handle
    "cli/check.rs std::fs::read",            // a file you name by path, outside rako's folder
    "cli/check.rs std::fs::metadata",        // same
    "cli/check.rs std::fs::read_dir",        // same: drako's filepath.Glob
    "cli/runlua.rs std::fs::read",           // the script you name by path: drako's gopher-lua reads it in DoFile
    "cli/summon.rs .canonicalize()",         // the folder you name, its links resolved before the config-folder check
];

#[test]
fn modules_keep_to_their_capabilities() {
    let found = violations_by_capability(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    let mut failures = Vec::new();
    for (v, capability) in &found {
        if !KNOWN_EXCEPTIONS.contains(&v.as_str()) {
            failures.push(format!("new violation: {v:?} ({capability})\n\tThe rules at the top of src/arch.rs say which module this belongs in."));
        }
    }
    for e in KNOWN_EXCEPTIONS {
        if !found.contains_key(*e) {
            failures.push(format!("stale exception: {e:?}\n\tThe code no longer does this. Delete the line from KNOWN_EXCEPTIONS."));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Go's unsafe and cgo rule: the compiler holds the whole crate to it.
#[test]
fn the_crate_forbids_unsafe_code() {
    let lib = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    assert!(lib.lines().any(|l| l.trim() == "#![forbid(unsafe_code)]"), "src/lib.rs must keep #![forbid(unsafe_code)]");
}

/// Every rule broken by rako's non-test code under src, each with the
/// capability it breaks.
fn violations_by_capability(src: &Path) -> std::collections::BTreeMap<String, &'static str> {
    let mut out = std::collections::BTreeMap::new();
    for (rel, module, file) in modules(src) {
        let uses = Uses::of(&file, &rel);
        let ours = |p: &str| p.strip_prefix("crate::").map(|rest| rest.split("::").next().unwrap_or_default().to_string());
        for p in &uses.paths {
            let Some(dep) = ours(p) else { continue };
            if dep == module {
                continue;
            }
            let pure_breaks = PURE.contains(&module.as_str()) && !PURE.contains(&dep.as_str());
            let effect_breaks = EFFECTS.contains(&module.as_str()) && dep != "proc" && !PURE.contains(&dep.as_str());
            if pure_breaks || effect_breaks {
                out.insert(format!("{rel} crate::{dep}"), "use a module above its layer");
            }
        }
        for r in RULES {
            if r.allowed.contains(&module.as_str()) || (!r.only.is_empty() && !r.only.contains(&module.as_str())) {
                continue;
            }
            for p in &uses.paths {
                if let Some(hit) = r.paths.iter().find(|want| starts_with_segments(p, want)) {
                    out.insert(format!("{rel} {hit}"), r.capability);
                }
            }
            for m in &uses.methods {
                if r.methods.contains(&m.as_str()) {
                    out.insert(format!("{rel} .{m}()"), r.capability);
                }
            }
            for m in &uses.macros {
                if r.macros.contains(&m.as_str()) {
                    out.insert(format!("{rel} {m}!"), r.capability);
                }
            }
        }
    }
    out
}

/// Reports whether path starts with want, whole segments only.
fn starts_with_segments(path: &str, want: &str) -> bool {
    path == want || path.strip_prefix(want).is_some_and(|rest| rest.starts_with("::"))
}

/// Every non-test source file of the library, as (path from src, the module
/// directly under src it belongs to, its syntax with test items removed).
fn modules(src: &Path) -> Vec<(String, String, syn::File)> {
    let mut out = Vec::new();
    walk(src, &src.join("lib.rs"), None, &mut out);
    out
}

fn walk(src: &Path, file: &Path, top: Option<&str>, out: &mut Vec<(String, String, syn::File)>) {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let mut syntax = syn::parse_file(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    strip_tests(&mut syntax.items);
    // Where this file's own `mod x;` children live: next to lib.rs and
    // mod.rs, in a folder of the file's name otherwise.
    let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = if stem == "lib" || stem == "mod" { file.parent().unwrap().to_path_buf() } else { file.with_extension("") };
    for item in &syntax.items {
        let syn::Item::Mod(m) = item else { continue };
        if m.content.is_some() {
            continue; // inline: read with this file
        }
        let name = m.ident.to_string();
        let child = [dir.join(format!("{name}.rs")), dir.join(&name).join("mod.rs")]
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| panic!("mod {name} of {}: no file", file.display()));
        walk(src, &child, Some(top.unwrap_or(&name)), out);
    }
    if let Some(top) = top {
        let rel = file.strip_prefix(src).unwrap().to_string_lossy().replace('\\', "/");
        out.push((rel, top.to_string(), syntax));
    }
}

/// Removes every item under #[cfg(test)], here and in inline modules.
fn strip_tests(items: &mut Vec<syn::Item>) {
    items.retain(|item| !is_test(item_attrs(item)));
    for item in items {
        if let syn::Item::Mod(syn::ItemMod { content: Some((_, inner)), .. }) = item {
            strip_tests(inner);
        }
    }
}

fn item_attrs(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Mod(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

/// Reports whether attrs hold a cfg that only a test build meets:
/// #[cfg(test)], #[cfg(all(test, unix))], and the inner #![cfg(test)].
fn is_test(attrs: &[syn::Attribute]) -> bool {
    fn needs_test(m: &syn::Meta) -> bool {
        match m {
            syn::Meta::Path(p) => p.is_ident("test"),
            syn::Meta::List(l) if l.path.is_ident("all") => l
                .parse_args_with(Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
                .is_ok_and(|ms| ms.iter().any(needs_test)),
            _ => false,
        }
    }
    attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().is_ok_and(|m| needs_test(&m)))
}

/// What one file reaches for: every path it names, resolved through its use
/// aliases to a full path; the receiver-only methods it calls; the macros.
#[derive(Default)]
struct Uses {
    paths: BTreeSet<String>,
    methods: BTreeSet<String>,
    macros: BTreeSet<String>,
}

impl Uses {
    fn of(file: &syn::File, rel: &str) -> Uses {
        // A file whose whole content is #![cfg(test)] counts for nothing.
        if is_test(&file.attrs) {
            return Uses::default();
        }
        let module: Vec<String> = module_path(rel);
        let mut aliases = Aliases { module: module.clone(), map: HashMap::new() };
        aliases.visit_file(file);
        let mut v = Collect { aliases: &aliases, uses: Uses::default() };
        v.visit_file(file);
        v.uses
    }
}

/// The module path of the file at rel: lair/cwd.rs is crate::lair::cwd.
fn module_path(rel: &str) -> Vec<String> {
    let mut parts: Vec<String> = rel.trim_end_matches(".rs").split('/').map(String::from).collect();
    if parts.last().is_some_and(|p| p == "mod") {
        parts.pop();
    }
    std::iter::once("crate".to_string()).chain(parts).collect()
}

/// The names a file's use declarations bring in, each to its full path.
struct Aliases {
    module: Vec<String>,
    map: HashMap<String, String>,
}

impl Aliases {
    /// The full path of segs: crate, self and super made absolute, a first
    /// segment a use brought in replaced by what it names.
    fn resolve(&self, segs: &[String]) -> String {
        let Some(first) = segs.first() else { return String::new() };
        let full: Vec<String> = match first.as_str() {
            "crate" => segs.to_vec(),
            "self" => self.module.iter().cloned().chain(segs[1..].iter().cloned()).collect(),
            "super" => {
                let ups = segs.iter().take_while(|s| *s == "super").count();
                let keep = self.module.len().saturating_sub(ups).max(1);
                self.module[..keep].iter().cloned().chain(segs[ups..].iter().cloned()).collect()
            }
            _ => match self.map.get(first) {
                Some(target) => std::iter::once(target.clone()).chain(segs[1..].iter().cloned()).collect(),
                None => segs.to_vec(),
            },
        };
        full.join("::")
    }

    fn add_tree(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.add_tree(prefix, &p.tree);
                prefix.pop();
            }
            syn::UseTree::Name(n) => {
                let name = n.ident.to_string();
                if name == "self" {
                    if let Some(last) = prefix.last().cloned() {
                        let full = self.resolve(prefix);
                        self.map.insert(last, full);
                    }
                } else {
                    prefix.push(name.clone());
                    let full = self.resolve(prefix);
                    prefix.pop();
                    self.map.insert(name, full);
                }
            }
            syn::UseTree::Rename(r) => {
                prefix.push(r.ident.to_string());
                let full = self.resolve(prefix);
                prefix.pop();
                self.map.insert(r.rename.to_string(), full);
            }
            syn::UseTree::Glob(_) => {}
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    self.add_tree(prefix, t);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Aliases {
    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        self.add_tree(&mut Vec::new(), &u.tree);
    }
}

struct Collect<'a> {
    aliases: &'a Aliases,
    uses: Uses,
}

impl Collect<'_> {
    fn add_tree(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.add_tree(prefix, &p.tree);
                prefix.pop();
            }
            syn::UseTree::Name(n) => {
                let name = n.ident.to_string();
                if name != "self" {
                    prefix.push(name);
                }
                let full = self.aliases.resolve(prefix);
                self.uses.paths.insert(full);
                if n.ident != "self" {
                    prefix.pop();
                }
            }
            syn::UseTree::Rename(r) => {
                prefix.push(r.ident.to_string());
                let full = self.aliases.resolve(prefix);
                self.uses.paths.insert(full);
                prefix.pop();
            }
            syn::UseTree::Glob(_) => {
                let full = self.aliases.resolve(prefix);
                self.uses.paths.insert(full);
            }
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    self.add_tree(prefix, t);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Collect<'_> {
    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        self.add_tree(&mut Vec::new(), &u.tree);
    }

    fn visit_path(&mut self, p: &'ast syn::Path) {
        let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        self.uses.paths.insert(self.aliases.resolve(&segs));
        visit::visit_path(self, p);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.args.is_empty() {
            self.uses.methods.insert(call.method.to_string());
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Some(name) = mac.path.segments.last() {
            self.uses.macros.insert(name.ident.to_string());
        }
        // Most macros take expressions separated by commas; read them.
        if let Ok(args) = mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
            for arg in &args {
                self.visit_expr(arg);
            }
        }
        visit::visit_macro(self, mac);
    }
}

/// The sources the walk found are the library's: the files test modules
/// live in are not among them.
#[test]
fn test_files_are_not_walked() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let rels: Vec<String> = modules(&src).into_iter().map(|(rel, _, _)| rel).collect();
    for test_only in ["tui/tests/mod.rs", "lair/deck_tests/mod.rs", "lair/testdir.rs", "arch.rs"] {
        assert!(!rels.contains(&test_only.to_string()), "{test_only} was walked");
    }
    for real in ["app.rs", "lair/mod.rs", "lair/cwd.rs", "tui/update.rs", "multiplex/plan.rs"] {
        assert!(rels.contains(&real.to_string()), "{real} was not walked: {rels:?}");
    }
}
