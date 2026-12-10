//! Update check: asks GitHub for the latest published release and compares
//! its tag with this build's version. Uses the `curl.exe` that ships with
//! Windows 10 (1803+) and 11, so the app needs no HTTP or TLS library.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

pub const REPO_URL: &str = "https://github.com/FayFuhrer/disk-space-optimizer";
const LATEST_API: &str = "https://api.github.com/repos/FayFuhrer/disk-space-optimizer/releases/latest";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How often the automatic check runs.
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Page of a release, e.g. for the tag `v0.5.0`.
pub fn release_url(tag: &str) -> String {
    format!("{REPO_URL}/releases/tag/{tag}")
}

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The tag of the latest published release (e.g. `v0.5.0`).
pub fn fetch_latest_tag() -> Result<String, String> {
    let windir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let curl = windir.join("System32").join("curl.exe");
    let out = Command::new(&curl)
        .args(["-sSfL", "--max-time", "20"])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-H", concat!("User-Agent: disk-space-optimizer/", env!("CARGO_PKG_VERSION"))])
        .arg(LATEST_API)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("curl exited with {}", out.status) } else { err });
    }
    json_string(&String::from_utf8_lossy(&out.stdout), "tag_name").ok_or_else(|| "no tag_name in the GitHub reply".into())
}

/// Value of a top-level string field in a JSON object. Tags and URLs never
/// contain escapes, so a full JSON parser isn't needed.
pub fn json_string(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// `1.2.3` from `v1.2.3`; missing or non-numeric parts count as 0.
fn parts(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next().unwrap_or("");
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Whether `tag` is a newer version than `current`.
pub fn is_newer(tag: &str, current: &str) -> bool {
    let (mut a, mut b) = (parts(tag), parts(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}
