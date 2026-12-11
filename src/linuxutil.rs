//! Linux platform layer: disk info, mounted drives, file manager, Trash,
//! Flatpak/Snap uninstallers and `pkexec` for system cleanups. Same
//! interface as `winutil.rs`.

pub use crate::fsutil::*;
use crate::i18n::Lang;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Scanned at start-up: the root file system.
pub const DEFAULT_ROOT: &str = "/";
/// A GUI app should not re-run itself as root on Linux; system folders that
/// need root are cleaned with `pkexec` commands instead (see `run_privileged`).
pub const CAN_RELAUNCH_ADMIN: bool = false;

/// (total, available) bytes of the file system holding `root`.
pub fn disk_space(root: &str) -> Option<(u64, u64)> {
    let c = CString::new(root).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frag = st.f_frsize as u64;
    let total = st.f_blocks as u64 * frag;
    (total > 0).then_some((total, st.f_bavail as u64 * frag))
}

/// Mount points of real disks: "/" first, then e.g. "/home", "/media/me/USB".
pub fn list_drives() -> Vec<String> {
    let text = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mut out = mount_points(&text);
    if out.is_empty() {
        out.push("/".into());
    }
    out
}

/// Parses `/proc/self/mounts`: block-device mounts only, without boot/EFI
/// partitions and read-only images (snaps, ISOs).
pub fn mount_points(mounts: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(src), Some(target), Some(fstype)) = (f.next(), f.next(), f.next()) else { continue };
        let target = unescape_mount(target);
        let skip_type = matches!(fstype, "squashfs" | "iso9660" | "udf" | "erofs" | "overlay");
        let skip_target = target == "/boot" || target.starts_with("/boot/") || target == "/efi" || target.starts_with("/snap/") || target.starts_with("/var/snap/");
        if !src.starts_with("/dev/") || skip_type || skip_target || out.contains(&target) {
            continue;
        }
        out.push(target);
    }
    out.sort_by_key(|t| (t != "/", t.clone()));
    out
}

/// `/proc/mounts` writes spaces and tabs as octal escapes (`\040`).
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The UI language from the locale (LANGUAGE, LC_ALL, LC_MESSAGES, LANG).
pub fn system_lang() -> Option<Lang> {
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(v) = std::env::var(var) else { continue };
        let first = v.split(':').next().unwrap_or("").trim();
        if first.is_empty() || first == "C" || first == "POSIX" {
            continue;
        }
        return Lang::from_locale(first);
    }
    None
}

/// Fonts with CJK glyphs (Noto CJK ships with Pop!_OS and Ubuntu).
pub fn fallback_fonts() -> Vec<Vec<PathBuf>> {
    let files = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    vec![files.iter().map(PathBuf::from).collect()]
}

pub fn is_admin() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// Starts a program without waiting for it, and reaps it in the background
/// so it doesn't linger as a zombie process.
fn spawn_detached(cmd: &mut Command) -> std::io::Result<()> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opens a folder in the file manager. With `select`, opens the parent folder
/// with the file highlighted (via the FileManager1 D-Bus interface that
/// Files/Nautilus, COSMIC Files, Dolphin and Nemo implement).
pub fn open_in_explorer(path: &str, select: bool) {
    let path = path.to_string();
    std::thread::spawn(move || {
        if select {
            let shown = Command::new("dbus-send")
                .args(["--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
                .arg(format!("array:string:{}", file_uri(&path)))
                .arg("string:")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !shown {
                let parent = Path::new(&path).parent().map_or("/".into(), |p| p.display().to_string());
                let _ = Command::new("xdg-open").arg(parent).status();
            }
        } else {
            let _ = Command::new("xdg-open").arg(&path).status();
        }
    });
}

/// `file://` URI with everything but unreserved characters percent-encoded
/// (commas too, since dbus-send splits arrays on them).
pub fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Opens a URL or protocol link (e.g. `steam://...`) with its registered handler.
pub fn open_url(url: &str) {
    let _ = spawn_detached(Command::new("xdg-open").arg(url));
}

/// Opens the software store (COSMIC Store, Pop!_Shop, GNOME Software or Discover).
pub fn open_installed_apps() {
    for app in ["cosmic-store", "io.elementary.appcenter", "gnome-software", "plasma-discover"] {
        if spawn_detached(&mut Command::new(app)).is_ok() {
            return;
        }
    }
}

/// Windows-only (no Linux rule uses Disk Cleanup).
pub fn open_disk_cleanup(_drive: &str) {}

pub fn relaunch_as_admin() -> bool {
    false
}

/// Empties a freedesktop Trash folder (e.g. `~/.local/share/Trash`).
pub fn empty_recycle_bin(_drive: &str, folder: &str) -> Result<(), String> {
    let dir = Path::new(folder);
    let mut first_error = None;
    for sub in ["files", "info", "expunged"] {
        let d = dir.join(sub);
        if d.is_dir() {
            first_error = first_error.or(clean_contents(&d, true).first_error);
        }
    }
    let _ = fs::remove_file(dir.join("directorysizes"));
    first_error.map_or(Ok(()), Err)
}

/// Flatpak apps and snaps, with the folders they live in.
pub fn read_uninstall_entries() -> Vec<UninstallEntry> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = Vec::new();
    let run = |args: &[&str]| -> String {
        Command::new(args[0]).args(&args[1..]).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    for line in run(&["flatpak", "list", "--app", "--columns=application,name,installation"]).lines() {
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        let &[id, name, inst] = cols.as_slice() else { continue };
        if !safe_id(id) {
            continue;
        }
        let (scope, app_dir) = if inst == "user" {
            ("--user", format!("{home}/.local/share/flatpak/app/{id}"))
        } else {
            ("--system", format!("/var/lib/flatpak/app/{id}"))
        };
        let command = format!("flatpak uninstall -y --noninteractive {scope} {id}");
        let name = if name.is_empty() { id } else { name };
        // Its install folder and its data folder in ~/.var/app both uninstall it.
        for loc in [app_dir, format!("{home}/.var/app/{id}")] {
            out.push(UninstallEntry { name: name.to_string(), location: loc.to_lowercase(), command: command.clone() });
        }
    }
    for line in run(&["snap", "list"]).lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(&name) = cols.first() else { continue };
        let notes = cols.last().copied().unwrap_or("");
        if !safe_id(name) || ["base", "core", "snapd"].iter().any(|n| notes.contains(n)) {
            continue;
        }
        out.push(UninstallEntry {
            name: name.to_string(),
            location: format!("{home}/snap/{name}").to_lowercase(),
            command: format!("pkexec snap remove {name}"),
        });
    }
    out
}

/// Package ids are pasted into a shell command, so only allow plain names.
fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn run_uninstaller(command: &str) -> std::io::Result<()> {
    spawn_detached(Command::new("sh").arg("-c").arg(command))
}

/// Runs a cleanup command as root via `pkexec` (shows the system password
/// prompt) and waits for it.
pub fn run_privileged(command: &str) -> Result<(), String> {
    let status = Command::new("pkexec").args(["sh", "-c", command]).stdin(Stdio::null()).status().map_err(|e| format!("pkexec: {e}"))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("authentication was cancelled".into()),
        Some(127) => Err("not authorized (or pkexec is missing)".into()),
        Some(c) => Err(format!("'{command}' failed with exit code {c}")),
        None => Err(format!("'{command}' was stopped")),
    }
}
