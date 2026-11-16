/// base with RAKO_PROFILE set to the active profile, so scripts can rely on
/// it; with no active profile an inherited value passes through.
pub fn env(base: Vec<(String, String)>, active_profile: &str) -> Vec<(String, String)> {
    if active_profile.is_empty() {
        return base;
    }
    let mut out: Vec<(String, String)> = base.into_iter().filter(|(k, _)| k != "RAKO_PROFILE").collect();
    out.push(("RAKO_PROFILE".to_string(), active_profile.to_string()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    // Commands inherit rako's whole environment; only RAKO_PROFILE is added.
    #[test]
    fn keeps_the_inherited_environment() {
        let out = env(pairs(&[("PATH", "/usr/bin"), ("SECRET", "hunter2")]), "work");
        assert_eq!(out, pairs(&[("PATH", "/usr/bin"), ("SECRET", "hunter2"), ("RAKO_PROFILE", "work")]));
    }

    #[test]
    fn stale_profile_replaced() {
        let out = env(pairs(&[("RAKO_PROFILE", "old"), ("PATH", "/usr/bin")]), "new");
        assert_eq!(out, pairs(&[("PATH", "/usr/bin"), ("RAKO_PROFILE", "new")]));
    }

    #[test]
    fn no_profile_keeps_inherited() {
        let base = pairs(&[("RAKO_PROFILE", "external"), ("PATH", "/usr/bin")]);
        assert_eq!(env(base.clone(), ""), base);
    }
}
