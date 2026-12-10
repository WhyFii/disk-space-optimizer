//! Classification rules: decide how safe a folder is to delete.
//!
//! Patterns are lowercase paths relative to the drive root, `\`-separated.
//! A segment `*` matches any one folder, `abc*` matches names starting with
//! "abc", and a leading `**\` lets the pattern match at any depth.

use crate::i18n::{tr, trf};
use eframe::egui::Color32;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

static LIGHT: AtomicBool = AtomicBool::new(false);

/// Tell the palette whether the UI is currently light (darker, higher-contrast colours).
pub fn set_light(light: bool) {
    LIGHT.store(light, Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Junk = 0,
    NonEssential = 1,
    OtherProgram = 2,
    Personal = 3,
    System = 4,
}

impl Category {
    pub const ALL: [Category; 5] = [
        Category::Junk,
        Category::NonEssential,
        Category::OtherProgram,
        Category::Personal,
        Category::System,
    ];

    pub fn priority(self) -> u8 {
        self as u8 + 1
    }

    pub fn name(self) -> &'static str {
        match self {
            Category::Junk => tr("Junk / cache"),
            Category::NonEssential => tr("Non-essential apps & games"),
            Category::OtherProgram => tr("Other apps (review)"),
            Category::Personal => tr("Personal files"),
            Category::System => tr("System (keep)"),
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Category::Junk => tr("Highest"),
            Category::NonEssential => tr("High"),
            Category::OtherProgram => tr("Medium"),
            Category::Personal => tr("Low"),
            Category::System => tr("Keep"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Category::Junk => tr("Temporary files and caches. Safe to delete; apps rebuild them when needed."),
            Category::NonEssential => tr("Games, launchers and apps Windows doesn't need. Uninstall the ones you don't use."),
            Category::OtherProgram => tr("Installed software and app data. Check if you still use it before uninstalling."),
            Category::Personal => tr("Your own files. Only you can decide; review them yourself."),
            Category::System => tr("Needed by Windows, drivers or installers. Don't delete these manually."),
        }
    }

    pub fn color(self) -> Color32 {
        if LIGHT.load(Relaxed) {
            match self {
                Category::Junk => Color32::from_rgb(18, 130, 62),
                Category::NonEssential => Color32::from_rgb(196, 88, 0),
                Category::OtherProgram => Color32::from_rgb(150, 110, 0),
                Category::Personal => Color32::from_rgb(20, 100, 180),
                Category::System => Color32::from_rgb(95, 105, 110),
            }
        } else {
            match self {
                Category::Junk => Color32::from_rgb(46, 204, 113),
                Category::NonEssential => Color32::from_rgb(243, 139, 50),
                Category::OtherProgram => Color32::from_rgb(241, 196, 15),
                Category::Personal => Color32::from_rgb(82, 166, 235),
                Category::System => Color32::from_rgb(150, 160, 165),
            }
        }
    }
}

/// A translatable label: an English key, optionally with one `{0}` argument
/// (e.g. a folder name). Translated when displayed, so switching language
/// updates existing scan results.
#[derive(Clone, Debug)]
pub struct Label {
    pub key: &'static str,
    pub arg: Option<String>,
}

impl Label {
    pub fn text(&self) -> String {
        match &self.arg {
            Some(a) => trf(self.key, &[a]),
            None => tr(self.key).to_string(),
        }
    }
}

/// Marks a label template with a `{0}` argument (lets the translation test find it).
fn lbl(key: &'static str, arg: &str) -> Label {
    Label { key, arg: Some(arg.to_string()) }
}

/// Marks a note string as translatable (lets the translation test find it).
const fn note(s: &'static str) -> &'static str {
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    None,
    EmptyRecycleBin,
    DiskCleanup,
}

pub struct Rule {
    pub pat: &'static str,
    pub cat: Category,
    pub label: &'static str,
    pub note: &'static str,
    pub special: Special,
}

const fn rule(pat: &'static str, cat: Category, label: &'static str, note: &'static str) -> Rule {
    Rule { pat, cat, label, note, special: Special::None }
}

const fn special(pat: &'static str, label: &'static str, note: &'static str, special: Special) -> Rule {
    Rule { pat, cat: Category::Junk, label, note, special }
}

use Category::*;

const BROWSER_NOTE: &str = "Browser cache. Safe to delete; pages just load a bit slower the first time. Close the browser first for best results.";
const APP_CACHE_NOTE: &str = "Cache folder of an app. Safe to delete; the app rebuilds it. Close the app first.";
const SHADER_NOTE: &str = "Graphics shader cache. Rebuilt automatically by games (first launch may stutter briefly).";
const DEV_NOTE: &str = "Developer package cache. Safe to delete; packages are re-downloaded when a project needs them.";
const UPGRADE_NOTE: &str = "Leftovers from a Windows upgrade/installation. Remove with Disk Cleanup → 'Clean up system files'.";

/// First match wins, so put specific patterns before general ones.
static RULES: &[Rule] = &[
    // ---------------- Junk: temp files & caches ----------------
    special(r"$recycle.bin", "Recycle Bin", "Files you already deleted. Emptying the Recycle Bin frees this space for good.", Special::EmptyRecycleBin),
    rule(r"windows\temp", Junk, "Windows temp files", "Temporary files from installers and Windows services. Files in use are skipped. Needs administrator rights."),
    rule(r"users\*\appdata\local\temp", Junk, "User temp files", "Temporary files created by apps. Safe to clear; files in use are skipped automatically."),
    rule(r"windows\softwaredistribution\download", Junk, "Windows Update download cache", "Update packages that are already installed. Windows re-downloads anything it still needs. Needs administrator rights."),
    rule(r"windows\serviceprofiles\networkservice\appdata\local\microsoft\windows\deliveryoptimization\cache", Junk, "Delivery Optimization cache", "Update files cached to share with other PCs. Safe to clear (administrator)."),
    special(r"windows.old", "Previous Windows installation", "Left over after a Windows upgrade. Remove it with Disk Cleanup → 'Clean up system files' → 'Previous Windows installation(s)'. You lose the option to roll back.", Special::DiskCleanup),
    special(r"$windows.~bt", "Windows upgrade temp files", UPGRADE_NOTE, Special::DiskCleanup),
    special(r"$windows.~ws", "Windows upgrade temp files", UPGRADE_NOTE, Special::DiskCleanup),
    special(r"$getcurrent", "Windows upgrade temp files", UPGRADE_NOTE, Special::DiskCleanup),
    special(r"esd", "Windows installation files (ESD)", UPGRADE_NOTE, Special::DiskCleanup),
    rule(r"amd", Junk, "AMD driver installer leftovers", "Extracted driver setup files. Safe to delete after the driver is installed."),
    rule(r"nvidia", Junk, "NVIDIA driver installer leftovers", "Extracted driver setup files. Safe to delete after the driver is installed."),
    rule(r"windows\minidump", Junk, "System crash dumps", "Memory dumps from past crashes; only useful for debugging."),
    rule(r"windows\livekernelreports", Junk, "Kernel crash reports", "Diagnostic dumps from past driver/GPU hangs; only useful for debugging."),
    rule(r"windows\logs\cbs", Junk, "Windows servicing logs", "Log files from Windows updates. Safe to delete (administrator)."),
    rule(r"programdata\microsoft\windows\wer", Junk, "Windows Error Reporting files", "Crash reports queued for Microsoft. Safe to delete."),
    rule(r"programdata\nvidia corporation\downloader", Junk, "NVIDIA driver downloads", "Downloaded driver installers. Safe to delete."),
    rule(r"programdata\nvidia corporation\nvidia app\updateframework\ota-artifacts", Junk, "NVIDIA App update downloads", "Downloaded driver/app installers that are already applied. Safe to delete."),
    rule(r"users\*\appdata\local\app_shell_cache_*", Junk, "ByteDance/CapCut installer cache", "Cached installer packages of CapCut and other ByteDance apps. Safe to delete."),
    rule(r"users\*\appdata\locallow\unity\webplayer\cache", Junk, "Unity web player cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\unity\cache", Junk, "Unity cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\locallow\unity\cache", Junk, "Unity cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\crashdumps", Junk, "App crash dumps", "Memory dumps from crashed apps. Safe to delete."),
    rule(r"users\*\appdata\local\microsoft\windows\wer", Junk, "Error reports", "Crash reports queued for Microsoft. Safe to delete."),
    rule(r"users\*\appdata\local\microsoft\windows\inetcache", Junk, "Internet cache", "Cached web content used by Windows and older apps. Safe to delete."),
    rule(r"users\*\appdata\local\d3dscache", Junk, "DirectX shader cache", SHADER_NOTE),
    rule(r"users\*\appdata\local\nvidia\dxcache", Junk, "NVIDIA shader cache", SHADER_NOTE),
    rule(r"users\*\appdata\local\nvidia\glcache", Junk, "NVIDIA shader cache", SHADER_NOTE),
    rule(r"users\*\appdata\locallow\nvidia\perdriverversion\dxcache", Junk, "NVIDIA shader cache", SHADER_NOTE),
    rule(r"users\*\appdata\local\amd\dxcache", Junk, "AMD shader cache", SHADER_NOTE),
    rule(r"users\*\appdata\local\amd\glcache", Junk, "AMD shader cache", SHADER_NOTE),
    // Browsers
    rule(r"users\*\appdata\local\google\chrome\user data\*\cache", Junk, "Chrome cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\google\chrome\user data\*\code cache", Junk, "Chrome code cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\google\chrome\user data\*\gpucache", Junk, "Chrome GPU cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\google\chrome\user data\*\service worker\cachestorage", Junk, "Chrome site storage cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\microsoft\edge\user data\*\cache", Junk, "Edge cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\microsoft\edge\user data\*\code cache", Junk, "Edge code cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\microsoft\edge\user data\*\gpucache", Junk, "Edge GPU cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\microsoft\edge\user data\*\service worker\cachestorage", Junk, "Edge site storage cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\bravesoftware\brave-browser\user data\*\cache", Junk, "Brave cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\bravesoftware\brave-browser\user data\*\code cache", Junk, "Brave code cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\bravesoftware\brave-browser\user data\*\service worker\cachestorage", Junk, "Brave site storage cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\vivaldi\user data\*\cache", Junk, "Vivaldi cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\mozilla\firefox\profiles\*\cache2", Junk, "Firefox cache", BROWSER_NOTE),
    rule(r"users\*\appdata\local\opera software\*\cache", Junk, "Opera cache", BROWSER_NOTE),
    // Specific apps
    rule(r"users\*\appdata\local\spotify\storage", Junk, "Spotify cache", "Streaming cache (also removes songs downloaded for offline use)."),
    rule(r"users\*\appdata\local\packages\msteams_*\localcache", Junk, "Teams cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\steam\htmlcache", Junk, "Steam web cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\epicgameslauncher\saved\webcache*", Junk, "Epic launcher web cache", APP_CACHE_NOTE),
    rule(r"**\steam\appcache", Junk, "Steam app cache", APP_CACHE_NOTE),
    rule(r"**\steam\dumps", Junk, "Steam crash dumps", "Crash dumps. Safe to delete."),
    rule(r"**\steam\logs", Junk, "Steam logs", "Log files. Safe to delete."),
    rule(r"**\steamapps\shadercache", Junk, "Steam shader cache", SHADER_NOTE),
    rule(r"**\steamapps\downloading", Junk, "Steam unfinished downloads", "Partially downloaded updates. Steam re-downloads them if needed."),
    rule(r"**\steamapps\temp", Junk, "Steam temp files", "Temporary update files. Safe to delete."),
    // Developer caches
    rule(r"users\*\appdata\local\npm-cache", Junk, "npm cache", DEV_NOTE),
    rule(r"users\*\appdata\roaming\npm-cache", Junk, "npm cache", DEV_NOTE),
    rule(r"users\*\appdata\local\yarn\cache", Junk, "Yarn cache", DEV_NOTE),
    rule(r"users\*\appdata\local\pnpm\store", Junk, "pnpm store", DEV_NOTE),
    rule(r"users\*\appdata\local\pip\cache", Junk, "pip cache", DEV_NOTE),
    rule(r"users\*\appdata\local\go-build", Junk, "Go build cache", DEV_NOTE),
    rule(r"users\*\appdata\local\ms-playwright", Junk, "Playwright browsers", DEV_NOTE),
    rule(r"users\*\.nuget\packages", Junk, "NuGet package cache", DEV_NOTE),
    rule(r"users\*\.gradle\caches", Junk, "Gradle cache", DEV_NOTE),
    rule(r"users\*\.m2\repository", Junk, "Maven repository cache", DEV_NOTE),
    rule(r"users\*\.cargo\registry", Junk, "Cargo registry cache", DEV_NOTE),
    rule(r"users\*\.cache", Junk, "Tool caches (.cache)", "Caches of developer/AI tools (e.g. downloaded models). Re-downloaded when needed."),
    rule(r"**\node_modules", Junk, "node_modules (reinstallable)", "JavaScript dependencies of a project. Run 'npm install' to get them back."),
    // Generic per-app cache folders
    rule(r"users\*\appdata\local\packages\*\ac\inetcache", Junk, "Store app web cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\packages\*\localcache", Junk, "Store app cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\roaming\*\cache", Junk, "App cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\roaming\*\code cache", Junk, "App code cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\roaming\*\gpucache", Junk, "App GPU cache", APP_CACHE_NOTE),
    rule(r"users\*\appdata\local\*\cache", Junk, "App cache", APP_CACHE_NOTE),

    // ---------------- Non-essential: games ----------------
    rule(r"**\steamapps\common\*", NonEssential, "Steam game", "Uninstall from Steam (Library → right-click → Manage → Uninstall) to free this space."),
    rule(r"program files\epic games\*", NonEssential, "Epic Games item", "Uninstall from the Epic Games Launcher (Library → ... → Uninstall)."),
    rule(r"program files (x86)\epic games\*", NonEssential, "Epic Games item", "Uninstall from the Epic Games Launcher."),
    rule(r"riot games\*", NonEssential, "Riot game", "Uninstall via Settings → Apps."),
    rule(r"program files\riot games\*", NonEssential, "Riot game", "Uninstall via Settings → Apps."),
    rule(r"program files (x86)\gog galaxy\games\*", NonEssential, "GOG game", "Uninstall from GOG Galaxy."),
    rule(r"gog games\*", NonEssential, "GOG game", "Uninstall from GOG Galaxy or Settings → Apps."),
    rule(r"program files (x86)\ubisoft\ubisoft game launcher\games\*", NonEssential, "Ubisoft game", "Uninstall from Ubisoft Connect."),
    rule(r"program files\ea games\*", NonEssential, "EA game", "Uninstall from the EA app."),
    rule(r"program files (x86)\origin games\*", NonEssential, "EA / Origin game", "Uninstall from the EA app."),
    rule(r"xboxgames\*", NonEssential, "Xbox / Game Pass game", "Uninstall from the Xbox app or Settings → Apps."),
    rule(r"program files\modifiablewindowsapps\*", NonEssential, "Xbox / Store game", "Uninstall from the Xbox app or Settings → Apps."),
    rule(r"games\*", NonEssential, "Game", "Uninstall it if you no longer play it."),
    rule(r"users\*\appdata\local\roblox", NonEssential, "Roblox", "Uninstall via Settings → Apps if unused."),
    rule(r"users\*\appdata\roaming\.minecraft", NonEssential, "Minecraft data", "Game files, worlds and mods. Back up saves before deleting."),

    // ---------------- Personal ----------------
    rule(r"users\*\downloads", Personal, "Downloads", "Often full of installers and archives you no longer need. Sort by size and clean it yourself."),
    rule(r"users\*\videos", Personal, "Videos", "Your videos. Consider moving them to another drive or cloud storage."),
    rule(r"users\*\pictures", Personal, "Pictures", "Your photos. Consider moving them to another drive or cloud storage."),
    rule(r"users\*\music", Personal, "Music", "Your music library."),
    rule(r"users\*\documents", Personal, "Documents", "Your documents (games sometimes store large saves/mods here too)."),
    rule(r"users\*\desktop", Personal, "Desktop", "Files on your desktop."),
    rule(r"users\*\onedrive*", Personal, "OneDrive", "Synced files. Use 'Free up space' in OneDrive to make files cloud-only (cloud-only files are not counted here)."),

    // ---------------- System ----------------
    rule(r"windows", System, "Windows", "The operating system. Never delete files here manually. Tip: run 'Dism /Online /Cleanup-Image /StartComponentCleanup' as administrator to shrink WinSxS. Hard links inside WinSxS are counted only once."),
    rule(r"program files\windowsapps", System, "Microsoft Store apps", "Store apps and games. Remove them via Settings → Apps → Installed apps. Usually only readable as administrator."),
    rule(r"programdata\package cache", System, "Installer package cache", "Used by Visual Studio, .NET, etc. to repair and uninstall. Deleting it breaks uninstallers."),
    rule(r"programdata\microsoft", System, "Windows program data", "Windows components (Defender, search index, etc.). Keep."),
    rule(r"system volume information", System, "System Restore points", "Shrink via Control Panel → System → System protection → Configure → Max usage. Only readable as administrator."),
    rule(r"recovery", System, "Recovery files", "Windows recovery environment. Keep."),
    rule(r"users\*\appdata\local\packages", OtherProgram, "Store app data", "Data of Microsoft Store apps (including WSL Linux distros). Removed when you uninstall the app."),
];

/// Folders that are only containers: never listed themselves, we look inside.
static CONTAINERS: &[&str] = &[
    r"users",
    r"users\*",
    r"users\*\appdata",
    r"users\*\appdata\local",
    r"users\*\appdata\roaming",
    r"users\*\appdata\locallow",
    r"users\*\appdata\local\programs",
    r"program files",
    r"program files (x86)",
    r"programdata",
];

/// Children of these are installed programs.
static PROGRAM_ROOTS: &[&str] = &[r"program files", r"program files (x86)", r"users\*\appdata\local\programs"];
/// Children of these are per-app data folders.
static APPDATA_ROOTS: &[&str] = &[
    r"programdata",
    r"users\*\appdata\local",
    r"users\*\appdata\roaming",
    r"users\*\appdata\locallow",
];

/// Folder-name prefixes of programs Windows doesn't need (games, launchers,
/// entertainment, chat, trial antivirus, OEM bloat...).
static NONESSENTIAL_NAMES: &[&str] = &[
    "steam", "epic games", "epicgameslauncher", "riot games", "gog galaxy", "ubisoft", "ea games",
    "ea desktop", "electronic arts", "origin", "battle.net", "blizzard", "rockstar games", "minecraft",
    "roblox", "overwolf", "medal", "bluestacks", "ldplayer", "nox", "spotify", "discord", "zoom",
    "telegram desktop", "whatsapp", "skype", "itunes", "vlc", "obs-studio", "utorrent", "bittorrent",
    "qbittorrent", "opera", "mcafee", "norton", "avast software", "avg", "wildtangent", "cyberlink",
    "wondershare", "candy crush", "tiktok",
];

/// Exact folder names that belong to Windows, drivers or shared runtimes.
static SYSTEM_NAMES: &[&str] = &[
    "common files", "windows defender", "windows defender advanced threat protection", "windows mail",
    "windows media player", "windows multimedia platform", "windows nt", "windows photo viewer",
    "windows portable devices", "windows security", "windows sidebar", "windowsapps",
    "windowspowershell", "internet explorer", "microsoft update health tools", "reference assemblies",
    "msbuild", "dotnet", "microsoft.net", "nvidia corporation", "intel", "amd", "realtek",
    "uninstall information", "microsoft", "windows kits", "microsoft sdks", "package cache",
];

struct Pat {
    any_prefix: bool,
    segs: Vec<&'static str>,
}

fn compile(p: &'static str) -> Pat {
    match p.strip_prefix("**\\") {
        Some(body) => Pat { any_prefix: true, segs: body.split('\\').collect() },
        None => Pat { any_prefix: false, segs: p.split('\\').collect() },
    }
}

fn seg_match(pat: &str, s: &str) -> bool {
    if pat == "*" {
        true
    } else if let Some(prefix) = pat.strip_suffix('*') {
        s.starts_with(prefix)
    } else {
        pat == s
    }
}

impl Pat {
    fn matches(&self, segs: &[String]) -> bool {
        if self.any_prefix {
            if segs.len() < self.segs.len() {
                return false;
            }
            let off = segs.len() - self.segs.len();
            self.segs.iter().zip(&segs[off..]).all(|(p, s)| seg_match(p, s))
        } else {
            segs.len() == self.segs.len() && self.segs.iter().zip(segs).all(|(p, s)| seg_match(p, s))
        }
    }
}

struct Compiled {
    rules: Vec<Pat>,
    containers: Vec<Pat>,
    program_roots: Vec<Pat>,
    appdata_roots: Vec<Pat>,
}

fn compiled() -> &'static Compiled {
    static C: OnceLock<Compiled> = OnceLock::new();
    C.get_or_init(|| Compiled {
        rules: RULES.iter().map(|r| compile(r.pat)).collect(),
        containers: CONTAINERS.iter().map(|p| compile(p)).collect(),
        program_roots: PROGRAM_ROOTS.iter().map(|p| compile(p)).collect(),
        appdata_roots: APPDATA_ROOTS.iter().map(|p| compile(p)).collect(),
    })
}

pub struct Match {
    pub cat: Category,
    pub label: Label,
    /// English note; translate with `tr` when showing it.
    pub note: &'static str,
    pub special: Special,
    /// Matched an explicit rule (as opposed to a generic fallback).
    pub from_rule: bool,
}

fn fallback(cat: Category, label: Label, note: &'static str) -> Option<Match> {
    Some(Match { cat, label, note, special: Special::None, from_rule: false })
}

/// Classify a folder. `segs` are its lowercase path segments relative to the
/// drive root; `name` is its original-case folder name (for labels).
pub fn classify(segs: &[String], name: &str) -> Option<Match> {
    if segs.is_empty() {
        return None;
    }
    let c = compiled();
    for (i, p) in c.rules.iter().enumerate() {
        if !p.matches(segs) {
            continue;
        }
        let r = &RULES[i];
        // node_modules inside installed apps is part of the app, not a dev project.
        if r.pat.ends_with("node_modules")
            && (segs[0] != "users" || segs.iter().any(|s| s == "appdata"))
        {
            continue;
        }
        return Some(Match {
            cat: r.cat,
            label: Label { key: r.label, arg: None },
            note: r.note,
            special: r.special,
            from_rule: true,
        });
    }
    if c.containers.iter().any(|p| p.matches(segs)) {
        return None;
    }

    let last = segs.last().unwrap().as_str();
    let parent = &segs[..segs.len() - 1];
    let is_program = c.program_roots.iter().any(|p| p.matches(parent));
    let is_appdata = c.appdata_roots.iter().any(|p| p.matches(parent));
    if is_program || is_appdata {
        if SYSTEM_NAMES.contains(&last) {
            return fallback(System, lbl("System component: {0}", name), note("Part of Windows, drivers or shared runtimes. Keep it."));
        }
        let label = if is_program { lbl("Program: {0}", name) } else { lbl("App data: {0}", name) };
        if NONESSENTIAL_NAMES.iter().any(|n| last.starts_with(n)) {
            return fallback(
                NonEssential,
                label,
                note("Not required by Windows. If you don't use it, uninstall it (button below or Settings → Apps) instead of deleting the folder."),
            );
        }
        return if is_program {
            fallback(OtherProgram, label, note("Installed software. Check whether you still use it, and uninstall it properly instead of deleting the folder."))
        } else {
            fallback(OtherProgram, label, note("Settings and data stored by an app. Usually removed when that app is uninstalled; deleting it by hand can reset or break the app."))
        };
    }
    if segs.len() == 1 {
        if last.len() >= 16 && last.chars().all(|c| c.is_ascii_hexdigit()) {
            return fallback(OtherProgram, lbl("Folder: {0}", name), note("A random hex-named folder at the drive root is usually a leftover from an installer or update that extracted files here and didn't clean up. Check its contents; it's normally safe to delete."));
        }
        return fallback(OtherProgram, lbl("Folder: {0}", name), note("A folder at the top of the drive that the rules don't recognise. Check what created it before removing it."));
    }
    if segs.len() == 3 && segs[0] == "users" && last.starts_with('.') {
        return fallback(OtherProgram, lbl("Tool data: {0}", name), note("Settings, toolchains or caches of a developer tool or app (dot-folder). Removing it uninstalls or resets that tool."));
    }
    if segs.len() == 3 && segs[0] == "users" {
        return fallback(Personal, lbl("User folder: {0}", name), note("A folder in your user profile. Review its contents yourself."));
    }
    None
}

/// Category of a path, using the nearest classified ancestor.
pub fn effective(segs: &[String]) -> Option<Match> {
    (1..=segs.len()).rev().find_map(|k| classify(&segs[..k], &segs[k - 1]))
}

/// Category and advice for a single large file: (category, English note,
/// classified parent folder if the note is "Inside: {0}").
pub fn classify_file(segs: &[String]) -> (Category, &'static str, Option<Label>) {
    let name = segs.last().map(String::as_str).unwrap_or("");
    match name {
        "hiberfil.sys" if segs.len() == 1 => {
            return (System, note("Hibernation file. To reclaim it, run 'powercfg -h off' in an administrator terminal (turns off hibernate and Fast Startup)."), None)
        }
        "pagefile.sys" | "swapfile.sys" if segs.len() == 1 => {
            return (System, note("Virtual memory file. Can be resized under System → Advanced system settings → Performance → Virtual memory."), None)
        }
        "memory.dmp" => return (Junk, note("Crash dump from a past system crash. Safe to delete."), None),
        _ => {}
    }
    let ext = name.rsplit('.').next().unwrap_or("");
    let in_downloads = segs.len() > 2 && segs[0] == "users" && segs[2] == "downloads";
    if in_downloads && ["iso", "zip", "rar", "7z", "exe", "msi", "tar", "gz"].contains(&ext) {
        return (Personal, note("Installer or archive in Downloads. Usually safe to delete once installed/extracted."), None);
    }
    match effective(&segs[..segs.len().saturating_sub(1)]) {
        Some(m) => (m.cat, note("Inside: {0}"), Some(m.label)),
        None => (OtherProgram, note("Not recognised. Check what it is before deleting."), None),
    }
}

/// All rule labels and notes (for the translation coverage test).
#[cfg(test)]
pub fn rule_texts() -> Vec<&'static str> {
    RULES.iter().flat_map(|r| [r.label, r.note]).collect()
}
