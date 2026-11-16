use std::process::Command;

use super::look_path;

/// Prepares the user's own editor on path. Nothing runs until the caller runs
/// it; the TUI lends it the terminal.
pub fn editor(path: &std::path::Path) -> Result<Command, String> {
    let parts = resolve_editor(std::env::var("VISUAL").ok(), std::env::var("EDITOR").ok())?;
    let mut cmd = Command::new(&parts[0]);
    cmd.args(&parts[1..]).arg(path);
    Ok(cmd)
}

/// Picks the user's editor: $VISUAL, $EDITOR (either may carry arguments,
/// e.g. "code -w"), then common fallbacks.
fn resolve_editor(visual: Option<String>, editor: Option<String>) -> Result<Vec<String>, String> {
    for v in [visual, editor].into_iter().flatten() {
        let parts: Vec<String> = v.split_whitespace().map(str::to_string).collect();
        if !parts.is_empty() {
            return Ok(parts);
        }
    }
    for candidate in ["nano", "vim", "vi"] {
        if look_path(candidate).is_some() {
            return Ok(vec![candidate.to_string()]);
        }
    }
    if cfg!(windows) {
        return Ok(vec!["notepad".to_string()]);
    }
    Err("no editor found: set $EDITOR".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(resolve_editor(s("visual-ed"), s("other-ed")).unwrap(), ["visual-ed"], "VISUAL wins over EDITOR");
        assert_eq!(resolve_editor(s(""), s("code -w")).unwrap(), ["code", "-w"], "EDITOR with arguments splits");
        // The machine may or may not have nano/vim; either a fallback or the
        // set-$EDITOR error is acceptable, never an empty success.
        if let Ok(ed) = resolve_editor(None, s("  ")) {
            assert!(!ed.is_empty());
        }
    }
}
