//! Linux classification rules (Pop!_OS, Ubuntu and other desktop distros).
//!
//! Patterns are lowercase paths relative to `/`, `\`-separated like the
//! Windows rules (see `rules.rs`). Labels and notes shared with the Windows
//! rules reuse the same English text, so they share translations.

use crate::rules::Category::*;
use crate::rules::{note, rule, special, Notes, Rule, Special, Tables, APP_CACHE_NOTE, BROWSER_NOTE, DEV_NOTE, SHADER_NOTE};

const TEMP_NOTE: &str = "Cleared automatically when the computer restarts. Don't delete files here by hand while apps are running.";
const FLATPAK_REPO_NOTE: &str = "Shared storage of all Flatpak apps and runtimes. Files are hard-linked into the apps and counted only once, so their size may show up here or under the apps.";
const FLATPAK_RUNTIME_NOTE: &str = "Libraries that Flatpak apps run on. Run 'flatpak uninstall --unused' to remove runtimes no app needs anymore.";

pub static LINUX: Tables = Tables {
    rules: RULES,
    containers: CONTAINERS,
    program_roots: &[r"opt", r"var\lib\flatpak\app", r"home\*\.local\share\flatpak\app"],
    appdata_roots: &[r"home\*\.config", r"home\*\.local\share", r"home\*\.var\app", r"home\*\snap"],
    cache_roots: &[r"home\*\.cache"],
    nonessential_names: NONESSENTIAL_NAMES,
    system_names: SYSTEM_NAMES,
    home_root: "home",
    app_markers: &[".local", ".config", ".var", "snap", ".vscode", ".vscode-server", ".cursor", ".nvm"],
    notes: Notes {
        system: note("Part of the desktop or the system. Keep it."),
        nonessential: note("Not required by the system. If you don't use it, uninstall it (button below or the software store) instead of deleting the folder."),
        program: note("Installed software. Check whether you still use it, and uninstall it properly instead of deleting the folder."),
        appdata: note("Settings and data stored by an app. Usually removed when that app is uninstalled; deleting it by hand can reset or break the app."),
        cache: note("Cache folder of an app (~/.cache). Safe to delete; the app rebuilds it. Close the app first."),
    },
};

