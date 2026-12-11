//! Turns the scanned tree into a prioritised list of cleanup candidates.

use crate::i18n::{tr, trf};
use crate::rules::{self, Category, Label, Special};
use crate::scanner::{BigFile, DirNode};

/// Junk folders smaller than this are not listed.
const MIN_JUNK: u64 = 1024 * 1024;
/// Other folders smaller than this are not listed.
const MIN_OTHER: u64 = 20 * 1024 * 1024;
const MAX_FILES: usize = 1000;

/// Path separator of the system (`\` on Windows, `/` on Linux).
pub const SEP: char = std::path::MAIN_SEPARATOR;

pub struct Rec {
    pub path: String,
    /// Size excluding nested items that are listed separately.
    pub size: u64,
    /// Full folder size.
    pub full: u64,
    pub cat: Category,
    pub label: Label,
    /// English note; use `tr` to display.
    pub note: &'static str,
    pub special: Special,
    pub uninstall: Option<usize>,
}

pub struct FileRec {
    pub path: String,
    pub size: u64,
    pub cat: Category,
    note: &'static str,
    inside: Option<Label>,
}

impl FileRec {
    /// Advice for this file in the current language.
    pub fn note_text(&self) -> String {
        match &self.inside {
            Some(l) => trf(self.note, &[&l.text()]),
            None => tr(self.note).to_string(),
        }
    }
}

pub fn join(parent: &str, name: &str) -> String {
    if parent.ends_with(SEP) {
        format!("{parent}{name}")
    } else {
        format!("{parent}{SEP}{name}")
    }
}

