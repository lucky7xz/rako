//! Transports for summon: how bytes get from a git repo or an HTTP URL onto
//! this machine. No validation or policy lives here.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::validate::PROFILE_MAX_SIZE;
use crate::proc::{Command, Tool};
use crate::text::quote;

/// Checks if the URL points to a git repository.
pub fn is_git_url(url: &str) -> bool {
    // SSH format (git@github.com:user/repo.git), the git and ssh protocols,
    // and anything ending in .git.
    url.starts_with("git@") || url.starts_with("git://") || url.starts_with("ssh://") || url.ends_with(".git")
}

/// The address's scheme, lowercased: the letters before its first ':'.
fn scheme(src: &str) -> Option<String> {
    let (scheme, _) = src.split_once(':')?;
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then(|| scheme.to_lowercase())
}

/// Reports whether src travels in the clear: an http:// or git:// address.
/// Anyone on the network path can change what arrives, so such a summon must
/// be pinned.
pub fn unencrypted(src: &str) -> bool {
    matches!(scheme(src).as_deref(), Some("http" | "git"))
}

/// Refuses a git address rako does not clone. Accepted: https://, ssh://,
/// user@host:path, a local path or file://, and http:// or git:// (pinned,
/// see unencrypted). "x::" and other schemes would make git run a helper
/// program (ext:: runs any command).
pub fn check_git_address(addr: &str) -> Result<(), String> {
    let refused = || {
        format!(
            "{}: rako clones only https://, ssh://, user@host:path, local paths, and pinned http:// or git:// addresses",
            quote(addr)
        )
    };
    if addr.contains("::") {
        return Err(refused());
    }
    match addr.split_once("://") {
        Some((scheme, _)) if !matches!(scheme.to_lowercase().as_str(), "https" | "ssh" | "file" | "http" | "git") => {
            Err(refused())
        }
        _ => Ok(()),
    }
}

/// Checks if the URL uses the SSH protocol.
pub fn is_ssh_url(url: &str) -> bool {
    url.starts_with("git@") || url.starts_with("ssh://")
}

/// Reports the user's SSH folder and whether none of the usual key files is
/// in it. With no home directory to look in, nothing is missing.
pub fn missing_ssh_keys() -> Option<PathBuf> {
    let ssh_dir = std::env::home_dir().filter(|h| !h.as_os_str().is_empty())?.join(".ssh");
    let found = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"].iter().any(|key| ssh_dir.join(key).exists());
    (!found).then_some(ssh_dir)
}