/// First match wins, so put specific patterns before general ones.
static RULES: &[Rule] = &[
    // ---------------- Junk ----------------
    special(r"home\*\.local\share\trash", "Trash", "Files you already deleted. Emptying the Trash frees this space for good.", Special::EmptyRecycleBin),
    // Needs root: cleaned with a system command through pkexec.
    special(r"var\cache\apt\archives", "APT package cache", "Downloaded .deb packages that are already installed. Cleaned with 'apt-get clean'; your system asks for your password.", Special::Run("apt-get clean")),
    special(r"var\log\journal", "System logs (journal)", "Old system logs. Shrunk to 100 MB with 'journalctl --vacuum-size=100M'; your system asks for your password.", Special::Run("journalctl --vacuum-size=100M")),
    special(r"var\lib\systemd\coredump", "System crash dumps", "Memory dumps from crashed programs; only useful for debugging. Your system asks for your password to delete them.", Special::Run("find /var/lib/systemd/coredump -xdev -mindepth 1 -delete")),
    special(r"var\crash", "Crash reports", "Crash reports from the system's error reporter. Safe to delete; your system asks for your password.", Special::Run("find /var/crash -xdev -mindepth 1 -delete")),
    special(r"var\lib\snapd\cache", "Snap download cache", "Copies of downloaded snap packages. Safe to delete; your system asks for your password.", Special::Run("find /var/lib/snapd/cache -xdev -mindepth 1 -delete")),
    // User caches with a known name (everything else in ~/.cache is "Cache: <name>").
    rule(r"home\*\.cache\thumbnails", Junk, "Thumbnail cache", "Small previews of your pictures and videos. Safe to delete; they are recreated when you open the folders again."),
    rule(r"home\*\.cache\google-chrome", Junk, "Chrome cache", BROWSER_NOTE),
    rule(r"home\*\.cache\chromium", Junk, "Chromium cache", BROWSER_NOTE),
    rule(r"home\*\.cache\mozilla", Junk, "Firefox cache", BROWSER_NOTE),
    rule(r"home\*\.cache\bravesoftware", Junk, "Brave cache", BROWSER_NOTE),
    rule(r"home\*\.cache\microsoft-edge", Junk, "Edge cache", BROWSER_NOTE),
    rule(r"home\*\.cache\vivaldi", Junk, "Vivaldi cache", BROWSER_NOTE),
    rule(r"home\*\.cache\opera", Junk, "Opera cache", BROWSER_NOTE),
    rule(r"home\*\.cache\spotify", Junk, "Spotify cache", "Streaming cache (also removes songs downloaded for offline use)."),
    rule(r"home\*\.cache\mesa_shader_cache*", Junk, "Mesa shader cache", SHADER_NOTE),
    rule(r"home\*\.cache\nvidia", Junk, "NVIDIA shader cache", SHADER_NOTE),
    rule(r"home\*\.cache\pip", Junk, "pip cache", DEV_NOTE),
    rule(r"home\*\.cache\go-build", Junk, "Go build cache", DEV_NOTE),
    rule(r"home\*\.cache\yarn", Junk, "Yarn cache", DEV_NOTE),
    rule(r"home\*\.cache\ms-playwright", Junk, "Playwright browsers", DEV_NOTE),
    rule(r"home\*\.cache\huggingface", NonEssential, "AI model cache", "Downloaded AI models. Safe to delete, but programs download them again (often several GB) when they need them."),
    // Flatpak apps keep their cache in ~/.var/app/<id>/cache.
    rule(r"home\*\.var\app\org.mozilla.firefox\cache", Junk, "Firefox cache", BROWSER_NOTE),
    rule(r"home\*\.var\app\*\cache", Junk, "App cache", APP_CACHE_NOTE),
    // Electron apps (VS Code, Discord, Slack...) in ~/.config/<app>.
    rule(r"home\*\.config\*\cache", Junk, "App cache", APP_CACHE_NOTE),
    rule(r"home\*\.config\*\code cache", Junk, "App code cache", APP_CACHE_NOTE),
    rule(r"home\*\.config\*\gpucache", Junk, "App GPU cache", APP_CACHE_NOTE),
    rule(r"home\*\.config\*\cacheddata", Junk, "App cache", APP_CACHE_NOTE),
    // Steam (native and Flatpak)
    rule(r"**\steam\appcache", Junk, "Steam app cache", APP_CACHE_NOTE),
    rule(r"**\steam\logs", Junk, "Steam logs", "Log files. Safe to delete."),
    rule(r"**\steam\config\htmlcache", Junk, "Steam web cache", APP_CACHE_NOTE),
    rule(r"**\steamapps\shadercache", Junk, "Steam shader cache", SHADER_NOTE),
    rule(r"**\steamapps\downloading", Junk, "Steam unfinished downloads", "Partially downloaded updates. Steam re-downloads them if needed."),
    rule(r"**\steamapps\temp", Junk, "Steam temp files", "Temporary update files. Safe to delete."),
    // Developer caches
    rule(r"home\*\.npm\_cacache", Junk, "npm cache", DEV_NOTE),
    rule(r"home\*\.local\share\pnpm\store", Junk, "pnpm store", DEV_NOTE),
    rule(r"home\*\.nuget\packages", Junk, "NuGet package cache", DEV_NOTE),
    rule(r"home\*\.gradle\caches", Junk, "Gradle cache", DEV_NOTE),
    rule(r"home\*\.m2\repository", Junk, "Maven repository cache", DEV_NOTE),
    rule(r"home\*\.cargo\registry", Junk, "Cargo registry cache", DEV_NOTE),
    rule(r"**\node_modules", Junk, "node_modules (reinstallable)", "JavaScript dependencies of a project. Run 'npm install' to get them back."),

    // ---------------- Non-essential: games & big extras ----------------
    rule(r"**\steamapps\common\*", NonEssential, "Steam game", "Uninstall from Steam (Library → right-click → Manage → Uninstall) to free this space."),
    rule(r"**\steamapps\compatdata", OtherProgram, "Proton game data", "Windows compatibility folders of Proton games, often with save games inside. Steam removes a game's folder when you uninstall the game."),
    rule(r"home\*\games\*", NonEssential, "Game", "Uninstall it if you no longer play it."),
    rule(r"home\*\.ollama\models", NonEssential, "Ollama models", "AI models downloaded with Ollama. Remove the ones you don't use with 'ollama rm <model>'."),
    rule(r"home\*\.wine", OtherProgram, "Wine prefix", "Windows programs installed with Wine. Uninstall them with 'wine uninstaller', or delete the whole folder if you no longer need any of them."),
    rule(r"home\*\.local\share\bottles", OtherProgram, "Bottles (Windows apps)", "Windows programs run with Bottles. Remove the bottles you don't need in the Bottles app."),

    // ---------------- Personal ----------------
    rule(r"home\*\downloads", Personal, "Downloads", "Often full of installers and archives you no longer need. Sort by size and clean it yourself."),
    rule(r"home\*\videos", Personal, "Videos", "Your videos. Consider moving them to another drive or cloud storage."),
    rule(r"home\*\pictures", Personal, "Pictures", "Your photos. Consider moving them to another drive or cloud storage."),
    rule(r"home\*\music", Personal, "Music", "Your music library."),
    rule(r"home\*\documents", Personal, "Documents", "Your documents (games sometimes store large saves/mods here too)."),
    rule(r"home\*\desktop", Personal, "Desktop", "Files on your desktop."),

    // ---------------- Programs managed by a package system ----------------
    rule(r"var\lib\flatpak\repo", System, "Flatpak repository", FLATPAK_REPO_NOTE),
    rule(r"var\lib\flatpak\runtime", System, "Flatpak runtimes", FLATPAK_RUNTIME_NOTE),
    rule(r"home\*\.local\share\flatpak\repo", System, "Flatpak repository", FLATPAK_REPO_NOTE),
    rule(r"home\*\.local\share\flatpak\runtime", System, "Flatpak runtimes", FLATPAK_RUNTIME_NOTE),
    rule(r"var\lib\snapd\snaps", OtherProgram, "Snap packages", "Installed snaps and their older revisions. Remove snaps you don't use with 'snap remove'; snap keeps up to 2 old revisions of each."),
    rule(r"var\lib\docker", OtherProgram, "Docker data", "Images, containers and volumes. Free space with 'docker system prune' instead of deleting files."),

    // ---------------- System ----------------
    rule(r"tmp", System, "Temporary files", TEMP_NOTE),
    rule(r"var\tmp", System, "Temporary files", TEMP_NOTE),
    rule(r"var\log", System, "System logs", "Log files of the system and its services. Old logs are rotated and removed automatically."),
    rule(r"usr", System, "System programs", "Programs and libraries installed by the package manager. Remove programs with the software store or 'sudo apt remove', never by deleting files."),
    rule(r"boot", System, "Boot files and kernels", "Kernels and the boot loader. Old kernels are removed with 'sudo apt autoremove'."),
    rule(r"etc", System, "System settings", "Configuration of the system and its services. Keep."),
    rule(r"root", System, "Root user's home", "Home folder of the administrator account. Only readable as root."),
    rule(r"lost+found", System, "Recovered file fragments", "Created by the file system check. Usually empty; keep it."),
];

