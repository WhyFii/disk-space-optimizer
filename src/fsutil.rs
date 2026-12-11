//! Platform-neutral file helpers: cleaning folders, deleting files, Steam
//! game lookup and matching folders to installed programs. Both platform
//! modules (`winutil`, `linuxutil`) re-export these.

use crate::analysis::SEP;
use std::fs;
use std::path::Path;

#[derive(Default)]
pub struct CleanReport {
    pub removed: u64,
    pub failed: u64,
    pub first_error: Option<String>,
}

impl CleanReport {
    pub fn fail(&mut self, msg: String) {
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

/// Removes a symlink or junction without touching what it points to.
fn remove_link(p: &Path, rep: &mut CleanReport) {
    match fs::remove_file(p).or_else(|_| fs::remove_dir(p)) {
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
    // Windows: read-only files can't be deleted until the flag is cleared.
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

/// The Steam app id of a game folder like `...\steamapps\common\Portal 2`,
/// read from the library's `appmanifest_<id>.acf` whose `installdir` matches.
pub fn steam_app_id(path: &str) -> Option<u32> {
    let common = format!("{SEP}steamapps{SEP}common{SEP}");
    // ASCII lowercase keeps byte offsets identical to `path`.
    let lower = path.to_ascii_lowercase();
    let at = lower.find(&common)?;
    let library = Path::new(&path[..at + 1 + "steamapps".len()]);
    let install_dir = path[at + common.len()..].split(SEP).next()?;
    if install_dir.is_empty() {
        return None;
    }
    for entry in fs::read_dir(library).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Some(id) = name.strip_prefix("appmanifest_").and_then(|n| n.strip_suffix(".acf")).and_then(|n| n.parse().ok()) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(entry.path()) else { continue };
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

/// An installed program that can be removed with its own uninstaller.
pub struct UninstallEntry {
    pub name: String,
    /// Normalised lowercase install folder, may be empty.
    pub location: String,
    pub command: String,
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
    let prefix = format!("{p}{SEP}");
    if let Some(i) = unique(Box::new(
        entries.iter().enumerate().filter(|(_, e)| e.location.starts_with(&prefix)).map(|(i, _)| i),
    )) {
        return Some(i);
    }
    let name = p.rsplit(SEP).next().unwrap_or("");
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