/// Resolves a checkout's HEAD commit.
pub fn git_head(dir: &Path) -> Result<String, String> {
    let fail = |why: String| format!("could not resolve the cloned HEAD commit: {why}");
    let out = git(dir, &["rev-parse", "HEAD"]).output().map_err(|e| fail(e.to_string()))?;
    if !out.status.success() {
        return Err(fail(out.status.to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// git, run in the checkout at dir.
fn git(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Tool::GIT.command(["-C"]);
    cmd.arg(dir).args(args).stdin(Stdio::null());
    cmd
}

/// Checks out a commit in a clone.
pub fn git_checkout(dir: &Path, rev: &str) -> Result<(), String> {
    let fail = |why: String, said: &[u8]| {
        format!("pinned commit {rev} is not in the repository: {why}\n{}", String::from_utf8_lossy(said).trim())
    };
    match git(dir, &["-c", "advice.detachedHead=false", "checkout", "-q", "--detach", rev]).output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(fail(out.status.to_string(), &[out.stdout, out.stderr].concat())),
        Err(e) => Err(fail(e.to_string(), b"")),
    }
}

/// Clones repositories by running git.
#[derive(Debug, Default, Clone, Copy)]
pub struct GitCloner;

impl GitCloner {
    pub fn check_git_available(&self) -> Result<(), String> {
        match Tool::GIT.command(["--version"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
            Ok(status) if status.success() => Ok(()),
            _ => Err("git is not installed or not in PATH".to_string()),
        }
    }

    pub fn clone_repo(&self, url: &str, dest_dir: &Path) -> Result<(), String> {
        // -- keeps an address that starts with a hyphen from being read as an option.
        let mut cmd = Tool::GIT.command(["clone", "--", url]);
        cmd.arg(dest_dir).env("GIT_ALLOW_PROTOCOL", git_protocols(url));
        match cmd.status() {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("failed to clone repository: {status}")),
            Err(e) => Err(format!("failed to clone repository: {e}")),
        }
    }
}

/// The only protocols git may use, whatever the user's git config says: the
/// same rule as check_git_address, enforced by git, so it also bounds
/// redirects. Plain http and git only for a pinned address.
fn git_protocols(addr: &str) -> &'static str {
    if unencrypted(addr) { "https:ssh:file:http:git" } else { "https:ssh:file" }
}

/// Downloads single files over HTTP by running curl.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpDownloader;

impl HttpDownloader {
    /// Downloads a file from source_url to dst_path. Nothing is written until
    /// the whole body has arrived and passed the checks, and a failed write is
    /// removed, so a partial download never survives. The caller stages
    /// dst_path somewhere temporary and validates before anything reaches the
    /// inventory.
    pub fn download_file(&self, source_url: &str, dst_path: &Path) -> Result<(), String> {
        let body = fetch(source_url)?;
        std::fs::write(dst_path, body).map_err(|e| {
            let _ = std::fs::remove_file(dst_path);
            format!("failed to write file: {e}")
        })
    }
}

/// What curl writes after the body: a newline and the final response's status.
const STATUS_TRAILER: &str = "\n%{response_code}";
/// Room for that trailer when reading curl's output.
const STATUS_TRAILER_MAX: u64 = 16;
/// curl's exit code for a body larger than --max-filesize.
const CURL_FILESIZE_EXCEEDED: i32 = 63;

/// curl, set to fetch source_url under summon's rules. Only http:// and
/// https:// addresses are fetched: curl also reads file://, ftp:// and more,
/// which would let an address reach past the web into this machine.
fn curl_command(source_url: &str) -> Result<Command, String> {
    // The protocols the download may use, redirects included (curl applies
    // --proto to every hop): one that started on HTTPS stays on HTTPS.
    let protocols = match scheme(source_url).as_deref() {
        Some("https") => "=https",
        Some("http") => "=http,https",
        _ => return Err(format!("{}: rako downloads only http:// and https:// addresses", quote(source_url))),
    };
    let max_size = PROFILE_MAX_SIZE.to_string();
    let mut cmd = Tool::CURL.command([
        // First, or curl reads ~/.curlrc, which could turn off certificate
        // checks or send the body elsewhere.
        "--disable",
        // {a,b} and [1-9] in the address are literal, not several downloads.
        "--globoff",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "10",
        "--proto",
        protocols,
        "--max-time",
        "30",
        // Refuses a declared length over the limit before the body comes;
        // fetch enforces the limit on what actually arrives.
        "--max-filesize",
        &max_size,
        "--user-agent",
        "rako-summon/1.0",
        "--write-out",
        STATUS_TRAILER,
        // --url, so an address starting with a hyphen is never an option.
        "--url",
        source_url,
    ]);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    Ok(cmd)
}

/// Fetches source_url's body: the final response must be 200 and the body at
/// most PROFILE_MAX_SIZE bytes.
fn fetch(source_url: &str) -> Result<Vec<u8>, String> {
    let too_large = || format!("file too large (>{PROFILE_MAX_SIZE} bytes). This is not a valid profile");
    let mut child = curl_command(source_url)?.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "curl is not installed or not in PATH".to_string(),
        _ => format!("failed to download: {e}"),
    })?;

    // Read the limit, one byte more to tell an oversized body from one that
    // just fits, and the trailer. A body that runs past that stops curl.
    let cap = PROFILE_MAX_SIZE + 1 + STATUS_TRAILER_MAX;
    let mut out = Vec::new();
    let read = match child.stdout.take() {
        Some(stdout) => stdout.take(cap).read_to_end(&mut out),
        None => Ok(0),
    };
    let capped = out.len() as u64 >= cap;
    if capped {
        let _ = child.kill();
    }
    let mut said = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut said);
    }
    let status = child.wait().map_err(|e| format!("failed to download: {e}"))?;

    if capped || status.code() == Some(CURL_FILESIZE_EXCEEDED) {
        return Err(too_large());
    }
    read.map_err(|e| format!("failed to download: {e}"))?;
    if !status.success() {
        let said = said.trim();
        return Err(format!("failed to download: {}", if said.is_empty() { status.to_string() } else { said.to_string() }));
    }

    // The trailer is the last thing curl writes, after the whole body, so the
    // last newline is always its own.
    let Some(split) = out.iter().rposition(|&b| b == b'\n') else {
        return Err("failed to download: curl reported no status".to_string());
    };
    let code = String::from_utf8_lossy(&out[split + 1..]).into_owned();
    out.truncate(split);
    if code != "200" {
        return Err(format!("server returned status {code}"));
    }
    if out.len() as u64 > PROFILE_MAX_SIZE {
        return Err(too_large());
    }
    Ok(out)
}