/// Lowercase path segments of `full` relative to `root` (e.g. "C:\" or "/").
pub fn rel_segs(root: &str, full: &str) -> Vec<String> {
    let lower = full.to_lowercase();
    let root = root.to_lowercase();
    lower
        .strip_prefix(&root)
        .unwrap_or(&lower)
        .split(SEP)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Segments the rules see above the scanned folder. Windows rules are
/// relative to the drive; Linux rules to `/`, so scanning a separate mount
/// like `/home` still matches `home\*\...` patterns.
fn rule_base(root_path: &str) -> Vec<String> {
    if cfg!(windows) {
        Vec::new()
    } else {
        rel_segs("/", root_path)
    }
}

pub fn build_recs(root: &DirNode, root_path: &str) -> Vec<Rec> {
    let mut out = Vec::new();
    let mut segs = rule_base(root_path);
    for c in &root.children {
        walk(c, &join(root_path, &c.name), &mut segs, false, &mut out);
    }
    out.sort_by(|a, b| a.cat.cmp(&b.cat).then(b.size.cmp(&a.size)));
    out
}

/// Returns the number of bytes in this subtree already attributed to listed items.
fn walk(node: &DirNode, path: &str, segs: &mut Vec<String>, inside: bool, out: &mut Vec<Rec>) -> u64 {
    segs.push(node.name.to_lowercase());
    let m = rules::classify(segs, &node.name);
    let attributed = match m {
        // Inside an already-listed folder, only explicit rules (caches, games) are split out.
        Some(m) if !inside || m.from_rule => {
            if m.cat == Category::Junk {
                if node.size >= MIN_JUNK {
                    out.push(rec(path, node.size, node.size, m));
                }
            } else {
                let nested: u64 = node
                    .children
                    .iter()
                    .map(|c| walk(c, &join(path, &c.name), segs, true, out))
                    .sum();
                let own = node.size.saturating_sub(nested);
                if own >= MIN_OTHER {
                    out.push(rec(path, own, node.size, m));
                }
            }
            node.size
        }
        _ => node
            .children
            .iter()
            .map(|c| walk(c, &join(path, &c.name), segs, inside, out))
            .sum(),
    };
    segs.pop();
    attributed
}

fn rec(path: &str, size: u64, full: u64, m: rules::Match) -> Rec {
    Rec {
        path: path.to_string(),
        size,
        full,
        cat: m.cat,
        label: m.label,
        note: m.note,
        special: m.special,
        uninstall: None,
    }
}

pub fn build_files(mut big: Vec<BigFile>, root_path: &str) -> Vec<FileRec> {
    big.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    big.truncate(MAX_FILES);
    big.into_iter()
        .map(|f| {
            let mut segs = rule_base(root_path);
            segs.extend(rel_segs(root_path, &f.path));
            let (cat, note, inside) = rules::classify_file(&segs);
            FileRec { path: f.path, size: f.size, cat, note, inside }
        })
        .collect()
}

pub fn fmt_size(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{scan, Progress};
    use rules::Special;

    fn segs(p: &str) -> Vec<String> {
        p.split(['\\', '/']).filter(|s| !s.is_empty()).map(str::to_lowercase).collect()
    }

    #[test]
    fn classifies_known_paths() {
        let cat = |p: &str| rules::effective_in(rules::windows(), &segs(p)).map(|m| m.cat);
        assert_eq!(cat(r"Users\bob\AppData\Local\Temp"), Some(Category::Junk));
        assert_eq!(cat(r"Users\bob\AppData\Local\Google\Chrome\User Data\Default\Cache"), Some(Category::Junk));
        assert_eq!(cat(r"Program Files (x86)\Steam\steamapps\common\Portal 2"), Some(Category::NonEssential));
        assert_eq!(cat(r"Program Files\Discord"), Some(Category::NonEssential));
        assert_eq!(cat(r"Program Files\Blender Foundation"), Some(Category::OtherProgram));
        assert_eq!(cat(r"Program Files\Common Files"), Some(Category::System));
        assert_eq!(cat(r"Users\bob\Downloads"), Some(Category::Personal));
        assert_eq!(cat(r"Windows\System32"), Some(Category::System));
        assert_eq!(cat(r"Windows\SoftwareDistribution\Download"), Some(Category::Junk));
        assert_eq!(cat(r"Users\bob\projects\app\node_modules"), Some(Category::Junk));
        // node_modules shipped inside an installed app is not junk
        assert_ne!(cat(r"Users\bob\AppData\Local\Programs\code\resources\app\node_modules"), Some(Category::Junk));
        assert_eq!(cat(r"Users"), None);
    }

    #[test]
    fn classifies_known_linux_paths() {
        let t = &crate::rules_linux::LINUX;
        let m = |p: &str| rules::effective_in(t, &segs(p));
        let cat = |p: &str| m(p).map(|m| m.cat);
        let special = |p: &str| m(p).map(|m| m.special);
        assert_eq!(cat("/home/bob/.cache/google-chrome/Default/Cache"), Some(Category::Junk));
        assert_eq!(m("/home/bob/.cache/some-app").map(|m| m.label.key), Some("Cache: {0}"));
        assert_eq!(special("/home/bob/.local/share/Trash"), Some(Special::EmptyRecycleBin));
        assert_eq!(special("/var/cache/apt/archives"), Some(Special::Run("apt-get clean")));
        assert_eq!(cat("/var/log/journal"), Some(Category::Junk));
        assert_eq!(cat("/var/log/syslog.1"), Some(Category::System));
        assert_eq!(cat("/home/bob/.local/share/Steam/steamapps/common/Portal 2"), Some(Category::NonEssential));
        assert_eq!(cat("/home/bob/.local/share/Steam/steamapps/shadercache"), Some(Category::Junk));
        assert_eq!(cat("/home/bob/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Dota 2"), Some(Category::NonEssential));
        assert_eq!(cat("/home/bob/.var/app/com.discordapp.Discord"), Some(Category::NonEssential));
        assert_eq!(cat("/home/bob/.var/app/org.gimp.GIMP/cache"), Some(Category::Junk));
        assert_eq!(cat("/home/bob/.config/Code/Cache"), Some(Category::Junk));
        assert_eq!(cat("/home/bob/.config/dconf"), Some(Category::System));
        assert_eq!(cat("/opt/google"), Some(Category::OtherProgram));
        assert_eq!(cat("/var/lib/flatpak/app/org.gimp.GIMP"), Some(Category::OtherProgram));
        assert_eq!(cat("/var/lib/flatpak/runtime"), Some(Category::System));
        assert_eq!(cat("/home/bob/Downloads"), Some(Category::Personal));
        assert_eq!(cat("/home/bob/.rustup"), Some(Category::OtherProgram));
        assert_eq!(cat("/home/bob/Projects"), Some(Category::Personal));
        assert_eq!(cat("/home/bob/projects/app/node_modules"), Some(Category::Junk));
        assert_ne!(cat("/home/bob/.vscode/extensions/x/node_modules"), Some(Category::Junk));
        assert_eq!(cat("/usr/lib/x86_64-linux-gnu"), Some(Category::System));
        assert_eq!(cat("/boot"), Some(Category::System));
        assert_eq!(cat("/tmp"), Some(Category::System));
        assert_eq!(cat("/home"), None);
        // Big files: installers in Downloads, the swap file at the root.
        assert_eq!(rules::classify_file_in(t, &segs("/home/bob/Downloads/pop-os_24.04.iso")).0, Category::Personal);
        assert_eq!(rules::classify_file_in(t, &segs("/swapfile")).0, Category::System);
    }

    /// Real scan of C:\ (Windows) or / (Linux). Run with: cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_c_drive() {
        let t = std::time::Instant::now();
        let drive = crate::platform::DEFAULT_ROOT;
        let p = Progress::for_root(std::path::Path::new(drive));
        let (root, big) = scan(std::path::Path::new(drive), drive.into(), &p);
        println!("Hard links counted once: {}", fmt_size(p.shared.load(std::sync::atomic::Ordering::Relaxed)));
        let recs = build_recs(&root, drive);
        let files = build_files(big, drive);
        println!("scanned {} in {:?}, {} files, {} denied dirs", fmt_size(root.size), t.elapsed(),
            root.files, p.denied.load(std::sync::atomic::Ordering::Relaxed));
        for cat in Category::ALL {
            let v: Vec<&Rec> = recs.iter().filter(|r| r.cat == cat).collect();
            let total: u64 = v.iter().map(|r| r.size).sum();
            println!("\n== P{} {} : {} in {} items", cat.priority(), cat.name(), fmt_size(total), v.len());
            for r in v.iter().take(8) {
                println!("  {:>10}  {:<40} {}", fmt_size(r.size), r.label.text(), r.path);
            }
        }
        println!("\n== Largest files");
        for f in files.iter().take(8) {
            println!("  {:>10}  P{}  {}", fmt_size(f.size), f.cat.priority(), f.path);
        }
        let listed: u64 = recs.iter().map(|r| r.size).sum();
        println!("\nlisted total {} of {} scanned", fmt_size(listed), fmt_size(root.size));
        assert!(listed <= root.size, "items overlap: listed more than scanned");
    }
}
