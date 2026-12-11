//! Windows platform layer: disk info, admin check, Explorer, Recycle Bin,
//! uninstallers from the registry. `linuxutil.rs` has the same functions for Linux.

pub use crate::fsutil::*;
use crate::i18n::Lang;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Drive selected at start-up when it exists.
pub const DEFAULT_ROOT: &str = "C:\\";
/// The app can restart itself with administrator rights (UAC).
pub const CAN_RELAUNCH_ADMIN: bool = true;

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

/// The UI language that matches Windows' display language, if we have it.
pub fn system_lang() -> Option<Lang> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    Lang::from_windows_langid(unsafe { GetUserDefaultUILanguage() })
}

/// Fonts with CJK glyphs, one group per script; the first file found in each
/// group is used (YaHei/SimSun for Chinese, Yu Gothic for Japanese, Malgun for Korean).
pub fn fallback_fonts() -> Vec<Vec<PathBuf>> {
    let dir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("Fonts");
    let groups: [&[&str]; 3] = [&["msyh.ttc", "msyh.ttf", "simsun.ttc", "simhei.ttf"], &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"], &["malgun.ttf", "gulim.ttc"]];
    groups.iter().map(|g| g.iter().map(|f| dir.join(f)).collect()).collect()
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

/// Empties the Recycle Bin of `drive` (`_folder` is the `$Recycle.Bin` folder itself).
pub fn empty_recycle_bin(drive: &str, _folder: &str) -> Result<(), String> {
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

// ---------------- Installed programs (registry) ----------------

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

pub fn run_uninstaller(command: &str) -> std::io::Result<()> {
    // /S makes cmd strip only the outer quotes, keeping quoted exe paths intact.
    Command::new("cmd")
        .raw_arg(format!("/S /C \"{command}\""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}

/// Runs a system cleanup command as administrator. Not used on Windows
/// (no Windows rule needs it), kept so both platforms share one interface.
pub fn run_privileged(_command: &str) -> Result<(), String> {
    Err("not supported on Windows".into())
}
