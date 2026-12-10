//! Small Windows helpers: disk info, admin check, Explorer, uninstallers, cleaning.

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *const u8, disp: u32, flags: u32, template: isize) -> isize;
    fn GetFileInformationByHandle(h: isize, info: *mut FileInfo) -> i32;
    fn CloseHandle(h: isize) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attributes: u32,
    times: [u32; 6],
    volume_serial: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

/// Number of hard links to a file, or None if it can't be opened.
pub fn link_count(path: &Path) -> Option<u32> {
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const SHARE_ALL: u32 = 0x7;
    const OPEN_EXISTING: u32 = 3;
    const BACKUP_SEMANTICS_AND_OPEN_REPARSE: u32 = 0x0200_0000 | 0x0020_0000;
    let mut s = path.display().to_string();
    if s.len() > 240 && !s.starts_with(r"\\") {
        s = format!(r"\\?\{s}");
    }
    let w = wide(&s);
    unsafe {
        let h = CreateFileW(w.as_ptr(), FILE_READ_ATTRIBUTES, SHARE_ALL, std::ptr::null(), OPEN_EXISTING, BACKUP_SEMANTICS_AND_OPEN_REPARSE, 0);
        if h == -1 {
            return None;
        }
        let mut info = FileInfo::default();
        let ok = GetFileInformationByHandle(h, &mut info);
        CloseHandle(h);
        (ok != 0).then_some(info.links)
    }
}

#[link(name = "shell32")]
extern "system" {
    fn IsUserAnAdmin() -> i32;
    fn SHEmptyRecycleBinW(hwnd: isize, root: *const u16, flags: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// (total, free) bytes.
pub fn disk_space(root: &str) -> Option<(u64, u64)> {
    let w = wide(root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0 && total > 0).then_some((total, free))
}

/// Fixed and removable drives, e.g. ["C:\\", "D:\\"].
pub fn list_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|d| {
            let t = unsafe { GetDriveTypeW(wide(d).as_ptr()) };
            t == 2 || t == 3 // removable, fixed
        })
        .collect()
}

/// True if Windows' display language is Simplified Chinese (zh-CN or zh-SG).
/// The Windows display language as a LANGID (e.g. 0x0804 Simplified Chinese).
pub fn system_ui_langid() -> u16 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    unsafe { GetUserDefaultUILanguage() }
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

pub fn open_in_explorer(path: &str, select: bool) {
    let _ = if select {
        Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn()
    } else {
        Command::new("explorer").arg(path).spawn()
    };
}

/// Opens a URL or protocol link (e.g. `steam://...`) with its registered handler.
pub fn open_url(url: &str) {
    let _ = Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(url).spawn();
}

/// The Steam app id of a game folder like `...\steamapps\common\Portal 2`,
/// read from the library's `appmanifest_<id>.acf` whose `installdir` matches.
pub fn steam_app_id(path: &str) -> Option<u32> {
    // ASCII lowercase keeps byte offsets identical to `path`.
    let lower = path.to_ascii_lowercase();
    let at = lower.find("\\steamapps\\common\\")?;
    let library = Path::new(&path[..at + "\\steamapps".len()]);
    let install_dir = path[at + "\\steamapps\\common\\".len()..].split('\\').next()?;
    if install_dir.is_empty() {
        return None;
    }
    for entry in std::fs::read_dir(library).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Some(id) = name.strip_prefix("appmanifest_").and_then(|n| n.strip_suffix(".acf")).and_then(|n| n.parse().ok()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        let matches = text.lines().any(|l| {
            let parts: Vec<&str> = l.split('"').collect();
            // A line looks like: \t"installdir"\t\t"Portal 2"
            parts.len() >= 4 && parts[1].eq_ignore_ascii_case("installdir") && parts[3].eq_ignore_ascii_case(install_dir)
        });
        if matches {
            return Some(id);
        }
    }
    None
}

pub fn open_installed_apps() {
    let _ = Command::new("explorer").arg("ms-settings:appsfeatures").spawn();
}

pub fn open_disk_cleanup(drive: &str) {
    let letter = drive.trim_end_matches(['\\', ':']);
    let _ = Command::new("cleanmgr").args(["/d", letter]).spawn();
}

/// Starts a new elevated copy of this program. Returns false if the user declined UAC.
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = exe.display().to_string().replace('\'', "''");
    Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("Start-Process -FilePath '{exe}' -Verb RunAs")])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn empty_recycle_bin(drive: &str) -> Result<(), String> {
    let w = wide(drive);
    // SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND (we confirm in our own UI)
    let hr = unsafe { SHEmptyRecycleBinW(0, w.as_ptr(), 0x7) };
    // E_UNEXPECTED is returned when the bin is already empty.
    if hr >= 0 || hr as u32 == 0x8000_FFFF {
        Ok(())
    } else {
        Err(format!("Windows returned error 0x{:08X}", hr as u32))
    }
}

