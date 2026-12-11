//! Tests for the parts that delete things or run programs. Everything happens
//! in throwaway folders under %TEMP% (Windows) or /tmp (Linux). Tests that
//! rely on one system's features are marked `#[cfg(windows)]` / `#[cfg(unix)]`.

use crate::scanner::{self, Progress};
use crate::platform::*;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
#[cfg(windows)]
use std::time::Duration;

fn sandbox(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dso-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, bytes: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![7u8; bytes]).unwrap();
}

/// Bytes the scanner counts for a file: its length on Windows, its allocated
/// blocks on Linux.
fn counted(p: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(p).unwrap().blocks() * 512
    }
    #[cfg(windows)]
    {
        fs::metadata(p).unwrap().len()
    }
}

#[test]
fn permanent_clean_empties_folder_but_keeps_it() {
    let d = sandbox("perm");
    let junk = d.join("cache");
    write(&junk.join("a.tmp"), 1000);
    write(&junk.join("sub").join("deep").join("b.tmp"), 2000);
    let ro = junk.join("readonly.tmp");
    write(&ro, 10);
    let mut perm = fs::metadata(&ro).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&ro, perm).unwrap();

    let rep = clean_contents(&junk, true);
    assert_eq!(rep.failed, 0, "{:?}", rep.first_error);
    assert!(junk.exists(), "the folder itself must be kept");
    assert_eq!(fs::read_dir(&junk).unwrap().count(), 0, "read-only and nested files must be gone too");
    fs::remove_dir_all(&d).ok();
}

#[cfg(windows)]
#[test]
fn locked_files_are_skipped_and_the_rest_still_deleted() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = sandbox("locked");
    let junk = d.join("cache");
    write(&junk.join("free.tmp"), 100);
    write(&junk.join("locked.tmp"), 100);
    let lock = fs::OpenOptions::new().read(true).share_mode(0).open(junk.join("locked.tmp")).unwrap();

    let rep = clean_contents(&junk, true);
    assert_eq!(rep.failed, 1);
    assert!(rep.first_error.is_some());
    assert!(!junk.join("free.tmp").exists());
    assert!(junk.join("locked.tmp").exists());
    drop(lock);
    fs::remove_dir_all(&d).ok();
}

#[cfg(windows)]
#[test]
fn cleaning_never_follows_a_junction() {
    let d = sandbox("junction");
    let precious = d.join("precious");
    write(&precious.join("keep.txt"), 50);
    let junk = d.join("cache");
    fs::create_dir_all(&junk).unwrap();
    let link = junk.join("link-to-precious");
    let ok = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&precious).output().unwrap().status.success();
    assert!(ok, "mklink /J failed");

    // The scanner must not count the junction target either.
    let (node, _) = scanner::scan(&junk, "cache".into(), &Progress::default());
    assert_eq!(node.size, 0);

    let rep = clean_contents(&junk, true);
    assert_eq!(rep.failed, 0, "{:?}", rep.first_error);
    assert!(!link.exists(), "the junction itself should be removed");
    assert!(precious.join("keep.txt").exists(), "files behind the junction must survive");
    fs::remove_dir_all(&d).ok();
}

#[test]
fn delete_single_file_permanently() {
    let d = sandbox("file");
    let f = d.join("big.iso");
    write(&f, 1234);
    delete_file(&f, true).unwrap();
    assert!(!f.exists());
    assert!(delete_file(&f, true).is_err(), "deleting a missing file reports an error");
    fs::remove_dir_all(&d).ok();
}

/// Sends two tiny files to the real Recycle Bin, so it's opt-in:
/// cargo test --release -- --ignored recycle
#[test]
#[ignore]
fn recycle_bin_mode() {
    let d = sandbox("trash");
    let junk = d.join("cache");
    write(&junk.join("dso-test-file.tmp"), 10);
    let rep = clean_contents(&junk, false);
    assert_eq!((rep.removed, rep.failed), (1, 0), "{:?}", rep.first_error);
    assert!(!junk.join("dso-test-file.tmp").exists());

    let f = d.join("dso-test-single.tmp");
    write(&f, 10);
    delete_file(&f, false).unwrap();
    assert!(!f.exists());
    fs::remove_dir_all(&d).ok();
}

#[test]
fn rescan_after_clean_gives_exact_freed_bytes() {
    let d = sandbox("freed");
    write(&d.join("cache").join("a"), 4096);
    write(&d.join("cache").join("b").join("c"), 1024);
    write(&d.join("keep").join("x"), 100);
    let junk = counted(&d.join("cache").join("a")) + counted(&d.join("cache").join("b").join("c"));
    let kept = counted(&d.join("keep").join("x"));
    let (mut root, _) = scanner::scan(&d, "root".into(), &Progress::default());
    assert_eq!(root.size, junk + kept);

    let idx = scanner::find_path(&root, &["cache".to_string()]).unwrap();
    clean_contents(&d.join("cache"), true);
    let (new, _) = scanner::scan(&d.join("cache"), "cache".into(), &Progress::default());
    let freed = scanner::node_at(&root, &idx).size - new.size;
    scanner::shrink_along(&mut root, &idx[..idx.len() - 1], freed);
    *scanner::node_at_mut(&mut root, &idx) = new;

    assert_eq!(freed, junk);
    assert_eq!(root.size, kept);
    fs::remove_dir_all(&d).ok();
}

