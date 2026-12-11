//! Parallel directory scanner. Builds a tree of directories (files are only
//! aggregated, except very large ones which are collected separately).

use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

/// Files at least this big are listed in the "Largest files" view.
pub const BIG_FILE_MIN: u64 = 100 * 1024 * 1024;

/// FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS:
/// cloud-only placeholders (OneDrive etc.) that take no real disk space.
#[cfg(windows)]
const CLOUD_ONLY: u32 = 0x0000_1000 | 0x0004_0000 | 0x0040_0000;

pub struct DirNode {
    pub name: String,
    pub size: u64,
    pub files: u64,
    /// The folder could not be read (usually needs administrator rights).
    pub denied: bool,
    /// Sorted by size, largest first.
    pub children: Vec<DirNode>,
}

impl DirNode {
    pub fn own_files_size(&self) -> u64 {
        let kids: u64 = self.children.iter().map(|c| c.size).sum();
        self.size.saturating_sub(kids)
    }
}

pub struct BigFile {
    pub path: String,
    pub size: u64,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub denied: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    /// Bytes skipped because they are extra hard links (counted elsewhere).
    pub shared: AtomicU64,
    /// Lowercase path of `<root>\Windows\WinSxS`; empty disables hard-link checks.
    #[cfg(windows)]
    pub winsxs: String,
    /// Device id of the scanned file system; other mounts below it (/proc,
    /// /sys, a separate /home...) are skipped like `du -x`. 0 = don't check.
    #[cfg(unix)]
    pub root_dev: u64,
    /// (device, inode) of files with several hard links already counted.
    #[cfg(unix)]
    seen: Mutex<std::collections::HashSet<(u64, u64)>>,
}

impl Progress {
    /// Progress for a full drive scan: enables WinSxS hard-link de-duplication.
    #[cfg(windows)]
    pub fn for_root(root: &Path) -> Self {
        Self { winsxs: root.join("Windows").join("WinSxS").display().to_string().to_lowercase(), ..Default::default() }
    }

    /// Progress for a full scan of a mount point: stays on its file system.
    #[cfg(unix)]
    pub fn for_root(root: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self { root_dev: fs::metadata(root).map_or(0, |m| m.dev()), ..Default::default() }
    }
}

/// Bytes a file takes on disk, or None if it must not be counted.
#[cfg(windows)]
fn counted_size(e: &fs::DirEntry, md: &fs::Metadata, p: &Progress, in_winsxs: bool) -> Option<u64> {
    use std::os::windows::fs::MetadataExt;
    if md.file_attributes() & CLOUD_ONLY != 0 {
        return None;
    }
    let len = md.len();
    if in_winsxs && crate::platform::link_count(&e.path()).is_some_and(|n| n > 1) {
        p.shared.fetch_add(len, Relaxed);
        return None;
    }
    Some(len)
}

/// Bytes a file takes on disk (allocated blocks, so sparse VM and container
/// images aren't overstated). A file with several hard links counts once.
#[cfg(unix)]
fn counted_size(_e: &fs::DirEntry, md: &fs::Metadata, p: &Progress, _in_winsxs: bool) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let size = md.blocks() * 512;
    if md.nlink() > 1 && !p.seen.lock().map_or(true, |mut s| s.insert((md.dev(), md.ino()))) {
        p.shared.fetch_add(size, Relaxed);
        return None;
    }
    Some(size)
}

/// Whether a sub-folder is on another file system than the scan root.
#[cfg(unix)]
fn other_fs(e: &fs::DirEntry, p: &Progress) -> bool {
    use std::os::unix::fs::MetadataExt;
    p.root_dev != 0 && e.metadata().is_ok_and(|m| m.dev() != p.root_dev)
}

#[cfg(windows)]
fn other_fs(_e: &fs::DirEntry, _p: &Progress) -> bool {
    false
}

