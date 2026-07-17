//! Clipboard copy via external tools (wl-copy/xclip/pbcopy/clip.exe).
//! Mirrors drako's ui/clipboard.go.

use std::io::Write;
use std::process::{Command, Stdio};

pub fn copy_to_clipboard(text: &str) {
    let candidates: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else if cfg!(target_os = "windows") {
        &[("clip.exe", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])]
    };

    for (program, args) in candidates {
        let child = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(stdin) = child.stdin.as_mut()
                && stdin.write_all(text.as_bytes()).is_err()
            {
                continue;
            }
            drop(child.stdin.take());
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return;
            }
        }
    }
    log::warn!("no clipboard tool available");
}