#[derive(Default)]
pub struct CleanReport {
    pub removed: u64,
    pub failed: u64,
    pub first_error: Option<String>,
}

impl CleanReport {
    fn fail(&mut self, msg: String) {
        self.failed += 1;
        self.first_error.get_or_insert(msg);
    }
}

/// Deletes everything inside `dir` (the folder itself stays). Locked files are skipped.
pub fn clean_contents(dir: &Path, permanent: bool) -> CleanReport {
    let mut rep = CleanReport::default();
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            rep.fail(format!("{}: {e}", dir.display()));
            return rep;
        }
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if permanent {
            if ft.is_symlink() {
                remove_link(&p, &mut rep);
            } else if ft.is_dir() {
                remove_tree(&p, &mut rep);
            } else {
                remove_file(&p, &mut rep);
            }
        } else {
            match trash::delete(&p) {
                Ok(()) => rep.removed += 1,
                Err(err) => rep.fail(format!("{}: {err}", p.display())),
            }
        }
    }
    rep
}

pub fn delete_file(path: &Path, permanent: bool) -> Result<(), String> {
    if permanent {
        let mut rep = CleanReport::default();
        remove_file(path, &mut rep);
        rep.first_error.map_or(Ok(()), Err)
    } else {
        trash::delete(path).map_err(|e| e.to_string())
    }
}

fn remove_link(p: &Path, rep: &mut CleanReport) {
    match fs::remove_dir(p).or_else(|_| fs::remove_file(p)) {
        Ok(()) => rep.removed += 1,
        Err(e) => rep.fail(format!("{}: {e}", p.display())),
    }
}

fn remove_tree(dir: &Path, rep: &mut CleanReport) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                remove_link(&p, rep);
            } else if ft.is_dir() {
                remove_tree(&p, rep);
            } else {
                remove_file(&p, rep);
            }
        }
    }
    // Fails harmlessly if a locked file kept the folder non-empty.
    let _ = fs::remove_dir(dir);
}

fn remove_file(p: &Path, rep: &mut CleanReport) {
    let err = match fs::remove_file(p) {
        Ok(()) => {
            rep.removed += 1;
            return;
        }
        Err(e) => e,
    };
    // Read-only files can't be deleted until the flag is cleared.
    if let Ok(md) = fs::metadata(p) {
        let mut perm = md.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            if fs::set_permissions(p, perm).is_ok() && fs::remove_file(p).is_ok() {
                rep.removed += 1;
                return;
            }
        }
    }
    rep.fail(format!("{}: {err}", p.display()));
}

// ---------------- Installed programs (registry) ----------------

pub struct UninstallEntry {
    pub name: String,
    /// Normalised lowercase install folder, may be empty.
    pub location: String,
    pub command: String,
}

pub fn read_uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const KEY32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

    let mut out = Vec::new();
    for (hive, sub) in [(HKEY_LOCAL_MACHINE, KEY), (HKEY_LOCAL_MACHINE, KEY32), (HKEY_CURRENT_USER, KEY)] {
        let Ok(key) = RegKey::predef(hive).open_subkey(sub) else { continue };
        for name in key.enum_keys().flatten() {
            let Ok(k) = key.open_subkey(&name) else { continue };
            let Ok(display) = k.get_value::<String, _>("DisplayName") else { continue };
            let Ok(command) = k.get_value::<String, _>("UninstallString") else { continue };
            if k.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            let location = k
                .get_value::<String, _>("InstallLocation")
                .unwrap_or_default()
                .trim()
                .trim_matches('"')
                .trim_end_matches('\\')
                .to_lowercase();
            out.push(UninstallEntry { name: display, location, command });
        }
    }
    out
}

/// Find the registered program installed in `path`.
pub fn match_uninstall(entries: &[UninstallEntry], path: &str) -> Option<usize> {
    let p = path.to_lowercase();
    if let Some(i) = entries.iter().position(|e| !e.location.is_empty() && e.location == p) {
        return Some(i);
    }
    let unique = |mut it: Box<dyn Iterator<Item = usize> + '_>| {
        let first = it.next()?;
        it.next().is_none().then_some(first)
    };
    let prefix = format!("{p}\\");
    if let Some(i) = unique(Box::new(
        entries.iter().enumerate().filter(|(_, e)| e.location.starts_with(&prefix)).map(|(i, _)| i),
    )) {
        return Some(i);
    }
    let name = p.rsplit('\\').next().unwrap_or("");
    if name.len() < 4 {
        return None;
    }
    if let Some(i) = entries.iter().position(|e| e.name.to_lowercase() == name) {
        return Some(i);
    }
    unique(Box::new(
        entries.iter().enumerate().filter(|(_, e)| e.name.to_lowercase().starts_with(name)).map(|(i, _)| i),
    ))
}

pub fn run_uninstaller(command: &str) -> std::io::Result<()> {
    // /S makes cmd strip only the outer quotes, keeping quoted exe paths intact.
    Command::new("cmd")
        .raw_arg(format!("/S /C \"{command}\""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}