/// Whether `sp` is the WinSxS folder (Windows only).
#[cfg(windows)]
fn is_winsxs(sp: &Path, p: &Progress) -> bool {
    !p.winsxs.is_empty() && sp.display().to_string().to_lowercase() == p.winsxs
}

#[cfg(unix)]
fn is_winsxs(_sp: &Path, _p: &Progress) -> bool {
    false
}

pub fn scan(path: &Path, name: String, p: &Progress) -> (DirNode, Vec<BigFile>) {
    scan_dir(path, name, p, false)
}

/// `in_winsxs`: inside Windows\WinSxS, where most files are hard links to files
/// in System32 & co. Counting them again would make Windows look several GB
/// bigger than it is, so files with more than one link are skipped there.
fn scan_dir(path: &Path, name: String, p: &Progress, in_winsxs: bool) -> (DirNode, Vec<BigFile>) {
    let mut node = DirNode { name, size: 0, files: 0, denied: false, children: Vec::new() };
    let mut big = Vec::new();
    if p.cancel.load(Relaxed) {
        return (node, big);
    }
    if p.dirs.fetch_add(1, Relaxed) % 64 == 0 {
        if let Ok(mut c) = p.current.try_lock() {
            *c = path.display().to_string();
        }
    }

    let rd = match fs::read_dir(path) {
        Ok(r) => r,
        Err(_) => {
            node.denied = true;
            p.denied.fetch_add(1, Relaxed);
            return (node, big);
        }
    };

    let mut subdirs: Vec<(PathBuf, String)> = Vec::new();
    let (mut n_files, mut n_bytes) = (0u64, 0u64);
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        // Junctions and symlinks (e.g. "Documents and Settings") would double count or loop.
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !other_fs(&e, p) {
                subdirs.push((e.path(), e.file_name().to_string_lossy().into_owned()));
            }
        } else if let Ok(md) = e.metadata() {
            let Some(len) = counted_size(&e, &md, p, in_winsxs) else { continue };
            n_files += 1;
            n_bytes += len;
            if len >= BIG_FILE_MIN {
                big.push(BigFile { path: e.path().display().to_string(), size: len });
            }
        }
    }
    p.files.fetch_add(n_files, Relaxed);
    p.bytes.fetch_add(n_bytes, Relaxed);

    let results: Vec<(DirNode, Vec<BigFile>)> =
        subdirs
            .into_par_iter()
            .map(|(sp, sn)| {
                let child_in = in_winsxs || is_winsxs(&sp, p);
                scan_dir(&sp, sn, p, child_in)
            })
            .collect();

    node.size = n_bytes;
    node.files = n_files;
    for (child, mut b) in results {
        node.size += child.size;
        node.files += child.files;
        big.append(&mut b);
        node.children.push(child);
    }
    node.children.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    (node, big)
}

pub fn node_at<'a>(root: &'a DirNode, idx: &[usize]) -> &'a DirNode {
    idx.iter().fold(root, |n, &i| &n.children[i])
}

pub fn node_at_mut<'a>(root: &'a mut DirNode, idx: &[usize]) -> &'a mut DirNode {
    idx.iter().fold(root, |n, &i| &mut n.children[i])
}

/// Subtract `delta` from the root and every node along `idx`.
pub fn shrink_along(root: &mut DirNode, idx: &[usize], delta: u64) {
    let mut n = root;
    n.size = n.size.saturating_sub(delta);
    for &i in idx {
        n = &mut n.children[i];
        n.size = n.size.saturating_sub(delta);
    }
}

/// Find a node by its lowercase path segments (relative to the root).
pub fn find_path(root: &DirNode, segs: &[String]) -> Option<Vec<usize>> {
    let mut idx = Vec::with_capacity(segs.len());
    let mut n = root;
    for s in segs {
        let i = n.children.iter().position(|c| c.name.to_lowercase() == *s)?;
        idx.push(i);
        n = &n.children[i];
    }
    Some(idx)
}
