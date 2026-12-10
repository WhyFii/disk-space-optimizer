#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod rules;
mod scanner;
mod winutil;

use analysis::{fmt_size, rel_segs, FileRec, Rec};
use eframe::egui::{self, Align, Align2, Color32, Layout, RichText};
use egui_extras::{Column, TableBuilder};
use rules::{Category, Special};
use scanner::{DirNode, Progress};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winutil::{CleanReport, UninstallEntry};

fn main() -> eframe::Result<()> {
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get() * 2).max(8);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(16 * 1024 * 1024)
        .build_global();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Disk Space Optimizer")
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("Disk Space Optimizer", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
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
}

enum Msg {
    Scan(Box<ScanOutput>),
    Cleaned { path: String, report: CleanReport, node: DirNode, permanent: bool, bin: bool },
    FileDeleted { path: String, size: u64, result: Result<(), String>, permanent: bool },
    Uninstall(Vec<UninstallEntry>),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Recs,
    Tree,
    Files,
}

enum Pending {
    Clean(usize),
    EmptyBin(usize),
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
    drives: Vec<String>,
    drive: String,
    disk: Option<(u64, u64)>,
    admin: bool,
    progress: Arc<Progress>,
    scanning: bool,
    scan_started: Instant,
    data: Option<ScanOutput>,
    uninstall: Vec<UninstallEntry>,
    tab: Tab,
    sel_rec: Option<usize>,
    sel_file: Option<usize>,
    sel_tree: Option<usize>,
    tree_path: Vec<usize>,
    show_cat: [bool; 5],
    search: String,
    permanent: bool,
    pending: Option<Pending>,
    busy: bool,
    status: String,
    /// Start a scan on the first frame (`--scan` command-line flag).
    autoscan: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let (tx, rx) = channel();
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Uninstall(winutil::read_uninstall_entries()));
            });
        }
        let drives = winutil::list_drives();
        let drive = if drives.iter().any(|d| d == "C:\\") { "C:\\".to_string() } else { drives.first().cloned().unwrap_or_else(|| "C:\\".into()) };
        Self {
            tx,
            rx,
            disk: winutil::disk_space(&drive),
            drives,
            drive,
            admin: winutil::is_admin(),
            progress: Arc::new(Progress::default()),
            scanning: false,
            scan_started: Instant::now(),
            data: None,
            uninstall: Vec::new(),
            tab: Tab::Recs,
            sel_rec: None,
            sel_file: None,
            sel_tree: None,
            tree_path: Vec::new(),
            show_cat: [true; 5],
            search: String::new(),
            permanent: false,
            pending: None,
            busy: false,
            status: String::new(),
            autoscan: std::env::args().any(|a| a == "--scan"),
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        self.progress = Arc::new(Progress::default());
        self.scanning = true;
        self.scan_started = Instant::now();
        self.data = None;
        self.sel_rec = None;
        self.sel_file = None;
        self.sel_tree = None;
        self.tree_path.clear();
        self.status.clear();
        self.disk = winutil::disk_space(&self.drive);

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
            };
            let _ = tx.send(Msg::Scan(Box::new(out)));
            ctx.request_repaint();
        });
    }

    fn attach_uninstall(&mut self) {
        if let Some(d) = &mut self.data {
            for r in &mut d.recs {
                if matches!(r.cat, Category::NonEssential | Category::OtherProgram) {
                    r.uninstall = winutil::match_uninstall(&self.uninstall, &r.path);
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
                Msg::Scan(out) => {
                    self.scanning = false;
                    let mut s = format!("Scan finished in {:.1}s.", out.elapsed.as_secs_f32());
                    if out.cancelled {
                        s = "Scan cancelled - results are partial.".into();
                    }
                    if out.denied > 0 {
                        s += &format!(" {} folders couldn't be read", out.denied);
                        s += if self.admin { "." } else { " (restart as administrator to include them)." };
                    }
                    self.status = s;
                    self.data = Some(*out);
                    self.attach_uninstall();
                    self.disk = winutil::disk_space(&self.drive);
                }
                Msg::Cleaned { path, report, node, permanent, bin } => {
                    self.busy = false;
                    let freed = self.replace_node(&path, node);
                    self.status = if bin {
                        match report.first_error {
                            None => format!("Recycle Bin emptied - freed {}.", fmt_size(freed)),
                            Some(e) => format!("Could not empty the Recycle Bin: {e}"),
                        }
                    } else {
                        let mut s = format!("Removed {} from {} ({} items", fmt_size(freed), path, report.removed);
                        if report.failed > 0 {
                            s += &format!(", {} skipped - in use or need administrator", report.failed);
                        }
                        s += ").";
                        if !permanent && freed > 0 {
                            s += " Items are in the Recycle Bin: empty it to actually free the space.";
                        }
                        s
                    };
                    self.disk = winutil::disk_space(&self.drive);
                }
                Msg::FileDeleted { path, size, result, permanent } => {
                    self.busy = false;
                    match result {
                        Ok(()) => {
                            self.remove_file_from_data(&path, size);
                            self.status = format!("Deleted {path} ({}).", fmt_size(size));
                            if !permanent {
                                self.status += " It is in the Recycle Bin until you empty it.";
                            }
                        }
                        Err(e) => self.status = format!("Couldn't delete {path}: {e}"),
                    }
                    self.disk = winutil::disk_space(&self.drive);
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
        let prefix = format!("{}\\", path.to_lowercase());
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
            .filter(|r| lower.starts_with(&format!("{}\\", r.path.to_lowercase())))
            .max_by_key(|r| r.path.len())
        {
            r.size = r.size.saturating_sub(size);
            r.full = r.full.saturating_sub(size);
        }
    }

    fn execute(&mut self, p: Pending, ctx: &egui::Context) {
        let Some(d) = &self.data else { return };
        match p {
            Pending::Clean(i) | Pending::EmptyBin(i) => {
                let bin = matches!(p, Pending::EmptyBin(_));
                let path = d.recs[i].path.clone();
                let permanent = self.permanent;
                let drive = d.root_path.clone();
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                self.busy = true;
                self.status = if bin { "Emptying Recycle Bin...".into() } else { format!("Cleaning {path}...") };
                std::thread::spawn(move || {
                    let report = if bin {
                        match winutil::empty_recycle_bin(&drive) {
                            Ok(()) => CleanReport::default(),
                            Err(e) => CleanReport { first_error: Some(e), ..Default::default() },
                        }
                    } else {
                        winutil::clean_contents(Path::new(&path), permanent)
                    };
                    let (node, _) = scanner::scan(Path::new(&path), String::new(), &Progress::default());
                    let _ = tx.send(Msg::Cleaned { path, report, node, permanent, bin });
                    ctx.request_repaint();
                });
            }
            Pending::Uninstall(i) => {
                if let Some(u) = d.recs[i].uninstall.and_then(|u| self.uninstall.get(u)) {
                    self.status = match winutil::run_uninstaller(&u.command) {
                        Ok(()) => format!("Started the uninstaller for {}. Rescan when it's finished to update the sizes.", u.name),
                        Err(e) => format!("Couldn't start the uninstaller: {e}"),
                    };
                }
            }
            Pending::DeleteFile(i) => {
                let f = &d.files[i];
                let (path, size, permanent) = (f.path.clone(), f.size, self.permanent);
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                self.busy = true;
                std::thread::spawn(move || {
                    let result = winutil::delete_file(Path::new(&path), permanent);
                    let _ = tx.send(Msg::FileDeleted { path, size, result, permanent });
                    ctx.request_repaint();
                });
            }
        }
    }

    fn apply(&mut self, a: Action) {
        match a {
            Action::Explorer(p, select) => winutil::open_in_explorer(&p, select),
            Action::Ask(p) => self.pending = Some(p),
            Action::DiskCleanup => winutil::open_disk_cleanup(&self.drive),
            Action::InstalledApps => winutil::open_installed_apps(),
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
            ui.horizontal(|ui| {
                ui.heading(RichText::new("Disk Space Optimizer").strong());
                ui.separator();
                ui.label("Drive:");
                let before = self.drive.clone();
                ui.add_enabled_ui(!self.scanning, |ui| {
                    egui::ComboBox::from_id_salt("drive").selected_text(&self.drive).show_ui(ui, |ui| {
                        for d in &self.drives {
                            ui.selectable_value(&mut self.drive, d.clone(), d);
                        }
                    });
                });
                if self.drive != before {
                    self.disk = winutil::disk_space(&self.drive);
                }
                if self.scanning {
                    if ui.button("Cancel").clicked() {
                        self.progress.cancel.store(true, Relaxed);
                    }
                    ui.spinner();
                } else {
                    let label = if self.data.is_some() { "Rescan" } else { "Scan drive" };
                    let btn = egui::Button::new(RichText::new(label).strong()).fill(Color32::from_rgb(40, 110, 200));
                    if ui.add_enabled(!self.busy, btn).clicked() {
                        self.start_scan(ctx);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.admin {
                        ui.label(RichText::new("Running as administrator").color(Category::Junk.color()));
                    } else if ui
                        .button("Restart as administrator")
                        .on_hover_text("Needed to scan protected folders and clean Windows\\Temp or the Windows Update cache.")
                        .clicked()
                    {
                        if winutil::relaunch_as_admin() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            self.status = "Administrator restart was cancelled.".into();
                        }
                    }
                });
            });

            let used = self.disk.map(|(t, f)| t - f).unwrap_or(0);
            if let Some((total, free)) = self.disk {
                ui.add(
                    egui::ProgressBar::new(used as f32 / total as f32)
                        .text(format!("{} used of {}  -  {} free", fmt_size(used), fmt_size(total), fmt_size(free))),
                );
            }

            if self.scanning {
                let p = &self.progress;
                let bytes = p.bytes.load(Relaxed);
                let frac = if used > 0 { (bytes as f32 / used as f32).min(0.99) } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).animate(true).text(format!(
                    "Scanning... {} files, {} counted, {:.0}s",
                    p.files.load(Relaxed),
                    fmt_size(bytes),
                    self.scan_started.elapsed().as_secs_f32()
                )));
                let cur = p.current.lock().map(|c| c.clone()).unwrap_or_default();
                ui.label(RichText::new(cur).small().weak());
            }

            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).italics());
            }

            if let Some(d) = &self.data {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Show:");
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

    fn central(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.data.is_none() {
                ui.centered_and_justified(|ui| {
                    if self.scanning {
                        ui.label("Scanning the drive. This can take a few minutes on a full disk...");
                    } else {
                        ui.label(RichText::new("Pick a drive and press \"Scan drive\" to see what is using your storage.").size(16.0));
                    }
                });
                return;
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Recs, RichText::new("Cleanup priorities").strong());
                ui.selectable_value(&mut self.tab, Tab::Tree, RichText::new("Folder explorer").strong());
                ui.selectable_value(&mut self.tab, Tab::Files, RichText::new("Largest files").strong());
            });
            ui.separator();
            action = match self.tab {
                Tab::Recs => self.recs_view(ui),
                Tab::Tree => self.tree_view(ui),
                Tab::Files => self.files_view(ui),
            };
        });
        action
    }

    fn recs_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        ui.horizontal(|ui| {
            ui.label("Search:");
            ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(220.0));
            ui.label(RichText::new("Sorted by priority (P1 = delete first), then size. Click a row for details and actions.").weak());
        });
        ui.add_space(4.0);
        let d = self.data.as_ref()?;
        let q = self.search.to_lowercase();
        let rows: Vec<usize> = d
            .recs
            .iter()
            .enumerate()
            .filter(|(_, r)| self.show_cat[r.cat as usize])
            .filter(|(_, r)| q.is_empty() || r.path.to_lowercase().contains(&q) || r.label.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
        let max = rows.iter().map(|&i| d.recs[i].size).max().unwrap_or(1).max(1);
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(100.0))
            .column(Column::exact(80.0))
            .column(Column::exact(110.0))
            .column(Column::initial(250.0).at_least(120.0).clip(true))
            .column(Column::remainder().at_least(150.0).clip(true))
            .header(22.0, |mut h| {
                for t in ["Priority", "Size", "", "What it is", "Location"] {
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
                    row.col(|ui| badge(ui, r.cat));
                    row.col(|ui| {
                        ui.label(RichText::new(fmt_size(r.size)).monospace());
                    });
                    row.col(|ui| size_bar(ui, r.size as f32 / max as f32, r.cat.color()));
                    row.col(|ui| {
                        truncate(ui);
                        if ui.selectable_label(sel, &r.label).clicked() {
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
        None
    }

    fn tree_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let mut nav: Option<Vec<usize>> = None;
        let mut segs: Vec<String> = Vec::new();
        let mut path = d.root_path.clone();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!self.tree_path.is_empty(), egui::Button::new("Up")).clicked() {
                nav = Some(self.tree_path[..self.tree_path.len() - 1].to_vec());
            }
            ui.separator();
            if ui.button(&d.root_path).clicked() {
                nav = Some(Vec::new());
            }
            let mut n = &d.root;
            for (k, &i) in self.tree_path.iter().enumerate() {
                n = &n.children[i];
                segs.push(n.name.to_lowercase());
                path = analysis::join(&path, &n.name);
                ui.label(">");
                if ui.button(&n.name).clicked() {
                    nav = Some(self.tree_path[..=k].to_vec());
                }
            }
        });
        let node = scanner::node_at(&d.root, &self.tree_path);
        ui.label(
            RichText::new(format!("{}  -  {} in {} files. Double-click a folder to open it.", path, fmt_size(node.size), node.files)).weak(),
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
                for t in ["Name", "Size", "Share of folder", "Files", "Priority"] {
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
                            ui.label(RichText::new("(files directly in this folder)").italics().weak());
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
                        let mut text = RichText::new(format!("[dir] {}", c.name));
                        if c.denied {
                            text = RichText::new(format!("[locked] {}", c.name)).weak();
                        }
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
                                ui.label(RichText::new(&m.label).weak());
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

    fn files_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        ui.label(RichText::new(format!("Files of {} or more, largest first.", fmt_size(scanner::BIG_FILE_MIN))).weak());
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
                for t in ["Priority", "Size", "", "File"] {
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
                    Tab::Tree => self.tree_details(ui),
                    Tab::Files => self.file_details(ui),
                };
            });
        });
        action
    }

    fn rec_details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let Some(i) = self.sel_rec else {
            ui.heading("Details");
            ui.label("Select an item in the list to see what it is and what you can do with it.");
            ui.add_space(10.0);
            legend(ui);
            return None;
        };
        let r = &d.recs[i];
        let mut act = None;
        ui.heading(&r.label);
        category_header(ui, r.cat);
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(r.size)).size(22.0).strong());
        if r.full > r.size {
            ui.label(RichText::new(format!("Whole folder is {}; items inside it are listed separately.", fmt_size(r.full))).weak());
        }
        ui.label(RichText::new(&r.path).monospace());
        ui.separator();
        ui.label(&r.note);
        let entry = r.uninstall.and_then(|u| self.uninstall.get(u));
        if let Some(e) = entry {
            ui.label(RichText::new(format!("Registered program: {}", e.name)).weak());
        }
        ui.separator();
        ui.label(RichText::new("Actions").strong());
        if ui.button("Open in Explorer").clicked() {
            act = Some(Action::Explorer(r.path.clone(), false));
        }
        match (r.cat, r.special) {
            (Category::Junk, Special::None) => {
                ui.checkbox(&mut self.permanent, "Delete permanently (frees space right away)");
                if !self.permanent {
                    ui.label(RichText::new("Items go to the Recycle Bin; the space is freed when you empty it.").small().weak());
                }
                if ui.add_enabled(!self.busy, egui::Button::new(RichText::new("Clean contents...").color(r.cat.color()))).clicked() {
                    act = Some(Action::Ask(Pending::Clean(i)));
                }
            }
            (_, Special::EmptyRecycleBin) => {
                if ui.add_enabled(!self.busy, egui::Button::new(RichText::new("Empty Recycle Bin...").color(r.cat.color()))).clicked() {
                    act = Some(Action::Ask(Pending::EmptyBin(i)));
                }
            }
            (_, Special::DiskCleanup) => {
                if ui.button("Open Disk Cleanup").clicked() {
                    act = Some(Action::DiskCleanup);
                }
                ui.label(RichText::new("In Disk Cleanup, click 'Clean up system files' and tick the matching entry.").small().weak());
            }
            (Category::NonEssential | Category::OtherProgram, _) => match entry {
                Some(e) => {
                    if ui.button(RichText::new(format!("Uninstall {}...", e.name)).color(r.cat.color())).clicked() {
                        act = Some(Action::Ask(Pending::Uninstall(i)));
                    }
                }
                None => {
                    if ui.button("Open Installed apps (Settings)").clicked() {
                        act = Some(Action::InstalledApps);
                    }
                }
            },
            (Category::Personal, _) => {
                ui.label(RichText::new("Personal files are never deleted in bulk. Open the folder and decide yourself.").weak());
            }
            (Category::System, _) => {
                ui.label(RichText::new("Don't delete this manually.").color(Color32::from_rgb(230, 90, 80)));
            }
        }
        if ui.button("Show in folder explorer").clicked() {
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
            ui.label(RichText::new(&m.label).strong());
        }
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(node.size)).size(22.0).strong());
        ui.label(format!("{} files, {} subfolders", node.files, node.children.len()));
        if node.denied {
            ui.label(RichText::new("This folder couldn't be read (access denied). Run as administrator to include it.").color(Color32::from_rgb(230, 90, 80)));
        }
        ui.label(RichText::new(&path).monospace());
        if let Some(m) = &m {
            ui.separator();
            ui.label(&m.note);
        }
        ui.separator();
        if ui.button("Open in Explorer").clicked() {
            act = Some(Action::Explorer(path.clone(), false));
        }
        let lower = path.to_lowercase();
        if let Some(ri) = d.recs.iter().position(|r| r.path.to_lowercase() == lower) {
            if ui.button("Show in cleanup list").clicked() {
                act = Some(Action::ShowInList(ri));
            }
        }
        act
    }

    fn file_details(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let d = self.data.as_ref()?;
        let Some(i) = self.sel_file else {
            ui.heading("Details");
            ui.label("Select a file to see details.");
            return None;
        };
        let f = &d.files[i];
        let mut act = None;
        ui.heading(f.path.rsplit('\\').next().unwrap_or(&f.path));
        category_header(ui, f.cat);
        ui.add_space(6.0);
        ui.label(RichText::new(fmt_size(f.size)).size(22.0).strong());
        ui.label(RichText::new(&f.path).monospace());
        ui.separator();
        ui.label(&f.note);
        ui.separator();
        if ui.button("Show in Explorer").clicked() {
            act = Some(Action::Explorer(f.path.clone(), true));
        }
        if f.cat != Category::System {
            ui.checkbox(&mut self.permanent, "Delete permanently (frees space right away)");
            if ui.add_enabled(!self.busy, egui::Button::new("Delete file...")).clicked() {
                act = Some(Action::Ask(Pending::DeleteFile(i)));
            }
        }
        act
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let (Some(p), Some(d)) = (&self.pending, &self.data) else { return };
        let how = if self.permanent { "PERMANENTLY deleted. This cannot be undone." } else { "moved to the Recycle Bin." };
        let (title, text, ok) = match p {
            Pending::Clean(i) => {
                let r = &d.recs[*i];
                (
                    "Clean folder contents?",
                    format!("Everything inside\n{}\n({}) will be {}\nThe folder itself is kept. Files in use are skipped.", r.path, fmt_size(r.size), how),
                    "Clean",
                )
            }
            Pending::EmptyBin(i) => (
                "Empty the Recycle Bin?",
                format!("All items in the Recycle Bin on {} ({}) will be permanently deleted. This cannot be undone.", d.root_path, fmt_size(d.recs[*i].size)),
                "Empty Recycle Bin",
            ),
            Pending::Uninstall(i) => {
                let name = d.recs[*i].uninstall.and_then(|u| self.uninstall.get(u)).map_or("this program", |e| e.name.as_str());
                ("Uninstall program?", format!("This starts the official uninstaller of\n{name}\nFollow its steps to remove the program."), "Start uninstaller")
            }
            Pending::DeleteFile(i) => {
                let f = &d.files[*i];
                ("Delete file?", format!("{}\n({}) will be {}", f.path, fmt_size(f.size), how), "Delete")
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
                    if ui.button(RichText::new(ok).strong().color(Color32::from_rgb(240, 120, 90))).clicked() {
                        decision = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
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
        self.poll();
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
    }
}

// ---------------------------------------------------------------------------

fn truncate(ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

fn badge(ui: &mut egui::Ui, cat: Category) {
    ui.label(RichText::new(format!("P{} {}", cat.priority(), cat.short())).color(cat.color()).strong());
}

fn category_header(ui: &mut egui::Ui, cat: Category) {
    ui.label(RichText::new(format!("Priority {} - {}", cat.priority(), cat.name())).color(cat.color()).strong());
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

fn legend(ui: &mut egui::Ui) {
    ui.label(RichText::new("Priority levels").strong());
    for cat in Category::ALL {
        ui.label(RichText::new(format!("P{} {} - {}", cat.priority(), cat.short(), cat.name())).color(cat.color()));
        ui.label(RichText::new(cat.description()).small().weak());
        ui.add_space(2.0);
    }
}
