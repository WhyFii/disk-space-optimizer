#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod fsutil;
mod i18n;
mod i18n_id;
mod i18n_linux;
/// Windows or Linux specifics behind one interface.
#[cfg_attr(windows, path = "winutil.rs")]
#[cfg_attr(not(windows), path = "linuxutil.rs")]
mod platform;
mod rules;
mod rules_linux;
mod scanner;

#[cfg(test)]
mod tests;
mod update;

use analysis::{fmt_size, rel_segs, FileRec, Rec, SEP};
use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, ThemePreference};
use egui_extras::{Column, TableBuilder};
use i18n::{tr, trf, Lang};
use rules::{Category, Special};
use scanner::{DirNode, Progress};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use platform::{CleanReport, UninstallEntry};

fn main() -> eframe::Result<()> {
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get() * 2).max(8);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(16 * 1024 * 1024)
        .build_global();

    let settings = Settings::load();
    i18n::set_lang(settings.lang);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(tr("Disk Space Optimizer"))
            // Wayland matches the window to its .desktop entry (dock icon) by this id.
            .with_app_id("disk-space-optimizer")
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 560.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()),
        ..Default::default()
    };
    eframe::run_native("Disk Space Optimizer", options, Box::new(move |cc| Ok(Box::new(App::new(cc, settings)))))
}

// ---------------------------------------------------------------------------
// Settings (theme, language, update check), stored in %APPDATA%\DiskSpaceOptimizer\settings.ini

#[derive(Clone)]
struct Settings {
    theme: ThemePreference,
    lang: Lang,
    /// Check GitHub for a new release once a day.
    auto_update: bool,
    /// Unix time of the last successful update check.
    update_checked: u64,
    /// Newest release tag seen by the last check (shown until installed).
    update_latest: String,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("DiskSpaceOptimizer").join("settings.ini"))
    }

    fn load() -> Self {
        let default_lang = platform::system_lang().unwrap_or(Lang::En);
        let mut s = Settings {
            theme: ThemePreference::System,
            lang: default_lang,
            auto_update: true,
            update_checked: 0,
            update_latest: String::new(),
        };
        let text = Self::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("theme", "light")) => s.theme = ThemePreference::Light,
                Some(("theme", "dark")) => s.theme = ThemePreference::Dark,
                Some(("theme", "system")) => s.theme = ThemePreference::System,
                Some(("lang", code)) => s.lang = Lang::from_code(code).unwrap_or(s.lang),
                Some(("auto_update", v)) => s.auto_update = v != "0",
                Some(("update_checked", v)) => s.update_checked = v.parse().unwrap_or(0),
                Some(("update_latest", v)) => s.update_latest = v.to_string(),
                _ => {}
            }
        }
        s
    }

    fn save(&self) {
        let Some(p) = Self::path() else { return };
        let theme = match self.theme {
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
            ThemePreference::System => "system",
        };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = format!(
            "theme={theme}\nlang={}\nauto_update={}\nupdate_checked={}\nupdate_latest={}\n",
            self.lang.code(),
            u8::from(self.auto_update),
            self.update_checked,
            self.update_latest
        );
        let _ = std::fs::write(p, text);
    }
}

/// egui's built-in fonts have no CJK glyphs, so Chinese/Japanese/Korean
/// folder names would show as boxes. Add the system's CJK fonts as fallbacks.
fn install_fallback_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    for (gi, group) in platform::fallback_fonts().iter().enumerate() {
        let Some(bytes) = group.iter().find_map(|f| std::fs::read(f).ok()) else { continue };
        let name = format!("fallback-{gi}");
        defs.font_data.insert(name.clone(), egui::FontData::from_owned(bytes));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            defs.families.entry(family).or_default().push(name.clone());
        }
    }
    ctx.set_fonts(defs);
}

// ---------------------------------------------------------------------------

struct ScanOutput {
    root_path: String,
    root: DirNode,
    recs: Vec<Rec>,
    files: Vec<FileRec>,
    elapsed: Duration,
    cancelled: bool,
    denied: u64,
    /// WinSxS bytes that are hard links to files counted elsewhere.
    shared: u64,
}

enum Msg {
    Scan(Box<ScanOutput>),
    /// One entry per cleaned folder: (path, report, re-scanned folder).
    Cleaned { results: Vec<(String, CleanReport, DirNode)>, permanent: bool, kind: CleanKind },
    FileDeleted { path: String, size: u64, result: Result<(), String>, permanent: bool },
    Uninstall(Vec<UninstallEntry>),
    /// Latest release tag from GitHub; `manual` when the user clicked the button.
    Update { result: Result<String, String>, manual: bool },
}

/// How a folder was cleaned (decides the status message).
#[derive(PartialEq, Clone, Copy)]
enum CleanKind {
    Folders,
    RecycleBin,
    /// A system command run as administrator (`Special::Run`).
    Command,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Recs,
    Tree,
    Map,
    Files,
}

enum Pending {
    Clean(usize),
    CleanMany(Vec<usize>),
    EmptyBin(usize),
    /// Run the rule's system command (`Special::Run`) as administrator.
    RunCommand(usize),
    Uninstall(usize),
    DeleteFile(usize),
}

enum Action {
    Explorer(String, bool),
    Ask(Pending),
    DiskCleanup,
    InstalledApps,
    ShowInTree(String),
    ShowInList(usize),
}

struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    settings: Settings,
    drives: Vec<String>,
    drive: String,
    disk: Option<(u64, u64)>,
    admin: bool,
    progress: Arc<Progress>,
    scanning: bool,
    scan_started: Instant,
    data: Option<ScanOutput>,
    uninstall: Vec<UninstallEntry>,
    /// Steam app id per entry of `data.recs` (None for non-Steam folders).
    steam_ids: Vec<Option<u32>>,
    tab: Tab,
    sel_rec: Option<usize>,
    sel_file: Option<usize>,
    sel_tree: Option<usize>,
    tree_path: Vec<usize>,
    show_cat: [bool; 5],
    search: String,
    /// Junk is deleted permanently by default (it's rebuilt anyway, and the
    /// Recycle Bin wouldn't free any space).
    junk_permanent: bool,
    /// Single files go to the Recycle Bin by default.
    file_permanent: bool,
    /// Bulk-clean checkboxes, indexed like `data.recs`.
    checked: Vec<bool>,
    /// (folders done, total) while a clean is running.
    clean_progress: Option<(Arc<AtomicUsize>, usize)>,
    pending: Option<Pending>,
    busy: bool,
    status: String,
    /// Start a scan on the first frame (`--scan` command-line flag).
    autoscan: bool,
    update_checking: bool,
    /// When the last automatic check was attempted (successful or not).
    update_attempt: Option<Instant>,
    show_about: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Self {
        install_fallback_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_theme(settings.theme);
        let (tx, rx) = channel();
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Uninstall(platform::read_uninstall_entries()));
            });
        }
        let drives = platform::list_drives();
        let root = platform::DEFAULT_ROOT;
        let drive = if drives.iter().any(|d| d == root) { root.to_string() } else { drives.first().cloned().unwrap_or_else(|| root.into()) };
        let args: Vec<String> = std::env::args().collect();
        Self {
            tx,
            rx,
            settings,
            disk: platform::disk_space(&drive),
            drives,
            drive,
            admin: platform::is_admin(),
            progress: Arc::new(Progress::default()),
            scanning: false,
            scan_started: Instant::now(),
            data: None,
            uninstall: Vec::new(),
            steam_ids: Vec::new(),
            tab: Tab::Recs,
            sel_rec: None,
            sel_file: None,
            sel_tree: None,
            tree_path: Vec::new(),
            show_cat: [true; 5],
            search: String::new(),
            junk_permanent: true,
            file_permanent: false,
            checked: Vec::new(),
            clean_progress: None,
            pending: None,
            busy: false,
            status: String::new(),
            autoscan: args.iter().any(|a| a == "--scan"),
            update_checking: false,
            update_attempt: None,
            show_about: false,
        }
    }

    /// Asks GitHub for the latest release in the background.
    fn check_update(&mut self, ctx: &egui::Context, manual: bool) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        if !manual {
            self.update_attempt = Some(Instant::now());
        }
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Update { result: update::fetch_latest_tag(), manual });
            ctx.request_repaint();
        });
    }

    /// Runs the automatic check once a day; after a failure (e.g. offline)
    /// it retries at most once an hour while the app stays open.
    fn auto_update_check(&mut self, ctx: &egui::Context) {
        if !self.settings.auto_update {
            return;
        }
        let due = update::now_secs().saturating_sub(self.settings.update_checked) >= update::CHECK_INTERVAL_SECS;
        let retry_ok = self.update_attempt.map_or(true, |t| t.elapsed() >= Duration::from_secs(3600));
        if due && retry_ok {
            self.check_update(ctx, false);
        }
        // Wake up now and then so a long-running window still checks daily.
        ctx.request_repaint_after(Duration::from_secs(3600));
    }

    /// The newest release tag if it is newer than this build.
    fn update_available(&self) -> Option<&str> {
        let tag = self.settings.update_latest.as_str();
        (!tag.is_empty() && update::is_newer(tag, update::current_version())).then_some(tag)
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        self.progress = Arc::new(Progress::for_root(Path::new(&self.drive)));
        self.scanning = true;
        self.scan_started = Instant::now();
        self.data = None;
        self.sel_rec = None;
        self.sel_file = None;
        self.sel_tree = None;
        self.tree_path.clear();
        self.status.clear();
        self.disk = platform::disk_space(&self.drive);

        let p = self.progress.clone();
        let tx = self.tx.clone();
        let root_path = self.drive.clone();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(move || {
            let t = Instant::now();
            let (root, big) = scanner::scan(Path::new(&root_path), root_path.clone(), &p);
            let recs = analysis::build_recs(&root, &root_path);
            let files = analysis::build_files(big, &root_path);
            let out = ScanOutput {
                root_path,
                root,
                recs,
                files,
                elapsed: t.elapsed(),
                cancelled: p.cancel.load(Relaxed),
                denied: p.denied.load(Relaxed),
                shared: p.shared.load(Relaxed),
            };
            let _ = tx.send(Msg::Scan(Box::new(out)));
            ctx.request_repaint();
        });
    }

    fn attach_uninstall(&mut self) {
        if let Some(d) = &mut self.data {
            for r in &mut d.recs {
                if matches!(r.cat, Category::NonEssential | Category::OtherProgram) {
                    r.uninstall = platform::match_uninstall(&self.uninstall, &r.path);
                }
            }
        }
    }

    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Uninstall(list) => {
                    self.uninstall = list;
                    self.attach_uninstall();
                }
                Msg::Update { result, manual } => {
                    self.update_checking = false;
                    match result {
                        Ok(tag) => {
                            self.settings.update_checked = update::now_secs();
                            self.settings.update_latest = tag;
                            self.settings.save();
                            if manual {
                                self.status = match self.update_available() {
                                    Some(tag) => trf("Version {0} is available. Click \"Update available\" to download it.", &[&tag]),
                                    None => trf("You have the latest version ({0}).", &[&update::current_version()]),
                                };
                            }
                        }
                        Err(e) if manual => self.status = trf("Could not check for updates: {0}", &[&e]),
                        Err(_) => {}
                    }
                }
                Msg::Scan(out) => {
                    self.scanning = false;
                    let mut s = if out.cancelled {
                        tr("Scan cancelled - results are partial.").to_string()
                    } else {
                        trf("Scan finished in {0}s.", &[&format!("{:.1}", out.elapsed.as_secs_f32())])
                    };
                    if out.denied > 0 {
                        s += &if self.admin {
                            trf(" {0} folders couldn't be read.", &[&out.denied])
                        } else {
                            trf(" {0} folders couldn't be read (restart as administrator to include them).", &[&out.denied])
                        };
                    }
                    if out.shared > 0 {
                        s += &trf(" {0} of WinSxS hard links were counted only once.", &[&fmt_size(out.shared)]);
                    }
                    self.status = s;
                    self.checked = out.recs.iter().map(bulk_cleanable).collect();
                    self.steam_ids = out.recs.iter().map(|r| platform::steam_app_id(&r.path)).collect();
                    self.data = Some(*out);
                    self.attach_uninstall();
                    self.disk = platform::disk_space(&self.drive);
                }
                Msg::Cleaned { results, permanent, kind } => {
                    self.busy = false;
                    self.clean_progress = None;
                    let n = results.len();
                    let (mut freed, mut removed, mut failed, mut first_error) = (0u64, 0u64, 0u64, None);
                    for (path, report, node) in results {
                        freed += self.replace_node(&path, node);
                        removed += report.removed;
                        failed += report.failed;
                        first_error = first_error.or(report.first_error);
                    }
                    self.status = if kind == CleanKind::RecycleBin {
                        match first_error {
                            None => trf("Recycle Bin emptied - freed {0}.", &[&fmt_size(freed)]),
                            Some(e) => trf("Could not empty the Recycle Bin: {0}", &[&e]),
                        }
                    } else if kind == CleanKind::Command {
                        match first_error {
                            None => trf("System cleanup finished - freed {0}.", &[&fmt_size(freed)]),
                            Some(e) => trf("System cleanup didn't run: {0}", &[&e]),
                        }
                    } else {
                        let mut s = trf("Freed {0} from {1} folder(s), {2} items deleted.", &[&fmt_size(freed), &n, &removed]);
                        if failed > 0 {
                            s += &trf(" {0} skipped because they're in use or need administrator rights.", &[&failed]);
                        }
                        if !permanent && freed > 0 {
                            s += tr(" Items are in the Recycle Bin: empty it to actually free the space.");
                        }
                        s
                    };
                    self.disk = platform::disk_space(&self.drive);
                }
                Msg::FileDeleted { path, size, result, permanent } => {
                    self.busy = false;
                    match result {
                        Ok(()) => {
                            self.remove_file_from_data(&path, size);
                            self.status = trf("Deleted {0} ({1}).", &[&path, &fmt_size(size)]);
                            if !permanent {
                                self.status += tr(" It is in the Recycle Bin until you empty it.");
                            }
                        }
                        Err(e) => self.status = trf("Couldn't delete {0}: {1}", &[&path, &e]),
                    }
                    self.disk = platform::disk_space(&self.drive);
                }
            }
        }
    }

    /// Swap a re-scanned folder into the tree; returns bytes freed.
    fn replace_node(&mut self, path: &str, mut node: DirNode) -> u64 {
        let Some(d) = &mut self.data else { return 0 };
        let segs = rel_segs(&d.root_path, path);
        let Some(idx) = scanner::find_path(&d.root, &segs) else { return 0 };
        if idx.is_empty() {
            return 0;
        }
        let old = scanner::node_at(&d.root, &idx).size;
        let freed = old.saturating_sub(node.size);
        scanner::shrink_along(&mut d.root, &idx[..idx.len() - 1], freed);
        let target = scanner::node_at_mut(&mut d.root, &idx);
        node.name = std::mem::take(&mut target.name);
        *target = node;
        for r in d.recs.iter_mut().filter(|r| r.path.eq_ignore_ascii_case(path)) {
            r.size = r.size.saturating_sub(freed);
            r.full = r.full.saturating_sub(freed);
        }
        let prefix = format!("{}{SEP}", path.to_lowercase());
        d.files.retain(|f| !f.path.to_lowercase().starts_with(&prefix) || Path::new(&f.path).exists());
        if self.tree_path.len() > idx.len() && self.tree_path.starts_with(&idx) {
            self.tree_path = idx;
            self.sel_tree = None;
        }
        self.sel_file = None;
        freed
    }

    fn remove_file_from_data(&mut self, path: &str, size: u64) {
        let Some(d) = &mut self.data else { return };
        d.files.retain(|f| f.path != path);
        self.sel_file = None;
        let segs = rel_segs(&d.root_path, path);
        if let Some(idx) = scanner::find_path(&d.root, &segs[..segs.len().saturating_sub(1)]) {
            scanner::shrink_along(&mut d.root, &idx, size);
        }
        let lower = path.to_lowercase();
        if let Some(r) = d
            .recs
            .iter_mut()
            .filter(|r| lower.starts_with(&format!("{}{SEP}", r.path.to_lowercase())))
            .max_by_key(|r| r.path.len())
        {
            r.size = r.size.saturating_sub(size);
            r.full = r.full.saturating_sub(size);
        }
    }

    fn execute(&mut self, p: Pending, ctx: &egui::Context) {
        let Some(d) = &self.data else { return };
        match p {
            Pending::Clean(_) | Pending::CleanMany(_) | Pending::EmptyBin(_) | Pending::RunCommand(_) => {
                let kind = match p {
                    Pending::EmptyBin(_) => CleanKind::RecycleBin,
                    Pending::RunCommand(_) => CleanKind::Command,
                    _ => CleanKind::Folders,
                };
                let idxs = match p {
                    Pending::Clean(i) | Pending::EmptyBin(i) | Pending::RunCommand(i) => vec![i],
                    Pending::CleanMany(v) => v,
                    _ => unreachable!(),
                };
                let paths: Vec<String> = idxs.iter().map(|&i| d.recs[i].path.clone()).collect();
                let command = match d.recs[idxs[0]].special {
                    Special::Run(c) => c,
                    _ => "",
                };
                let permanent = self.junk_permanent;
                let drive = d.root_path.clone();
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                let done = Arc::new(AtomicUsize::new(0));
                self.clean_progress = Some((done.clone(), paths.len()));
                self.busy = true;
                self.status = match kind {
                    CleanKind::RecycleBin => tr("Emptying Recycle Bin...").to_string(),
                    CleanKind::Command => trf("Running {0}... (your system asks for your password)", &[&command]),
                    CleanKind::Folders => trf("Cleaning {0} folder(s)...", &[&paths.len()]),
                };
                std::thread::spawn(move || {
                    let mut results = Vec::with_capacity(paths.len());
                    for path in paths {
                        let outcome = |r: Result<(), String>| match r {
                            Ok(()) => CleanReport::default(),
                            Err(e) => CleanReport { first_error: Some(e), ..Default::default() },
                        };
                        let report = match kind {
                            CleanKind::RecycleBin => outcome(platform::empty_recycle_bin(&drive, &path)),
                            CleanKind::Command => outcome(platform::run_privileged(command)),
                            CleanKind::Folders => platform::clean_contents(Path::new(&path), permanent),
                        };
                        let (node, _) = scanner::scan(Path::new(&path), String::new(), &Progress::default());
                        results.push((path, report, node));
                        done.fetch_add(1, Relaxed);
                        ctx.request_repaint();
                    }
                    let _ = tx.send(Msg::Cleaned { results, permanent, kind });
                    ctx.request_repaint();
                });
            }
            Pending::Uninstall(i) => {
                if let Some(u) = d.recs[i].uninstall.and_then(|u| self.uninstall.get(u)) {
                    self.status = match platform::run_uninstaller(&u.command) {
                        Ok(()) => trf("Started the uninstaller for {0}. Rescan when it's finished to update the sizes.", &[&u.name]),
                        Err(e) => trf("Couldn't start the uninstaller: {0}", &[&e]),
                    };
                }
            }
            Pending::DeleteFile(i) => {
                let f = &d.files[i];
                let (path, size, permanent) = (f.path.clone(), f.size, self.file_permanent);
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                self.busy = true;
                std::thread::spawn(move || {
                    let result = platform::delete_file(Path::new(&path), permanent);
                    let _ = tx.send(Msg::FileDeleted { path, size, result, permanent });
                    ctx.request_repaint();
                });
            }
        }
    }

    fn apply(&mut self, a: Action) {
        match a {
            Action::Explorer(p, select) => platform::open_in_explorer(&p, select),
            Action::Ask(p) => self.pending = Some(p),
            Action::DiskCleanup => platform::open_disk_cleanup(&self.drive),
            Action::InstalledApps => platform::open_installed_apps(),
            Action::ShowInTree(path) => {
                if let Some(d) = &self.data {
                    if let Some(idx) = scanner::find_path(&d.root, &rel_segs(&d.root_path, &path)) {
                        self.tree_path = idx;
                        self.sel_tree = None;
                        self.tab = Tab::Tree;
                    }
                }
            }
            Action::ShowInList(i) => {
                self.sel_rec = Some(i);
                self.show_cat = [true; 5];
                self.search.clear();
                self.tab = Tab::Recs;
            }
        }
    }

    // ------------------------------------------------------------------ UI

    fn top_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(6.0);
            // Narrow windows drop the heading (the title bar already shows it)
            // and the picker labels, so the right-hand controls never overlap.
            let compact = ctx.screen_rect().width() < 1200.0;
            ui.horizontal(|ui| {
                if !compact {
                    ui.heading(RichText::new(tr("Disk Space Optimizer")).strong());
                    ui.separator();
                }
                ui.label(tr("Drive:"));
                let before = self.drive.clone();
                ui.add_enabled_ui(!self.scanning, |ui| {
                    egui::ComboBox::from_id_salt("drive").selected_text(&self.drive).show_ui(ui, |ui| {
                        for d in &self.drives {
                            ui.selectable_value(&mut self.drive, d.clone(), d);
                        }
                    });
                });
                if self.drive != before {
                    self.disk = platform::disk_space(&self.drive);
                }
                if self.scanning {
                    if ui.button(tr("Cancel")).clicked() {
                        self.progress.cancel.store(true, Relaxed);
                    }
                    ui.spinner();
                } else {
                    let label = if self.data.is_some() { tr("Rescan") } else { tr("Scan drive") };
                    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE)).fill(Color32::from_rgb(40, 110, 200));
                    if ui.add_enabled(!self.busy, btn).clicked() {
                        self.start_scan(ctx);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(tr("About")).clicked() {
                        self.show_about = !self.show_about;
                    }
                    self.update_button(ui);
                    ui.separator();
                    if self.admin {
                        ui.label(RichText::new(tr("Running as administrator")).color(Category::Junk.color()));
                    } else if platform::CAN_RELAUNCH_ADMIN
                        && ui
                        .button(tr("Restart as administrator"))
                        .on_hover_text(tr("Needed to scan protected folders and clean Windows\\Temp or the Windows Update cache."))
                        .clicked()
                    {
                        if platform::relaunch_as_admin() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            self.status = tr("Administrator restart was cancelled.").to_string();
                        }
                    }
                    ui.separator();
                    self.settings_pickers(ui, ctx, compact);
                });
            });

            let used = self.disk.map(|(t, f)| t - f).unwrap_or(0);
            if let Some((total, free)) = self.disk {
                disk_bar(ui, used, total, free);
            }

            if self.scanning {
                let p = &self.progress;
                let bytes = p.bytes.load(Relaxed);
                let frac = if used > 0 { (bytes as f32 / used as f32).min(0.99) } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).animate(true).text(trf(
                    "Scanning... {0} files, {1} counted, {2}s",
                    &[&p.files.load(Relaxed), &fmt_size(bytes), &format!("{:.0}", self.scan_started.elapsed().as_secs_f32())],
                )));
                let cur = p.current.lock().map(|c| c.clone()).unwrap_or_default();
                ui.label(RichText::new(cur).small().weak());
            }

            if let Some((done, total)) = &self.clean_progress {
                let done = done.load(Relaxed);
                ui.add(
                    egui::ProgressBar::new(done as f32 / (*total).max(1) as f32)
                        .animate(true)
                        .text(trf("Cleaning... {0} of {1} folders", &[&done, total])),
                );
            }
            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).italics());
            }

            if let Some(d) = &self.data {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Show:"));
                    for cat in Category::ALL {
                        let total: u64 = d.recs.iter().filter(|r| r.cat == cat).map(|r| r.size).sum();
                        let i = cat as usize;
                        let txt = RichText::new(format!("P{} {} - {}", cat.priority(), cat.name(), fmt_size(total))).color(cat.color());
                        if ui.selectable_label(self.show_cat[i], txt).on_hover_text(cat.description()).clicked() {
                            self.show_cat[i] = !self.show_cat[i];
                        }
                    }
                });
            }
            ui.add_space(4.0);
        });
    }

    /// Top-bar update indicator: a green button when a newer release exists,
    /// a spinner while checking, nothing otherwise ("Check for updates" is in About).
    fn update_button(&mut self, ui: &mut egui::Ui) {
        if let Some(tag) = self.update_available().map(str::to_string) {
            let btn = egui::Button::new(RichText::new(tr("Update available")).strong().color(Color32::WHITE)).fill(Color32::from_rgb(46, 160, 67));
            if ui.add(btn).on_hover_text(trf("Version {0} is out (you have {1}). Click to open the download page.", &[&tag, &update::current_version()])).clicked() {
                platform::open_url(&update::release_url(&tag));
            }
        } else if self.update_checking {
            ui.spinner().on_hover_text(tr("Checking for updates..."));
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new(tr("About"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.heading(RichText::new(tr("Disk Space Optimizer")).strong());
                    ui.label(trf("Version {0}", &[&update::current_version()]));
                });
                ui.add_space(8.0);
                ui.label(tr("A tiny, fast Windows app that scans your drive, finds what is eating your storage and tells you what is safe to delete. Junk first."));
                ui.add_space(6.0);
                ui.label(tr("Free and open source (MIT license). No install, no account, no ads, no telemetry."));
                ui.label(tr("Made by WhyFii with Rust and egui."));
                ui.add_space(8.0);
                let links = [
                    (tr("GitHub repository"), update::REPO_URL.to_string()),
                    (tr("All releases"), format!("{}/releases", update::REPO_URL)),
                    (tr("Report a problem or suggest a rule"), format!("{}/issues", update::REPO_URL)),
                ];
                for (text, url) in links {
                    if ui.link(text).on_hover_text(&url).clicked() {
                        platform::open_url(&url);
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    if self.update_checking {
                        ui.spinner();
                        ui.label(tr("Checking for updates..."));
                    } else if ui.button(tr("Check for updates")).clicked() {
                        self.check_update(ctx, true);
                    }
                });
                if ui.checkbox(&mut self.settings.auto_update, tr("Check for updates once a day")).changed() {
                    self.settings.save();
                }
                ui.label(RichText::new(tr("The check only asks GitHub for the latest version number. Nothing about you or your files is sent.")).small().weak());
                if self.settings.update_checked > 0 {
                    let mins = update::now_secs().saturating_sub(self.settings.update_checked) / 60;
                    let ago = if mins < 60 { trf("{0} min ago", &[&mins]) } else { trf("{0} h ago", &[&(mins / 60)]) };
                    ui.label(RichText::new(trf("Last checked: {0}", &[&ago])).small().weak());
                }
            });
        self.show_about = open;
    }

    /// Language and theme pickers (laid out right-to-left).
    fn settings_pickers(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, compact: bool) {
        let before = (self.settings.theme, self.settings.lang);
        let r = egui::ComboBox::from_id_salt("lang").selected_text(self.settings.lang.native_name()).show_ui(ui, |ui| {
            for l in Lang::ALL {
                ui.selectable_value(&mut self.settings.lang, l, l.native_name());
            }
        });
        if compact {
            r.response.on_hover_text(tr("Language:"));
        } else {
            ui.label(tr("Language:"));
        }
        let theme_name = |t: ThemePreference| match t {
            ThemePreference::System => tr("System"),
            ThemePreference::Light => tr("Light"),
            ThemePreference::Dark => tr("Dark"),
        };
        let r = egui::ComboBox::from_id_salt("theme").selected_text(theme_name(self.settings.theme)).show_ui(ui, |ui| {
            for t in [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark] {
                ui.selectable_value(&mut self.settings.theme, t, theme_name(t));
            }
        });
        if compact {
            r.response.on_hover_text(tr("Theme:"));
        } else {
            ui.label(tr("Theme:"));
        }
        if (self.settings.theme, self.settings.lang) != before {
            ctx.set_theme(self.settings.theme);
            i18n::set_lang(self.settings.lang);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(tr("Disk Space Optimizer").to_string()));
            self.settings.save();
        }
    }

    fn central(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.data.is_none() {
                ui.centered_and_justified(|ui| {
                    if self.scanning {
                        ui.label(tr("Scanning the drive. This can take a few minutes on a full disk..."));
                    } else {
                        ui.label(RichText::new(tr("Pick a drive and press \"Scan drive\" to see what is using your storage.")).size(16.0));
                    }
                });
                return;
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Recs, RichText::new(tr("Cleanup priorities")).strong());
                ui.selectable_value(&mut self.tab, Tab::Tree, RichText::new(tr("Folder explorer")).strong());
                ui.selectable_value(&mut self.tab, Tab::Map, RichText::new(tr("Treemap")).strong());
                ui.selectable_value(&mut self.tab, Tab::Files, RichText::new(tr("Largest files")).strong());
            });
            ui.separator();
            action = match self.tab {
                Tab::Recs => self.recs_view(ui),
                Tab::Tree => self.tree_view(ui),
                Tab::Map => self.map_view(ui),
                Tab::Files => self.files_view(ui),
            };
        });
        action
    }

    fn recs_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        ui.horizontal(|ui| {
            ui.label(tr("Search:"));
            ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(220.0));
            ui.label(RichText::new(tr("Sorted by priority (P1 = delete first), then size. Click a row for details and actions.")).weak());
        });
        let d = self.data.as_ref()?;
        let mut action = None;
        // Bulk clean bar
        let (n_sel, sel_size) = d
            .recs
            .iter()
            .zip(&self.checked)
            .filter(|(_, &c)| c)
            .fold((0usize, 0u64), |(n, s), (r, _)| (n + 1, s + r.size));
        let n_cleanable = d.recs.iter().filter(|r| bulk_cleanable(r)).count();
        if n_cleanable > 0 {
            egui::Frame::group(ui.style()).fill(ui.visuals().faint_bg_color).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let text_color = if ui.visuals().dark_mode { Color32::BLACK } else { Color32::WHITE };
                    let label = RichText::new(trf("Clean {0} selected junk folders ({1})", &[&n_sel, &fmt_size(sel_size)]))
                        .strong()
                        .color(text_color);
                    let btn = egui::Button::new(label).fill(Category::Junk.color());
                    if ui.add_enabled(!self.busy && n_sel > 0, btn).clicked() {
                        let idxs = self.checked.iter().enumerate().filter(|(_, &c)| c).map(|(i, _)| i).collect();
                        action = Some(Action::Ask(Pending::CleanMany(idxs)));
                    }
                    if ui.link(tr("Select all junk")).clicked() {
                        self.checked = d.recs.iter().map(bulk_cleanable).collect();
                    }
                    if ui.link(tr("Select none")).clicked() {
                        self.checked.iter_mut().for_each(|c| *c = false);
                    }
                    ui.separator();
                    ui.checkbox(&mut self.junk_permanent, tr("Delete permanently"))
                        .on_hover_text(tr("Junk is rebuilt automatically, so it is deleted for good by default. Untick to send it to the Recycle Bin instead (frees no space until you empty it)."));
                });
            });
        }
        ui.add_space(4.0);
        let q = self.search.to_lowercase();
        let rows: Vec<usize> = d
            .recs
            .iter()
            .enumerate()
            .filter(|(_, r)| self.show_cat[r.cat as usize])
            .filter(|(_, r)| q.is_empty() || r.path.to_lowercase().contains(&q) || r.label.text().to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
        let max = rows.iter().map(|&i| d.recs[i].size).max().unwrap_or(1).max(1);
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(24.0))
            .column(Column::exact(100.0))
            .column(Column::exact(80.0))
            .column(Column::exact(110.0))
            .column(Column::initial(250.0).at_least(120.0).clip(true))
            .column(Column::remainder().at_least(150.0).clip(true))
            .header(22.0, |mut h| {
                for t in ["", tr("Priority"), tr("Size"), "", tr("What it is"), tr("Location")] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(24.0, rows.len(), |mut row| {
                    let i = rows[row.index()];
                    let r = &d.recs[i];
                    let sel = self.sel_rec == Some(i);
                    row.col(|ui| {
                        if bulk_cleanable(r) {
                            if let Some(c) = self.checked.get_mut(i) {
                                ui.checkbox(c, "").on_hover_text(tr("Include in bulk clean"));
                            }
                        }
                    });
                    row.col(|ui| badge(ui, r.cat));
                    row.col(|ui| {
                        ui.label(RichText::new(fmt_size(r.size)).monospace());
                    });
                    row.col(|ui| size_bar(ui, r.size as f32 / max as f32, r.cat.color()));
                    row.col(|ui| {
                        truncate(ui);
                        if ui.selectable_label(sel, r.label.text()).clicked() {
                            clicked = Some(i);
                        }
                    });
                    row.col(|ui| {
                        truncate(ui);
                        if ui.selectable_label(sel, RichText::new(&r.path).weak()).clicked() {
                            clicked = Some(i);
                        }
                    });
                });
            });
        if clicked.is_some() {
            self.sel_rec = clicked;
        }
        action
    }

    fn tree_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let (mut nav, mut segs, path) = breadcrumb(ui, d, &self.tree_path);
        let node = scanner::node_at(&d.root, &self.tree_path);
        ui.label(
            RichText::new(trf("{0}  -  {1} in {2} files. Double-click a folder to open it.", &[&path, &fmt_size(node.size), &node.files])).weak(),
        );
        ui.add_space(4.0);

        let own = node.own_files_size();
        let n_rows = node.children.len() + usize::from(own > 0);
        let max = node.size.max(1);
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(340.0).at_least(150.0).clip(true))
            .column(Column::exact(80.0))
            .column(Column::exact(150.0))
            .column(Column::exact(90.0))
            .column(Column::remainder().at_least(150.0).clip(true))
            .header(22.0, |mut h| {
                for t in [tr("Name"), tr("Size"), tr("Share of folder"), tr("Files"), tr("Priority")] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(24.0, n_rows, |mut row| {
                    let i = row.index();
                    let Some(c) = node.children.get(i) else {
                        row.col(|ui| {
                            ui.label(RichText::new(tr("(files directly in this folder)")).italics().weak());
                        });
                        row.col(|ui| {
                            ui.label(RichText::new(fmt_size(own)).monospace());
                        });
                        row.col(|ui| size_bar(ui, own as f32 / max as f32, Color32::GRAY));
                        row.col(|_| {});
                        row.col(|_| {});
                        return;
                    };
                    segs.push(c.name.to_lowercase());
                    let m = rules::effective(&segs);
                    segs.pop();
                    let color = m.as_ref().map_or(Color32::GRAY, |m| m.cat.color());
                    row.col(|ui| {
                        truncate(ui);
                        let text = if c.denied {
                            RichText::new(trf("[locked] {0}", &[&c.name])).weak()
                        } else {
                            RichText::new(trf("[dir] {0}", &[&c.name]))
                        };
                        let r = ui.selectable_label(self.sel_tree == Some(i), text);
                        if r.double_clicked() && !c.children.is_empty() {
                            let mut p = self.tree_path.clone();
                            p.push(i);
                            nav = Some(p);
                        } else if r.clicked() {
                            clicked = Some(i);
                        }
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(fmt_size(c.size)).monospace());
                    });
                    row.col(|ui| {
                        size_bar(ui, c.size as f32 / max as f32, color);
                        ui.label(format!("{:.0}%", c.size as f64 * 100.0 / max as f64));
                    });
                    row.col(|ui| {
                        ui.label(c.files.to_string());
                    });
                    row.col(|ui| {
                        truncate(ui);
                        match &m {
                            Some(m) => {
                                badge(ui, m.cat);
                                ui.label(RichText::new(m.label.text()).weak());
                            }
                            None => {
                                ui.label(RichText::new("-").weak());
                            }
                        }
                    });
                });
            });
        if let Some(n) = nav {
            self.tree_path = n;
            self.sel_tree = None;
        } else if clicked.is_some() {
            self.sel_tree = clicked;
        }
        None
    }

    fn map_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let (mut nav, segs, path) = breadcrumb(ui, d, &self.tree_path);
        let node = scanner::node_at(&d.root, &self.tree_path);
        ui.label(RichText::new(trf("{0}  -  {1}. Each block is a folder, sized by the space it uses. Click to select, double-click to open.", &[&path, &fmt_size(node.size)])).weak());
        ui.add_space(4.0);

        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
        let painter = ui.painter_at(rect);
        let dark = ui.visuals().dark_mode;
        let gap = if dark { Color32::from_gray(20) } else { Color32::WHITE };
        painter.rect_filled(rect, 0.0, gap);
        let hover = resp.hover_pos();
        let mut hovered: Option<(usize, String, u64, Option<rules::Match>)> = None;

        let own = node.own_files_size();
        let mut items: Vec<(usize, f64)> = node.children.iter().enumerate().filter(|(_, c)| c.size > 0).map(|(i, c)| (i, c.size as f64)).collect();
        if own > 0 {
            items.push((usize::MAX, own as f64));
            items.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        for (ci, r) in squarify(&items, rect.shrink(1.0)) {
            if r.width() < 1.0 || r.height() < 1.0 {
                continue;
            }
            let block = r.shrink(1.0);
            if ci == usize::MAX {
                painter.rect_filled(block, 2.0, Color32::from_gray(if dark { 70 } else { 170 }));
                map_label(&painter, block, tr("(files directly in this folder)"), own);
                if hover.is_some_and(|p| block.contains(p)) {
                    hovered = Some((ci, tr("(files directly in this folder)").to_string(), own, None));
                }
                continue;
            }
            let c = &node.children[ci];
            let mut s = segs.clone();
            s.push(c.name.to_lowercase());
            let m = rules::effective(&s);
            paint_block(&painter, c, block, &mut s, Color32::from_gray(120), 0, dark);
            if self.sel_tree == Some(ci) {
                painter.rect_stroke(block, 2.0, egui::Stroke::new(3.0_f32, if dark { Color32::WHITE } else { Color32::BLACK }));
            }
            if hover.is_some_and(|p| block.contains(p)) {
                painter.rect_stroke(block, 2.0, egui::Stroke::new(1.5_f32, if dark { Color32::from_gray(230) } else { Color32::from_gray(30) }));
                hovered = Some((ci, c.name.clone(), c.size, m));
            }
        }

        if let Some((ci, name, size, m)) = &hovered {
            let resp = resp.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(name);
                ui.label(fmt_size(*size));
                if let Some(m) = m {
                    ui.label(RichText::new(trf("Priority {0} - {1}", &[&m.cat.priority(), &m.cat.name()])).color(m.cat.color()));
                    ui.label(m.label.text());
                }
            });
            if resp.double_clicked() && *ci != usize::MAX && !node.children[*ci].children.is_empty() {
                let mut p = self.tree_path.clone();
                p.push(*ci);
                nav = Some(p);
            } else if resp.clicked() && *ci != usize::MAX {
                self.sel_tree = Some(*ci);
            }
        }
        if let Some(n) = nav {
            self.tree_path = n;
            self.sel_tree = None;
        }
        None
    }

    fn files_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        ui.label(RichText::new(trf("Files of {0} or more, largest first.", &[&fmt_size(scanner::BIG_FILE_MIN)])).weak());
        ui.add_space(4.0);
        let rows: Vec<usize> = (0..d.files.len()).filter(|&i| self.show_cat[d.files[i].cat as usize]).collect();
        let max = d.files.first().map_or(1, |f| f.size).max(1);
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(100.0))
            .column(Column::exact(80.0))
            .column(Column::exact(110.0))
            .column(Column::remainder().at_least(200.0).clip(true))
            .header(22.0, |mut h| {
                for t in [tr("Priority"), tr("Size"), "", tr("File")] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(24.0, rows.len(), |mut row| {
                    let i = rows[row.index()];
                    let f = &d.files[i];
                    row.col(|ui| badge(ui, f.cat));
                    row.col(|ui| {
                        ui.label(RichText::new(fmt_size(f.size)).monospace());
                    });
                    row.col(|ui| size_bar(ui, f.size as f32 / max as f32, f.cat.color()));
                    row.col(|ui| {
                        truncate(ui);
                        if ui.selectable_label(self.sel_file == Some(i), &f.path).clicked() {
                            clicked = Some(i);
                        }
                    });
                });
            });
        if clicked.is_some() {
            self.sel_file = clicked;
        }
        None
    }

    fn details_panel(&mut self, ctx: &egui::Context) -> Option<Action> {
        self.data.as_ref()?;
        let mut action = None;
        egui::SidePanel::right("details").resizable(true).default_width(370.0).min_width(280.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                action = match self.tab {
                    Tab::Recs => self.rec_details(ui),
                    Tab::Tree | Tab::Map => self.tree_details(ui),
                    Tab::Files => self.file_details(ui),
                };
            });
        });
        action
    }

    fn rec_details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let Some(i) = self.sel_rec else {
            ui.heading(tr("Details"));
            ui.label(tr("Select an item in the list to see what it is and what you can do with it."));
            ui.add_space(10.0);
            legend(ui);
            return None;
        };
        let r = &d.recs[i];
        let mut act = None;
        ui.heading(r.label.text());
        category_header(ui, r.cat);
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(r.size)).size(22.0).strong());
        if r.full > r.size {
            ui.label(RichText::new(trf("Whole folder is {0}; items inside it are listed separately.", &[&fmt_size(r.full)])).weak());
        }
        ui.label(RichText::new(&r.path).monospace());
        ui.separator();
        ui.label(tr(r.note));
        let entry = r.uninstall.and_then(|u| self.uninstall.get(u));
        if let Some(e) = entry {
            ui.label(RichText::new(trf("Registered program: {0}", &[&e.name])).weak());
        }
        ui.separator();
        ui.label(RichText::new(tr("Actions")).strong());
        if ui.button(tr("Open in Explorer")).clicked() {
            act = Some(Action::Explorer(r.path.clone(), false));
        }
        match (r.cat, r.special) {
            (Category::Junk, Special::None) => {
                ui.checkbox(&mut self.junk_permanent, tr("Delete permanently (frees space right away)"));
                if !self.junk_permanent {
                    ui.label(RichText::new(tr("Items go to the Recycle Bin; the space is freed when you empty it.")).small().weak());
                }
                if ui.add_enabled(!self.busy, egui::Button::new(RichText::new(tr("Clean contents...")).color(r.cat.color()))).clicked() {
                    act = Some(Action::Ask(Pending::Clean(i)));
                }
            }
            (_, Special::Run(command)) => {
                if ui.add_enabled(!self.busy, egui::Button::new(RichText::new(tr("Clean with system tool...")).color(r.cat.color()))).clicked() {
                    act = Some(Action::Ask(Pending::RunCommand(i)));
                }
                ui.label(RichText::new(trf("Runs '{0}' as administrator; your system asks for your password.", &[&command])).small().weak());
            }
            (_, Special::EmptyRecycleBin) => {
                if ui.add_enabled(!self.busy, egui::Button::new(RichText::new(tr("Empty Recycle Bin...")).color(r.cat.color()))).clicked() {
                    act = Some(Action::Ask(Pending::EmptyBin(i)));
                }
            }
            (_, Special::DiskCleanup) => {
                if ui.button(tr("Open Disk Cleanup")).clicked() {
                    act = Some(Action::DiskCleanup);
                }
                ui.label(RichText::new(tr("In Disk Cleanup, click 'Clean up system files' and tick the matching entry.")).small().weak());
            }
            (Category::NonEssential | Category::OtherProgram, _) if self.steam_ids.get(i).copied().flatten().is_some() => {
                if ui.button(RichText::new(tr("Uninstall in Steam...")).color(r.cat.color())).clicked() {
                    if let Some(Some(id)) = self.steam_ids.get(i) {
                        platform::open_url(&format!("steam://uninstall/{id}"));
                    }
                }
                ui.label(RichText::new(tr("Opens Steam's own uninstall dialog for this game.")).small().weak());
            }
            (Category::NonEssential | Category::OtherProgram, _) => match entry {
                Some(e) => {
                    if ui.button(RichText::new(trf("Uninstall {0}...", &[&e.name])).color(r.cat.color())).clicked() {
                        act = Some(Action::Ask(Pending::Uninstall(i)));
                    }
                }
                None => {
                    if ui.button(tr("Open Installed apps (Settings)")).clicked() {
                        act = Some(Action::InstalledApps);
                    }
                }
            },
            (Category::Personal, _) => {
                ui.label(RichText::new(tr("Personal files are never deleted in bulk. Open the folder and decide yourself.")).weak());
            }
            (Category::System, _) => {
                ui.label(RichText::new(tr("Don't delete this manually.")).color(Color32::from_rgb(220, 70, 60)));
            }
        }
        if ui.button(tr("Show in folder explorer")).clicked() {
            act = Some(Action::ShowInTree(r.path.clone()));
        }
        act
    }

    fn tree_details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let mut node = &d.root;
        let mut path = d.root_path.clone();
        let mut idx = self.tree_path.clone();
        if let Some(s) = self.sel_tree {
            idx.push(s);
        }
        for &i in &idx {
            node = &node.children[i];
            path = analysis::join(&path, &node.name);
        }
        let segs = rel_segs(&d.root_path, &path);
        let m = rules::effective(&segs);
        let mut act = None;
        ui.heading(if idx.is_empty() { d.root_path.as_str() } else { node.name.as_str() });
        if let Some(m) = &m {
            category_header(ui, m.cat);
            ui.label(RichText::new(m.label.text()).strong());
        }
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(node.size)).size(22.0).strong());
        ui.label(trf("{0} files, {1} subfolders", &[&node.files, &node.children.len()]));
        if node.denied {
            ui.label(RichText::new(tr("This folder couldn't be read (access denied). Run as administrator to include it.")).color(Color32::from_rgb(220, 70, 60)));
        }
        ui.label(RichText::new(&path).monospace());
        if let Some(m) = &m {
            ui.separator();
            ui.label(tr(m.note));
        }
        ui.separator();
        if ui.button(tr("Open in Explorer")).clicked() {
            act = Some(Action::Explorer(path.clone(), false));
        }
        let lower = path.to_lowercase();
        if let Some(ri) = d.recs.iter().position(|r| r.path.to_lowercase() == lower) {
            if ui.button(tr("Show in cleanup list")).clicked() {
                act = Some(Action::ShowInList(ri));
            }
        }
        act
    }

    fn file_details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let Some(i) = self.sel_file else {
            ui.heading(tr("Details"));
            ui.label(tr("Select a file to see details."));
            return None;
        };
        let f = &d.files[i];
        let mut act = None;
        ui.heading(f.path.rsplit(SEP).next().unwrap_or(&f.path));
        category_header(ui, f.cat);
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(f.size)).size(22.0).strong());
        ui.label(RichText::new(&f.path).monospace());
        ui.separator();
        ui.label(f.note_text());
        ui.separator();
        if ui.button(tr("Show in Explorer")).clicked() {
            act = Some(Action::Explorer(f.path.clone(), true));
        }
        if f.cat != Category::System {
            ui.checkbox(&mut self.file_permanent, tr("Delete permanently (frees space right away)"));
            if !self.file_permanent {
                ui.label(RichText::new(tr("The file goes to the Recycle Bin; the space is freed when you empty it.")).small().weak());
            }
            if ui.add_enabled(!self.busy, egui::Button::new(tr("Delete file..."))).clicked() {
                act = Some(Action::Ask(Pending::DeleteFile(i)));
            }
        }
        act
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let (Some(p), Some(d)) = (&self.pending, &self.data) else { return };
        let how_of = |permanent: bool| {
            if permanent {
                tr("PERMANENTLY deleted. This cannot be undone.")
            } else {
                tr("moved to the Recycle Bin.")
            }
        };
        let how = how_of(self.junk_permanent);
        let (title, text, ok) = match p {
            Pending::Clean(i) => {
                let r = &d.recs[*i];
                (
                    tr("Clean folder contents?"),
                    trf("Everything inside\n{0}\n({1}) will be {2}\nThe folder itself is kept. Files in use are skipped.", &[&r.path, &fmt_size(r.size), &how]),
                    tr("Clean"),
                )
            }
            Pending::CleanMany(v) => {
                let total: u64 = v.iter().map(|&i| d.recs[i].size).sum();
                let mut list: String = v.iter().take(8).map(|&i| format!("  - {} ({})\n", d.recs[i].label.text(), fmt_size(d.recs[i].size))).collect();
                if v.len() > 8 {
                    list += &trf("  ... and {0} more\n", &[&(v.len() - 8)]);
                }
                (
                    tr("Clean selected junk?"),
                    trf(
                        "The contents of {0} junk folders ({1}) will be {2}\n\n{3}\nThe folders themselves are kept. Files in use are skipped.",
                        &[&v.len(), &fmt_size(total), &how, &list],
                    ),
                    tr("Clean all"),
                )
            }
            Pending::EmptyBin(i) => (
                tr("Empty the Recycle Bin?"),
                trf("All items in the Recycle Bin on {0} ({1}) will be permanently deleted. This cannot be undone.", &[&d.root_path, &fmt_size(d.recs[*i].size)]),
                tr("Empty Recycle Bin"),
            ),
            Pending::RunCommand(i) => {
                let r = &d.recs[*i];
                let command = match r.special {
                    Special::Run(c) => c,
                    _ => "",
                };
                (
                    tr("Run system cleanup?"),
                    trf("{0}\n({1}) will be cleaned with this command, run as administrator:\n{2}\nYour system asks for your password first.", &[&r.path, &fmt_size(r.size), &command]),
                    tr("Run"),
                )
            }
            Pending::Uninstall(i) => {
                let name = d.recs[*i].uninstall.and_then(|u| self.uninstall.get(u)).map_or(tr("this program"), |e| e.name.as_str());
                (
                    tr("Uninstall program?"),
                    trf("This starts the official uninstaller of\n{0}\nFollow its steps to remove the program.", &[&name]),
                    tr("Start uninstaller"),
                )
            }
            Pending::DeleteFile(i) => {
                let f = &d.files[*i];
                (tr("Delete file?"), trf("{0}\n({1}) will be {2}", &[&f.path, &fmt_size(f.size), &how_of(self.file_permanent)]), tr("Delete"))
            }
        };
        let mut decision = None;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(text);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(ok).strong().color(Color32::from_rgb(220, 90, 60))).clicked() {
                        decision = Some(true);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        match decision {
            Some(true) => {
                if let Some(p) = self.pending.take() {
                    self.execute(p, ctx);
                }
            }
            Some(false) => self.pending = None,
            None => {}
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        rules::set_light(!ctx.style().visuals.dark_mode);
        self.poll();
        self.auto_update_check(ctx);
        if std::mem::take(&mut self.autoscan) {
            self.start_scan(ctx);
        }
        if self.scanning || self.busy {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        self.top_panel(ctx);
        let a1 = self.details_panel(ctx);
        let a2 = self.central(ctx);
        for a in [a1, a2].into_iter().flatten() {
            self.apply(a);
        }
        self.confirm_window(ctx);
        self.about_window(ctx);
    }
}

// ---------------------------------------------------------------------------

/// Breadcrumb bar for the folder views. Returns the path the user clicked
/// (if any), the lowercase segments of the current folder and its full path.
fn breadcrumb(ui: &mut egui::Ui, d: &ScanOutput, tree_path: &[usize]) -> (Option<Vec<usize>>, Vec<String>, String) {
    let mut nav = None;
    let mut segs = Vec::new();
    let mut path = d.root_path.clone();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!tree_path.is_empty(), egui::Button::new(tr("Up"))).clicked() {
            nav = Some(tree_path[..tree_path.len() - 1].to_vec());
        }
        ui.separator();
        if ui.button(&d.root_path).clicked() {
            nav = Some(Vec::new());
        }
        let mut n = &d.root;
        for (k, &i) in tree_path.iter().enumerate() {
            n = &n.children[i];
            segs.push(n.name.to_lowercase());
            path = analysis::join(&path, &n.name);
            ui.label(">");
            if ui.button(&n.name).clicked() {
                nav = Some(tree_path[..=k].to_vec());
            }
        }
    });
    (nav, segs, path)
}