/// Extracts a filename from a URL: the last part of its path.
pub fn extract_filename_from_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let Some((_, path)) = rest.split_once('/') else {
        return String::new();
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    percent_decode(path.rsplit('/').next().unwrap_or_default())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::super::testdir::TestDir;
    use super::*;

    #[test]
    fn git_urls() {
        assert!(is_git_url("git@github.com:user/repo.git"));
        assert!(is_git_url("https://github.com/user/repo.git"));
        assert!(is_git_url("ssh://git@host/u/r") && is_git_url("git://host/u/r"));
        assert!(!is_git_url("https://example.com/a.profile.toml"));
        assert!(is_ssh_url("git@github.com:u/r.git") && is_ssh_url("ssh://h/r") && !is_ssh_url("https://h/r.git"));
    }

    #[test]
    fn unencrypted_addresses() {
        for (src, want) in [
            ("http://example.com/a.profile.toml", true),
            ("HTTP://example.com/r.git", true),
            ("git://example.com/r.git", true),
            ("https://example.com/r.git", false),
            ("ssh://git@example.com/r.git", false),
            ("git@example.com:u/r.git", false),
            ("/local/path", false),
        ] {
            assert_eq!(unencrypted(src), want, "{src}");
        }
        assert_eq!(git_protocols("http://h/r.git"), "https:ssh:file:http:git");
        assert_eq!(git_protocols("https://h/r.git"), "https:ssh:file");
    }

    #[test]
    fn check_git_address_refuses_helpers() {
        for ok in ["https://h/r.git", "ssh://git@h/r.git", "git@h:u/r.git", "/local/r.git", "file:///r.git", "http://h/r.git", "git://h/r.git"] {
            assert!(check_git_address(ok).is_ok(), "{ok}");
        }
        for bad in ["ext::sh -c 'touch /tmp/x'", "ftp://h/r.git", "fd::17/r.git", "hg::https://h/r.git"] {
            assert!(check_git_address(bad).unwrap_err().contains("rako clones only"), "{bad}");
        }
    }

    // ext:: stays refused by git itself, whatever the user's config allows.
    #[test]
    fn clone_refuses_ext() {
        if !Tool::GIT.found() {
            return;
        }
        let tmp = TestDir::new();
        let marker = tmp.join("ran");
        let url = format!("ext::sh -c 'touch {}'", marker.display());
        assert!(GitCloner.clone_repo(&url, &tmp.join("dest")).is_err());
        assert!(!marker.exists(), "the helper must not run");
    }

    #[test]
    fn clone_head_and_checkout() {
        if !Tool::GIT.found() {
            return;
        }
        let tmp = TestDir::new();
        let repo = tmp.mkdir("repo.git");
        let run = |args: &[&str]| {
            let ok = git(&repo, args)
                .envs([("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@example.invalid"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@example.invalid")])
                .output()
                .unwrap();
            assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
        };
        run(&["init", "-q"]);
        tmp.write("repo.git/a.profile.toml", "one");
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "one"]);
        let first = git_head(&repo).unwrap();
        tmp.write("repo.git/a.profile.toml", "two");
        run(&["commit", "-q", "-am", "two"]);

        let dest = tmp.join("clone");
        GitCloner.check_git_available().unwrap();
        GitCloner.clone_repo(&repo.to_string_lossy(), &dest).unwrap();
        assert_ne!(git_head(&dest).unwrap(), first);
        git_checkout(&dest, &first).unwrap();
        assert_eq!(git_head(&dest).unwrap(), first);
        assert_eq!(std::fs::read_to_string(dest.join("a.profile.toml")).unwrap(), "one");
        let err = git_checkout(&dest, "0000000000000000000000000000000000000000").unwrap_err();
        assert!(err.starts_with("pinned commit 0000"), "{err}");
    }

    /// Serves one response per connection on a local port and returns its address.
    fn serve(responses: Vec<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(&response);
            }
        });
        format!("http://{addr}")
    }

    fn ok_response(body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes(), body].concat()
    }

    fn redirect_to(location: &str) -> Vec<u8> {
        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
    }

    #[test]
    fn downloader_writes_the_destination() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let base = serve(vec![ok_response(b"x = 1\n")]);
        let dst = tmp.join("a.profile.toml");
        HttpDownloader.download_file(&format!("{base}/a.profile.toml"), &dst).unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "x = 1\n");
    }

    // On failure the destination must not survive.
    #[test]
    fn downloader_rejects_oversized_and_errors() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");

        let declared = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", PROFILE_MAX_SIZE + 1);
        let base = serve(vec![declared.into_bytes()]);
        assert!(HttpDownloader.download_file(&base, &dst).unwrap_err().starts_with("file too large ("));
        assert!(!dst.exists());

        // No length declared: the body itself runs past the limit.
        let mut undeclared = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        undeclared.extend(vec![b'x'; PROFILE_MAX_SIZE as usize + 10]);
        let base = serve(vec![undeclared]);
        assert!(HttpDownloader.download_file(&base, &dst).unwrap_err().starts_with("file too large (>"));
        assert!(!dst.exists());

        let base = serve(vec![b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()]);
        assert_eq!(HttpDownloader.download_file(&base, &dst).unwrap_err(), "server returned status 404");
        assert!(!dst.exists());
    }

    // curl's ~/.curlrc could turn off certificate checks; --disable only
    // works as the very first argument.
    #[test]
    fn curl_ignores_the_users_config() {
        let cmd = curl_command("https://example.com/a.profile.toml").unwrap();
        assert_eq!(cmd.get_program(), "curl");
        assert_eq!(cmd.get_args().next().unwrap(), "--disable");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args[args.len() - 2..], ["--url", "https://example.com/a.profile.toml"]);
    }

    // No TLS server here, so the HTTPS rule is checked on the command line:
    // a download that started on HTTPS may never fall back to HTTP.
    #[test]
    fn curl_keeps_https_on_https() {
        let proto = |url: &str| {
            let cmd = curl_command(url).unwrap();
            let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            let at = args.iter().position(|a| a == "--proto").unwrap();
            args[at + 1].clone()
        };
        assert_eq!(proto("https://example.com/a.toml"), "=https");
        assert_eq!(proto("HTTPS://example.com/a.toml"), "=https");
        assert_eq!(proto("http://example.com/a.toml"), "=http,https");
    }

    // curl reads file://, ftp:// and more; none of them may get through, nor
    // anything curl could take for an option.
    #[test]
    fn downloader_refuses_addresses_off_the_web() {
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");
        for bad in ["file:///etc/passwd", "FILE:///etc/passwd", "ftp://example.com/a.toml", "dict://example.com/", "a.profile.toml", "/etc/passwd", "-K/etc/passwd", ""] {
            let err = HttpDownloader.download_file(bad, &dst).unwrap_err();
            assert!(err.ends_with("rako downloads only http:// and https:// addresses"), "{bad}: {err}");
            assert!(!dst.exists(), "{bad}");
        }
    }

    #[test]
    fn downloader_follows_redirects_within_the_rules() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");
        let base = serve(vec![redirect_to("/moved.profile.toml"), ok_response(b"x = 1\n")]);
        HttpDownloader.download_file(&format!("{base}/a.profile.toml"), &dst).unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "x = 1\n");
        std::fs::remove_file(&dst).unwrap();

        // Ten redirects are followed; the eleventh is refused, though the
        // file is there behind it.
        let chain = |n: usize| [vec![redirect_to("/again"); n], vec![ok_response(b"x = 1\n")]].concat();
        HttpDownloader.download_file(&serve(chain(10)), &dst).unwrap();
        std::fs::remove_file(&dst).unwrap();
        let err = HttpDownloader.download_file(&serve(chain(11)), &dst).unwrap_err();
        assert!(err.starts_with("failed to download: ") && err.contains("redirects"), "{err}");
        assert!(!dst.exists());
    }

    // A server must not be able to send the download off the web: not to a
    // file on this machine, nor to another protocol (ftp:// is one curl
    // would follow by default).
    #[test]
    fn downloader_refuses_a_redirect_off_the_web() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let secret = tmp.join("secret");
        std::fs::write(&secret, "x = \"secret\"\n").unwrap();
        let dst = tmp.join("a.profile.toml");
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        for location in [format!("file://{}", secret.display()), format!("ftp://{}/a.profile.toml", other.local_addr().unwrap())] {
            let err = HttpDownloader.download_file(&serve(vec![redirect_to(&location)]), &dst).unwrap_err();
            assert!(err.starts_with("failed to download: ") && err.contains("not supported or disabled"), "{location}: {err}");
            assert!(!dst.exists(), "{location}");
        }
        other.set_nonblocking(true).unwrap();
        assert!(other.accept().is_err(), "curl must not have connected to the ftp:// address");
    }

    // A body with no end stops at the limit rather than filling memory until
    // the timeout.
    #[test]
    fn downloader_stops_an_endless_body() {
        if !Tool::CURL.found() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let chunk = [b'x'; 64 * 1024];
            while stream.write_all(&chunk).is_ok() {}
        });
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");
        let started = std::time::Instant::now();
        assert!(HttpDownloader.download_file(&base, &dst).unwrap_err().starts_with("file too large (>"));
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
        assert!(!dst.exists());
    }

    // Braces and brackets are part of the address, not a pattern that makes
    // curl fetch several files and join them.
    #[test]
    fn downloader_reads_the_address_literally() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");
        let base = serve(vec![ok_response(b"x = 1\n"), ok_response(b"y = 2\n")]);
        HttpDownloader.download_file(&format!("{base}/a[1-2]{{x,y}}.profile.toml"), &dst).unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "x = 1\n");
    }

    // The status follows the body, so a body that ends like a status line
    // must not be read as one.
    #[test]
    fn downloader_keeps_the_body_apart_from_the_status() {
        if !Tool::CURL.found() {
            return;
        }
        let tmp = TestDir::new();
        let dst = tmp.join("a.profile.toml");
        for body in [&b"x = 1\n404"[..], b"no newline at all", b"", b"\n"] {
            let base = serve(vec![ok_response(body)]);
            HttpDownloader.download_file(&base, &dst).unwrap();
            assert_eq!(std::fs::read(&dst).unwrap(), body);
        }
    }

    #[test]
    fn filename_from_url() {
        for (url, want) in [
            ("https://example.com/decks/git.profile.toml", "git.profile.toml"),
            ("https://example.com/decks/git.profile.toml?raw=1#top", "git.profile.toml"),
            ("https://example.com/decks/", "decks"),
            ("https://example.com/my%20deck.profile.toml", "my deck.profile.toml"),
            ("https://example.com/", ""),
            ("https://example.com", ""),
        ] {
            assert_eq!(extract_filename_from_url(url), want, "{url}");
        }
    }
}
