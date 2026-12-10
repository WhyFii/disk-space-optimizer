//! Tests for the parts that delete things or run programs. Everything happens
//! in throwaway folders under %TEMP%.

use crate::scanner::{self, Progress};
use crate::winutil::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
    let (mut root, _) = scanner::scan(&d, "root".into(), &Progress::default());
    assert_eq!(root.size, 5220);

    let idx = scanner::find_path(&root, &["cache".to_string()]).unwrap();
    clean_contents(&d.join("cache"), true);
    let (new, _) = scanner::scan(&d.join("cache"), "cache".into(), &Progress::default());
    let freed = scanner::node_at(&root, &idx).size - new.size;
    scanner::shrink_along(&mut root, &idx[..idx.len() - 1], freed);
    *scanner::node_at_mut(&mut root, &idx) = new;

    assert_eq!(freed, 5120);
    assert_eq!(root.size, 100);
    fs::remove_dir_all(&d).ok();
}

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