/// Squarified treemap layout (Bruls et al.): splits `rect` into one
/// rectangle per item, area proportional to its value, as square as possible.
/// `items` must be sorted largest first.
fn squarify(items: &[(usize, f64)], rect: egui::Rect) -> Vec<(usize, egui::Rect)> {
    let total: f64 = items.iter().map(|i| i.1).sum();
    if total <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Vec::new();
    }
    let scale = (rect.width() as f64 * rect.height() as f64) / total;
    let areas: Vec<f64> = items.iter().map(|i| i.1 * scale).collect();
    let worst = |row: &[f64], side: f64| {
        let s: f64 = row.iter().sum();
        let (mx, mn) = row.iter().fold((0f64, f64::MAX), |(a, b), &x| (a.max(x), b.min(x)));
        (side * side * mx / (s * s)).max(s * s / (side * side * mn))
    };
    let mut out = Vec::with_capacity(items.len());
    let mut r = rect;
    let mut i = 0;
    while i < items.len() {
        let horizontal = r.width() >= r.height(); // lay the row as a column on the left
        let side = if horizontal { r.height() } else { r.width() } as f64;
        let mut end = i + 1;
        let mut best = worst(&areas[i..end], side);
        while end < items.len() {
            let w = worst(&areas[i..end + 1], side);
            if w > best {
                break;
            }
            best = w;
            end += 1;
        }
        let row_sum: f64 = areas[i..end].iter().sum();
        let thick = (row_sum / side) as f32;
        let mut pos = if horizontal { r.top() } else { r.left() };
        for k in i..end {
            let len = (areas[k] / thick as f64) as f32;
            let cell = if horizontal {
                egui::Rect::from_min_size(egui::pos2(r.left(), pos), egui::vec2(thick, len))
            } else {
                egui::Rect::from_min_size(egui::pos2(pos, r.top()), egui::vec2(len, thick))
            };
            out.push((items[k].0, cell));
            pos += len;
        }
        if horizontal {
            r.min.x += thick;
        } else {
            r.min.y += thick;
        }
        i = end;
    }
    out
}