/// Folders that are only containers: never listed themselves, we look inside.
static CONTAINERS: &[&str] = &[
    r"home",
    r"home\*",
    r"home\*\.cache",
    r"home\*\.config",
    r"home\*\.local",
    r"home\*\.local\share",
    r"home\*\.local\share\flatpak",
    r"home\*\.local\share\flatpak\app",
    r"home\*\.var",
    r"home\*\.var\app",
    r"home\*\snap",
    r"var",
    r"var\lib",
    r"var\cache",
    r"var\lib\flatpak",
    r"var\lib\flatpak\app",
    r"opt",
    r"media",
    r"media\*",
    r"mnt",
];

/// Folder-name prefixes of programs the system doesn't need (games,
/// launchers, chat, media). Flatpak ids are matched in lowercase.
static NONESSENTIAL_NAMES: &[&str] = &[
    "steam", "lutris", "heroic", "itch", "minecraft", "prismlauncher", "discord", "spotify", "telegram",
    "zoom", "skype", "obs-studio", "vlc", "com.valvesoftware.steam", "net.lutris.lutris",
    "com.heroicgameslauncher.hgl", "com.discordapp.discord", "com.spotify.client", "org.telegram.desktop",
    "us.zoom.zoom", "com.obsproject.studio", "org.videolan.vlc", "org.prismlauncher.prismlauncher",
    "org.vinegarhq.sober",
];

/// Exact folder names of desktop components in ~/.config and ~/.local/share.
static SYSTEM_NAMES: &[&str] = &[
    "dconf", "systemd", "pulse", "pipewire", "wireplumber", "gnome-shell", "gnome-settings-daemon", "keyrings",
    "gvfs-metadata", "fontconfig", "ibus", "nautilus", "cosmic", "pop-shell", "gtk-3.0", "gtk-4.0", "mime",
    "applications", "icons", "fonts", "tracker3", "xdg-desktop-portal", "autostart",
];
