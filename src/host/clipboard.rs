use std::io::Write;
use std::process::Stdio;

use crate::proc::Tool;

/// Attempts to copy text to the clipboard using various methods based on the
/// current environment, in order of preference: the platform's clipboard
/// tools first, then OSC52 (the terminal's own clipboard).
pub fn copy_to_clipboard(s: &str) {
    if s.trim().is_empty() {
        return;
    }
    if !try_platform_clipboard(s) {
        try_osc52(s);
    }
}

fn try_platform_clipboard(s: &str) -> bool {
    if cfg!(target_os = "linux") {
        return match linux_clipboard_tool() {
            Some((tool, args)) => try_tool(s, tool, args),
            None => false,
        };
    }
    if cfg!(target_os = "macos") {
        return try_tool(s, Tool::PBCOPY, &[]);
    }
    if cfg!(windows) {
        // PowerShell first, then clip.exe.
        let args = powershell_clipboard_args(s);
        return Tool::POWERSHELL.command(&args).status().is_ok_and(|st| st.success())
            || try_tool(s, Tool::CLIP_EXE, &[]);
    }
    false
}

/// Picks the clipboard program for this Linux session, with the arguments
/// that make it read the text from its input.
fn linux_clipboard_tool() -> Option<(Tool, &'static [&'static str])> {
    if is_wayland() && Tool::WL_COPY.found() {
        return Some((Tool::WL_COPY, &[]));
    }
    if Tool::XCLIP.found() {
        return Some((Tool::XCLIP, &["-selection", "clipboard"]));
    }
    if Tool::XSEL.found() {
        return Some((Tool::XSEL, &["--clipboard", "--input"]));
    }
    None
}

fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.contains("wayland"))
}

/// Copies text using the OSC52 escape sequence, wrapped for tmux and screen
/// when one of them is detected.
fn try_osc52(s: &str) -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let seq = osc52(s, set("TMUX"), set("STY"));
    match std::io::stderr().write_all(seq.as_bytes()) {
        Ok(()) => {
            log::info!("Attempted to copy to clipboard using OSC52");
            true
        }
        Err(e) => {
            log::warn!("OSC52 copy failed: {e}");
            false
        }
    }
}

fn osc52(s: &str, tmux: bool, screen: bool) -> String {
    let enc = base64(s.as_bytes());
    if tmux {
        // Tmux requires special wrapping: \x1bPtmux;\x1b ... \x1b\\
        format!("\x1bPtmux;\x1b\x1b]52;c;{enc}\x07\x1b\\")
    } else if screen {
        // Screen requires special wrapping: \x1bP ... \x1b\\
        format!("\x1bP\x1b]52;c;{enc}\x07\x1b\\")
    } else {
        format!("\x1b]52;c;{enc}\x07")
    }
}

/// Copies text by feeding it to a clipboard program.
fn try_tool(s: &str, tool: Tool, args: &[&str]) -> bool {
    if !tool.found() {
        return false;
    }
    let fed = (|| {
        let mut child =
            tool.command(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(s.as_bytes())?;
        }
        child.wait()
    })();
    match fed {
        Ok(status) if status.success() => {
            log::info!("Successfully copied to clipboard using: {tool} {args:?}");
            true
        }
        Ok(status) => {
            log::warn!("Clipboard command failed: {tool} {args:?}, error: {status}");
            false
        }
        Err(e) => {
            log::warn!("Clipboard command failed: {tool} {args:?}, error: {e}");
            false
        }
    }
}

/// Passes s as base64 inside a single-quoted literal, so PowerShell never
/// parses the copied text ($(...), quotes, backticks).
fn powershell_clipboard_args(s: &str) -> Vec<String> {
    let script = format!(
        "Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')))",
        base64(s.as_bytes())
    );
    ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script].iter().map(|a| a.to_string()).collect()
}

/// Standard base64, padded.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, &b)| acc | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (input, want) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy"), ("Übung", "w5xidW5n")]
        {
            assert_eq!(base64(input.as_bytes()), want);
        }
    }

    // The copied text must reach PowerShell only as inert base64, never as
    // script source it would expand or execute.
    #[test]
    fn powershell_clipboard_args_keep_text_inert() {
        let payload = "echo \"$(Remove-Item ~\\x)\"; calc; `n 'q' $HOME Übung";
        let args = powershell_clipboard_args(payload);
        let script = args.last().unwrap();
        assert!(!script.contains("Remove-Item") && !script.contains("$HOME"), "payload leaked: {script}");
        let literal = script.split("FromBase64String('").nth(1).and_then(|r| r.split("')").next()).unwrap();
        assert_eq!(literal, base64(payload.as_bytes()));
        assert!(literal.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)));
    }

    #[test]
    fn osc52_wraps_for_multiplexers() {
        assert_eq!(osc52("x", false, false), "\x1b]52;c;eA==\x07");
        assert_eq!(osc52("x", true, false), "\x1bPtmux;\x1b\x1b]52;c;eA==\x07\x1b\\");
        assert_eq!(osc52("x", false, true), "\x1bP\x1b]52;c;eA==\x07\x1b\\");
    }
}