/// Paints one treemap block and, while there is room, its subfolders inside
/// it (up to 6 levels). Each block takes the colour of its cleanup category,
/// or of the nearest categorised parent.
fn paint_block(p: &egui::Painter, n: &DirNode, rect: egui::Rect, segs: &mut Vec<String>, inherited: Color32, depth: u32, dark: bool) {
    let color = rules::effective(segs).map_or(inherited, |m| m.cat.color());
    let nest = depth < 6 && !n.children.is_empty() && rect.width() > 16.0 && rect.height() > 16.0;
    if !nest {
        p.rect_filled(rect, 1.0, color.gamma_multiply(if dark { 0.85 } else { 0.9 }));
        map_label(p, rect, &n.name, n.size);
        return;
    }
    p.rect_filled(rect, 1.0, color.gamma_multiply(if dark { 0.3 } else { 0.45 }));
    let header = if rect.height() > 40.0 && rect.width() > 50.0 { 17.0 } else { 0.0 };
    if header > 0.0 {
        map_label(p, egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), header + 1.0)), &n.name, n.size);
    }
    let inner = egui::Rect::from_min_max(rect.min + egui::vec2(2.0, header + 2.0), rect.max - egui::vec2(2.0, 2.0));
    let mut items: Vec<(usize, f64)> = n.children.iter().enumerate().filter(|(_, c)| c.size > 0).map(|(i, c)| (i, c.size as f64)).collect();
    let own = n.own_files_size();
    if own > 0 {
        items.push((usize::MAX, own as f64));
        items.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    for (ci, r) in squarify(&items, inner) {
        let r = r.shrink(0.5);
        if r.width() < 1.0 || r.height() < 1.0 {
            continue;
        }
        if ci == usize::MAX {
            p.rect_filled(r, 1.0, color.gamma_multiply(0.55));
            continue;
        }
        let c = &n.children[ci];
        segs.push(c.name.to_lowercase());
        paint_block(p, c, r, segs, color, depth + 1, dark);
        segs.pop();
    }
}

