/// File suffixes identifying rako's two TOML file kinds.
pub const PROFILE_SUFFIX: &str = ".profile.toml";
pub const SPEC_SUFFIX: &str = ".spec.toml";

/// Mirrors rako's 1-9 idiom: every equipped profile stays reachable by one
/// chord (leader 1-9, Alt+1-9).
pub const MAX_EQUIPPED: usize = 9;

/// One matching file found on disk. No parsing is done, so invalid profiles
/// are still listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub file: String, // on-disk filename, e.g. "git.profile.toml"
    pub name: String, // display name, suffix trimmed, e.g. "git"
    pub norm: String, // normalized name for matching, e.g. "git"
}

/// Lowercases a profile reference and strips the known file suffixes, so
/// "Git", "git.profile.toml" and "git.profile" all address the same profile.
pub fn normalize_name(name: &str) -> String {
    let n = name.to_lowercase();
    let n = n.trim();
    let n = n.strip_suffix(".profile.toml").unwrap_or(n);
    let n = n.strip_suffix(".toml").unwrap_or(n);
    n.strip_suffix(".profile").unwrap_or(n).to_string()
}

/// Arranges deck names or filenames as the grid shows them: those named in
/// order first (matched by normalize_name), then the rest sorted by deck name.
pub fn order(items: &[String], order: &[String]) -> Vec<String> {
    let mut rest = items.to_vec();
    rest.sort_by(|a, b| {
        a.strip_suffix(PROFILE_SUFFIX).unwrap_or(a).cmp(b.strip_suffix(PROFILE_SUFFIX).unwrap_or(b))
    });
    let mut ordered = Vec::with_capacity(rest.len());
    for n in order {
        let norm = normalize_name(n);
        if let Some(i) = rest.iter().position(|r| normalize_name(r) == norm) {
            ordered.push(rest.remove(i));
        }
    }
    ordered.extend(rest);
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn normalize_name_forms() {
        for (input, want) in [
            ("Git", "git"),
            ("git.profile.toml", "git"),
            ("git.profile", "git"),
            ("git.toml", "git"),
            ("  WORK  ", "work"),
        ] {
            assert_eq!(normalize_name(input), want);
        }
    }

    // order is the one ordering rule shared by the grid and the inventory.
    #[test]
    fn order_rule() {
        assert_eq!(order(&strings(&["b", "a"]), &[]), ["a", "b"], "no order sorts by name");
        assert_eq!(
            order(&strings(&["git-extra.profile.toml", "git.profile.toml"]), &[]),
            ["git.profile.toml", "git-extra.profile.toml"],
            "filenames sort by deck name"
        );
        assert_eq!(
            order(&strings(&["alpha.profile.toml", "work.profile.toml"]), &strings(&["Work", "ghost"])),
            ["work.profile.toml", "alpha.profile.toml"],
            "saved names match loosely"
        );
    }
}
