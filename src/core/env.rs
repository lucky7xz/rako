//! Child-process environment assembly: whitelist filtering plus the always-
//! present RAKO_PROFILE. Mirrors drako's internal/core/env.go.

/// Build the child environment for one command run: the whitelist sanitizes
/// the inherited environment, then RAKO_PROFILE is set to the active profile
/// — always, even under a whitelist that omits it, so scripts can rely on
/// it. With no active profile an externally set value passes through.
pub fn command_env(
    base: &[(String, String)],
    whitelist: &[String],
    active_profile: &str,
) -> Vec<(String, String)> {
    let env = prepare_env(base, whitelist);
    if active_profile.is_empty() {
        return env;
    }
    let mut out: Vec<(String, String)> =
        env.into_iter().filter(|(k, _)| k != "RAKO_PROFILE").collect();
    out.push(("RAKO_PROFILE".into(), active_profile.into()));
    out
}

/// The environment variables to use for command execution: pass-through when
/// the whitelist is empty, otherwise only variables matching a whitelist
/// pattern (shell-glob style or exact).
pub fn prepare_env(env: &[(String, String)], whitelist: &[String]) -> Vec<(String, String)> {
    if whitelist.is_empty() {
        return env.to_vec();
    }
    env.iter()
        .filter(|(key, _)| whitelist.iter().any(|p| glob_match(p, key) || key == p))
        .cloned()
        .collect()
}

/// Shell-glob matching with Go filepath.Match semantics: `*` any run of
/// characters, `?` one character, `[a-z]`/`[^a-z]` classes, `\` escapes.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    fn matches(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|skip| matches(&p[1..], &n[skip..])),
            Some('?') => !n.is_empty() && matches(&p[1..], &n[1..]),
            Some('[') => {
                let Some(end) = p.iter().position(|&c| c == ']').filter(|&e| e > 1) else {
                    return false; // malformed class: Go reports ErrBadPattern; treat as no match
                };
                let Some(&c) = n.first() else { return false };
                let (mut class, negate) = if p[1] == '^' { (&p[2..end], true) } else { (&p[1..end], false) };
                let mut hit = false;
                while !class.is_empty() {
                    if class.len() >= 3 && class[1] == '-' {
                        if class[0] <= c && c <= class[2] {
                            hit = true;
                        }
                        class = &class[3..];
                    } else {
                        if class[0] == c {
                            hit = true;
                        }
                        class = &class[1..];
                    }
                }
                hit != negate && matches(&p[end + 1..], &n[1..])
            }
            Some('\\') if p.len() > 1 => {
                !n.is_empty() && p[1] == n[0] && matches(&p[2..], &n[1..])
            }
            Some(&c) => !n.is_empty() && c == n[0] && matches(&p[1..], &n[1..]),
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    matches(&p, &n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn glob_semantics() {
        assert!(glob_match("PATH", "PATH"));
        assert!(glob_match("XDG_*", "XDG_CONFIG_HOME"));
        assert!(glob_match("*_HOME", "CARGO_HOME"));
        assert!(glob_match("LC_??", "LC_TW"));
        assert!(!glob_match("LC_??", "LC_ALL2"));
        assert!(glob_match("[A-Z]ATH", "PATH"));
        assert!(!glob_match("[^P]ATH", "PATH"));
        assert!(!glob_match("XDG_*", "PATH"));
    }

    #[test]
    fn empty_whitelist_passes_everything() {
        let env = pairs(&[("PATH", "/bin"), ("SECRET", "x")]);
        assert_eq!(prepare_env(&env, &[]), env);
    }

    #[test]
    fn whitelist_filters_by_glob_and_exact() {
        let env = pairs(&[("PATH", "/bin"), ("HOME", "/h"), ("SECRET", "x"), ("XDG_DATA", "d")]);
        let wl = vec!["PATH".to_string(), "XDG_*".to_string()];
        let out = prepare_env(&env, &wl);
        assert_eq!(out, pairs(&[("PATH", "/bin"), ("XDG_DATA", "d")]));
    }

    #[test]
    fn rako_profile_always_injected_and_replaced() {
        let env = pairs(&[("RAKO_PROFILE", "stale"), ("PATH", "/bin")]);
        let out = command_env(&env, &[], "work");
        assert_eq!(out.iter().filter(|(k, _)| k == "RAKO_PROFILE").count(), 1);
        assert!(out.contains(&("RAKO_PROFILE".to_string(), "work".to_string())));

        // Whitelist that omits it: still injected.
        let out2 = command_env(&env, &["PATH".to_string()], "work");
        assert!(out2.contains(&("RAKO_PROFILE".to_string(), "work".to_string())));

        // No active profile: external value passes through untouched.
        let out3 = command_env(&env, &[], "");
        assert!(out3.contains(&("RAKO_PROFILE".to_string(), "stale".to_string())));
    }
}