/// "name  size" in white with a dark shadow, clipped to the block.
fn map_label(painter: &egui::Painter, rect: egui::Rect, name: &str, size: u64) {
    if rect.width() < 40.0 || rect.height() < 16.0 {
        return;
    }
    let p = painter.with_clip_rect(rect.shrink(2.0).intersect(painter.clip_rect()));
    let pos = rect.min + egui::vec2(4.0, 2.0);
    let text = format!("{name}  {}", fmt_size(size));
    let font = egui::FontId::proportional(13.0);
    p.text(pos + egui::vec2(1.0, 1.0), Align2::LEFT_TOP, &text, font.clone(), Color32::from_black_alpha(200));
    p.text(pos, Align2::LEFT_TOP, &text, font, Color32::WHITE);
}

/// Junk folders that can be emptied in one go (not the Recycle Bin or Disk Cleanup items).
fn bulk_cleanable(r: &Rec) -> bool {
    r.cat == Category::Junk && r.special == Special::None && r.size > 0
}

fn truncate(ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

fn badge(ui: &mut egui::Ui, cat: Category) {
    ui.label(RichText::new(format!("P{} {}", cat.priority(), cat.short())).color(cat.color()).strong());
}

fn category_header(ui: &mut egui::Ui, cat: Category) {
    ui.label(RichText::new(trf("Priority {0} - {1}", &[&cat.priority(), &cat.name()])).color(cat.color()).strong());
    ui.label(RichText::new(cat.description()).weak());
}

fn size_bar(ui: &mut egui::Ui, frac: f32, color: Color32) {
    let w = ui.available_width().clamp(20.0, 100.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 10.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    let mut fill = rect;
    fill.set_width((w * frac.clamp(0.0, 1.0)).max(1.0));
    ui.painter().rect_filled(fill, 3.0, color);
}

/// The drive usage bar: large text with the used amount in red, the free
/// amount in green and the total in the main text colour, each outlined so it
/// stays readable on top of the bar.
fn disk_bar(ui: &mut egui::Ui, used: u64, total: u64, free: u64) {
    let dark = ui.visuals().dark_mode;
    let (base, halo) = if dark { (Color32::WHITE, Color32::BLACK) } else { (Color32::BLACK, Color32::WHITE) };
    let red = if dark { Color32::from_rgb(255, 90, 80) } else { Color32::from_rgb(200, 25, 25) };
    let green = if dark { Color32::from_rgb(70, 230, 120) } else { Color32::from_rgb(10, 140, 55) };
    let font = egui::FontId::proportional(18.0);

    // Split the translated template on its {0}/{1}/{2} placeholders so each
    // value can get its own colour in any language.
    let values = [(fmt_size(used), red), (fmt_size(total), base), (fmt_size(free), green)];
    let mut job = egui::text::LayoutJob::default();
    let mut rest = tr("{0} used of {1}  -  {2} free");
    while let Some(start) = rest.find('{') {
        let idx = rest[start..].find('}').and_then(|end| rest[start + 1..start + end].parse::<usize>().ok().map(|i| (i, start + end + 1)));
        let Some((i, after)) = idx.filter(|(i, _)| *i < values.len()) else { break };
        job.append(&rest[..start], 0.0, egui::TextFormat::simple(font.clone(), base));
        job.append(&values[i].0, 0.0, egui::TextFormat { font_id: font.clone(), color: values[i].1, ..Default::default() });
        rest = &rest[after..];
    }
    job.append(rest, 0.0, egui::TextFormat::simple(font.clone(), base));

    let galley = ui.fonts(|f| f.layout_job(job));
    let height = galley.size().y + 10.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    let painter = ui.painter();
    let rounding = height / 2.0;
    painter.rect_filled(rect, rounding, ui.visuals().extreme_bg_color);
    let mut fill = rect;
    fill.set_width((rect.width() * used as f32 / total.max(1) as f32).max(height));
    painter.rect_filled(fill, rounding, ui.visuals().selection.bg_fill);

    let pos = egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
    for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        painter.galley_with_override_text_color(pos + egui::vec2(dx, dy), galley.clone(), halo);
    }
    painter.galley(pos, galley, base);
}

fn legend(ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Priority levels")).strong());
    for cat in Category::ALL {
        ui.label(RichText::new(format!("P{} {} - {}", cat.priority(), cat.short(), cat.name())).color(cat.color()));
        ui.label(RichText::new(cat.description()).small().weak());
        ui.add_space(2.0);
    }
}