#[cfg(windows)]
#[test]
fn winsxs_hard_links_are_counted_once() {
    let d = sandbox("winsxs");
    let real = d.join("Windows").join("System32").join("lib.dll");
    write(&real, 1000);
    let pkg = d.join("Windows").join("WinSxS").join("amd64_pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::hard_link(&real, pkg.join("lib.dll")).unwrap();
    write(&pkg.join("only-here.dll"), 500);
    assert_eq!(link_count(&real), Some(2));
    assert_eq!(link_count(&pkg.join("only-here.dll")), Some(1));

    let p = Progress::for_root(&d);
    let (root, _) = scanner::scan(&d, "root".into(), &p);
    assert_eq!(root.size, 1500, "hard-linked copy in WinSxS must not be counted twice");
    assert_eq!(p.shared.load(std::sync::atomic::Ordering::Relaxed), 1000);
    fs::remove_dir_all(&d).ok();
}

#[cfg(windows)]
#[test]
fn uninstaller_command_keeps_quoted_paths_with_spaces() {
    let d = sandbox("uninst");
    let dir = d.join("My Program Dir");
    fs::create_dir_all(&dir).unwrap();
    let marker = d.join("marker.txt");
    fs::write(dir.join("unins000.bat"), format!("@echo %1 %2> \"{}\"\r\n", marker.display())).unwrap();
    let cmd = format!("\"{}\" /SILENT /X", dir.join("unins000.bat").display());

    run_uninstaller(&cmd).unwrap();
    for _ in 0..50 {
        if marker.exists() && fs::metadata(&marker).map(|m| m.len() > 0).unwrap_or(false) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let out = fs::read_to_string(&marker).expect("uninstaller never ran");
    assert_eq!(out.trim(), "/SILENT /X");
    fs::remove_dir_all(&d).ok();
}

#[cfg(windows)]
#[test]
fn uninstall_matching_picks_the_right_program() {
    let entry = |name: &str, loc: &str| UninstallEntry { name: name.into(), location: loc.to_lowercase(), command: "x".into() };
    let e = vec![
        entry("Steam", r"C:\Program Files (x86)\Steam"),
        entry("Portal 2", r"C:\Program Files (x86)\Steam\steamapps\common\Portal 2"),
        entry("Discord", ""),
        entry("Epic Game A", r"C:\Program Files\Epic Games\A"),
        entry("Epic Game B", r"C:\Program Files\Epic Games\B"),
    ];
    assert_eq!(match_uninstall(&e, r"C:\Program Files (x86)\Steam\steamapps\common\Portal 2"), Some(1));
    // A game without its own entry must NOT offer to uninstall Steam itself.
    assert_eq!(match_uninstall(&e, r"C:\Program Files (x86)\Steam\steamapps\common\Other Game"), None);
    assert_eq!(match_uninstall(&e, r"C:\Program Files (x86)\Steam"), Some(0));
    assert_eq!(match_uninstall(&e, r"C:\Users\x\AppData\Local\Discord"), Some(2));
    // A folder holding several programs is ambiguous: offer nothing.
    assert_eq!(match_uninstall(&e, r"C:\Program Files\Epic Games"), None);
}

// ---------------------------------------------------------------- Linux

#[cfg(unix)]
#[test]
fn cleaning_never_follows_a_symlink() {
    let d = sandbox("symlink");
    let precious = d.join("precious");
    write(&precious.join("keep.txt"), 50);
    let junk = d.join("cache");
    fs::create_dir_all(&junk).unwrap();
    std::os::unix::fs::symlink(&precious, junk.join("link-to-precious")).unwrap();

    let (node, _) = scanner::scan(&junk, "cache".into(), &Progress::default());
    assert_eq!(node.size, 0, "the scanner must not count the symlink target");

    let rep = clean_contents(&junk, true);
    assert_eq!(rep.failed, 0, "{:?}", rep.first_error);
    assert!(fs::symlink_metadata(junk.join("link-to-precious")).is_err(), "the link itself should be removed");
    assert!(precious.join("keep.txt").exists(), "files behind the link must survive");
    fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn hard_links_are_counted_once() {
    let d = sandbox("hardlink");
    let real = d.join("repo").join("object");
    write(&real, 10_000);
    fs::create_dir_all(d.join("app")).unwrap();
    fs::hard_link(&real, d.join("app").join("lib.so")).unwrap();
    write(&d.join("app").join("only-here"), 3000);

    let p = Progress::default();
    let (root, _) = scanner::scan(&d, "root".into(), &p);
    let once = counted(&real) + counted(&d.join("app").join("only-here"));
    assert_eq!(root.size, once, "a hard-linked file must be counted once");
    assert_eq!(p.shared.load(std::sync::atomic::Ordering::Relaxed), counted(&real));
    fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn emptying_the_trash_clears_files_and_info() {
    let d = sandbox("trash-folder");
    let trash = d.join("Trash");
    write(&trash.join("files").join("old.iso"), 100);
    write(&trash.join("files").join("dir").join("x"), 100);
    write(&trash.join("info").join("old.iso.trashinfo"), 10);
    write(&trash.join("directorysizes"), 10);

    empty_recycle_bin("/", trash.to_str().unwrap()).unwrap();
    assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
    assert!(!trash.join("directorysizes").exists());
    fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn mounted_drives_are_real_disks_only() {
    let mounts = "\
/dev/nvme0n1p3 / ext4 rw,relatime 0 0
proc /proc proc rw 0 0
/dev/nvme0n1p1 /boot/efi vfat rw 0 0
/dev/nvme0n1p4 /home ext4 rw 0 0
/dev/loop3 /snap/core22/1380 squashfs ro 0 0
tmpfs /run tmpfs rw 0 0
/dev/sda1 /media/bob/My\\040Drive exfat rw 0 0
/dev/nvme0n1p3 / ext4 rw 0 0
";
    assert_eq!(crate::platform::mount_points(mounts), vec!["/", "/home", "/media/bob/My Drive"]);
}

#[cfg(unix)]
#[test]
fn file_manager_uri_is_escaped() {
    assert_eq!(crate::platform::file_uri("/home/bob/My Files/a,b.txt"), "file:///home/bob/My%20Files/a%2Cb.txt");
}

#[cfg(unix)]
#[test]
fn uninstall_matching_finds_flatpak_apps_by_folder() {
    let entry = |name: &str, loc: &str| UninstallEntry { name: name.into(), location: loc.to_lowercase(), command: "x".into() };
    let e = vec![
        entry("GIMP", "/var/lib/flatpak/app/org.gimp.GIMP"),
        entry("GIMP", "/home/bob/.var/app/org.gimp.GIMP"),
        entry("Steam", "/home/bob/.local/share/Steam"),
    ];
    assert_eq!(match_uninstall(&e, "/var/lib/flatpak/app/org.gimp.GIMP"), Some(0));
    assert_eq!(match_uninstall(&e, "/home/bob/.var/app/org.gimp.GIMP"), Some(1));
    assert_eq!(match_uninstall(&e, "/home/bob/.local/share/Steam/steamapps/common/Other Game"), None);
}

#[test]
fn steam_app_id_is_read_from_the_library_manifest() {
    let d = sandbox("steam");
    let apps = d.join("steamapps");
    write(&apps.join("common").join("Portal 2").join("portal2.exe"), 10);
    write(&apps.join("common").join("Other Game").join("x.exe"), 10);
    fs::write(apps.join("appmanifest_620.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n\t\"installdir\"\t\t\"Portal 2\"\n}\n").unwrap();
    fs::write(apps.join("appmanifest_10.acf"), "\"AppState\"\n{\n\t\"installdir\"\t\t\"Counter-Strike\"\n}\n").unwrap();
    let game = apps.join("common").join("Portal 2");
    assert_eq!(steam_app_id(game.to_str().unwrap()), Some(620));
    assert_eq!(steam_app_id(game.join("bin").to_str().unwrap()), Some(620));
    assert_eq!(steam_app_id(apps.join("common").join("Other Game").to_str().unwrap()), None);
    assert_eq!(steam_app_id(d.to_str().unwrap()), None);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn update_check_compares_versions_numerically() {
    use crate::update::is_newer;
    assert!(is_newer("v0.5.0", "0.4.0"));
    assert!(is_newer("v0.10.0", "0.9.3"));
    assert!(is_newer("1.0", "0.99.99"));
    assert!(is_newer("v0.4.1", "0.4"));
    assert!(!is_newer("v0.4.0", "0.4.0"));
    assert!(!is_newer("v0.4", "0.4.0"));
    assert!(!is_newer("v0.3.9", "0.4.0"));
    assert!(!is_newer("", "0.4.0"));
}

#[test]
fn update_check_reads_the_release_tag() {
    use crate::update::json_string;
    let reply = r#"{"url":"https://api.github.com/x","html_url":"https://github.com/a/b/releases/tag/v0.5.0","id":1,"tag_name" : "v0.5.0","name":"Disk Space Optimizer v0.5.0"}"#;
    assert_eq!(json_string(reply, "tag_name").as_deref(), Some("v0.5.0"));
    assert_eq!(json_string(reply, "missing"), None);
    assert_eq!(json_string(r#"{"message":"Not Found"}"#, "tag_name"), None);
}

/// Hits the real GitHub API: `cargo test -- --ignored update_check_live`.
#[test]
#[ignore]
fn update_check_live() {
    let tag = crate::update::fetch_latest_tag().expect("GitHub check failed");
    println!("latest release: {tag}");
    assert!(tag.starts_with('v'));
}
