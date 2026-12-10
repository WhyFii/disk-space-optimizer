//! Parallel directory scanner. Builds a tree of directories (files are only
//! aggregated, except very large ones which are collected separately).

use rayon::prelude::*;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

/// Files at least this big are listed in the "Largest files" view.
pub const BIG_FILE_MIN: u64 = 100 * 1024 * 1024;

/// FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS:
/// cloud-only placeholders (OneDrive etc.) that take no real disk space.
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
    pub winsxs: String,
}

impl Progress {
    /// Progress for a full drive scan: enables WinSxS hard-link de-duplication.
    pub fn for_root(root: &Path) -> Self {
        Self { winsxs: root.join("Windows").join("WinSxS").display().to_string().to_lowercase(), ..Default::default() }
    }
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
            subdirs.push((e.path(), e.file_name().to_string_lossy().into_owned()));
        } else if let Ok(md) = e.metadata() {
            if md.file_attributes() & CLOUD_ONLY != 0 {
                continue;
            }
            let len = md.len();
            if in_winsxs && crate::winutil::link_count(&e.path()).is_some_and(|n| n > 1) {
                p.shared.fetch_add(len, Relaxed);
                continue;
            }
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
                let child_in = in_winsxs
                    || (!p.winsxs.is_empty() && sp.display().to_string().to_lowercase() == p.winsxs);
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
