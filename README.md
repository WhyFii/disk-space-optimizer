<div align="center">

# 🧹 Disk Space Optimizer

### Your C: drive is full. Find out why in about 5 seconds.
### Free up gigabytes with one click.

**A tiny, fast Windows app that scans your whole drive, finds what's eating your storage,<br>and tells you exactly what's safe to delete. Junk first.**

[![Download](https://img.shields.io/badge/⬇_Download-Windows_.exe-2ea44f?style=for-the-badge)](https://github.com/FayFuhrer/disk-space-optimizer/releases/latest/download/disk-space-optimizer.exe)
&nbsp;
[![Made with Rust](https://img.shields.io/badge/Made_with-Rust-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
&nbsp;
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=for-the-badge)](LICENSE)
[![Build](https://img.shields.io/github/actions/workflow/status/FayFuhrer/disk-space-optimizer/build.yml?branch=main&style=for-the-badge&label=build)](https://github.com/FayFuhrer/disk-space-optimizer/actions/workflows/build.yml)

No install · No account · No ads · No telemetry · One ~5 MB exe · English · 简体中文 · Bahasa Indonesia · Light & dark mode

![Disk Space Optimizer screenshot](docs/screenshot.png)

</div>

---

## 😩 Sound familiar?

> *"Your disk is almost full."*
> You open File Explorer, click around `C:\`, and have no idea what's using 100 GB.
> You're scared to delete anything because what if it breaks Windows?

**Disk Space Optimizer fixes exactly that.** It doesn't just show big folders. It **understands** them. It knows a Chrome cache from your photos, a Steam game from a Windows component, and a forgotten 4 GB driver download from something you actually need.

On the first test machine it found **14 GB of pure junk** and **6.7 GB of unused games and apps** on a drive with less than 1 GB free.

## ⚡ Why you'll love it

| | |
|---|---|
| 🚀 **Stupidly fast** | Multi-threaded Rust scanner. A 100 GB drive with 570,000 files takes **about 5 seconds**. |
| 🧠 **Knows what's safe** | 100+ built-in rules sort every folder from *"delete now"* to *"never touch"*. |
| 🎯 **Prioritised, not just sorted** | Instead of a wall of folder sizes, you get a to-do list: the safest, biggest wins at the top. |
| 🗑️ **One-click cleanup** | Every junk folder comes pre-ticked. One button cleans them all (**13.7 GB in one go** on the test PC). |
| 📏 **Honest sizes** | Windows' WinSxS hard links are counted once, so the Windows folder isn't shown several GB bigger than it is. |
| 🎮 **Finds forgotten games** | Lists every Steam, Epic, Riot, GOG, Ubisoft, EA and Xbox game separately with its size. Steam games get a button that opens **Steam's own uninstall dialog**. |
| 🧾 **Proper uninstalls** | Programs are removed with their **official uninstaller**, never by deleting folders. |
| 🗺️ **See it all at once** | A colour-coded **treemap**: every folder is a block sized by the space it uses, so the space hogs jump out. |
| 🔍 **Explore everything** | Drill-down folder explorer with size bars, plus a list of every file over 100 MB. |
| 🪶 **Portable** | One exe. Run it from anywhere, even a USB stick. |
| 🌏 **Speaks your language** | English, Simplified Chinese (简体中文) and Indonesian (Bahasa Indonesia), picked automatically from Windows. Chinese, Japanese and Korean folder names display correctly. |
| 🌗 **Light or dark** | Follows your Windows theme, or pick Light/Dark yourself. |
| 🔔 **Tells you about updates** | Checks GitHub once a day for a new release and shows a green **Update available** button. It only asks for the latest version number, and you can turn it off under **About**. |

## 🚦 The priority system

Every folder gets a colour-coded priority so you know what to do at a glance:

| | Priority | What it finds | What to do |
|---|---|---|---|
| 🟢 | **P1 · Highest** | Temp files, browser caches (Chrome, Edge, Firefox, Brave, Opera), shader caches, Windows Update leftovers, crash dumps, Recycle Bin, `node_modules`, npm/pip/cargo/NuGet caches, old driver installers | **Delete.** Apps rebuild these automatically. |
| 🟠 | **P2 · High** | Games and launchers, Discord, Spotify, torrent clients, trial antivirus and other non-essential apps | **Uninstall** what you don't use. |
| 🟡 | **P3 · Medium** | Other installed programs and app data | **Review.** Do you still use it? |
| 🔵 | **P4 · Low** | Downloads, Videos, Pictures, Documents | **Your call.** Never deleted in bulk. |
| ⚪ | **P5 · Keep** | Windows, drivers, installer caches | **Don't touch.** The app won't let you. |

It also spots the sneaky stuff: `hiberfil.sys` (often 6+ GB, with the exact command to reclaim it), `Windows.old` after upgrades, leftover random-hex installer folders at `C:\`, and System Restore bloat.

## 🛡️ Built to be safe

- ♻️ Junk is deleted permanently by default (apps rebuild it, and the Recycle Bin wouldn't free any space). Single files go to the **Recycle Bin** unless you choose otherwise.
- ✅ **Every** destructive action asks for confirmation first.
- 🔒 System folders and personal files **can't** be bulk-deleted.
- 🔗 Junctions and symlinks are skipped, so nothing gets counted twice and nothing outside the folder gets deleted.
- ☁️ OneDrive cloud-only files aren't counted (they don't use disk space).
- 🚫 Files that are in use are skipped automatically.
- 🧪 The delete, junction-safety and uninstaller logic is covered by automated tests.
- 👀 100% local. It never connects to the internet.

## 📥 Get it

1. **[Download `disk-space-optimizer.exe`](https://github.com/FayFuhrer/disk-space-optimizer/releases/latest/download/disk-space-optimizer.exe)**
2. Double-click it. *(Windows SmartScreen may warn about an unsigned app. Click **More info → Run anyway**.)*
3. Hit **Scan drive**.

💡 Click **Restart as administrator** to also scan protected folders and clean `Windows\Temp` and the Windows Update cache.

Want it to scan as soon as it opens? Run `disk-space-optimizer.exe --scan`.

## 🛠️ Build from source

```powershell
git clone https://github.com/FayFuhrer/disk-space-optimizer.git
cd disk-space-optimizer
cargo build --release
```

Works with the standard MSVC Rust toolchain (every push is built and tested with it by [GitHub Actions](.github/workflows/build.yml), and each release's exe is built there too). With the GNU toolchain, install MinGW (`winget install BrechtSanders.WinLibs.POSIX.UCRT`) and use `.\build.ps1 -Run`.

Run the tests (the second one does a real scan of `C:`):
```powershell
cargo test --release -- --include-ignored --nocapture
```

### Project layout
| File | What it does |
|---|---|
| `src/scanner.rs` | Parallel directory scanner (rayon) |
| `src/rules.rs` | **The brain:** all classification rules. Easy to extend. |
| `src/analysis.rs` | Turns the folder tree into a prioritised to-do list |
| `src/winutil.rs` | Windows bits: Recycle Bin, uninstall registry, disk info |
| `src/update.rs` | Daily update check against the latest GitHub release |
| `src/main.rs` | The UI (egui), including the treemap |
| `src/i18n.rs` | Translation layer; `src/i18n_id.rs` holds Bahasa Indonesia |
| `build.rs`, `assets/` | App icon and version info (`assets/make_icon.py` redraws the icon) |

## 🤝 Contributing

🌐 **Translations welcome!** All UI text lives in [`src/i18n.rs`](src/i18n.rs) and [`src/i18n_id.rs`](src/i18n_id.rs). Fix a translation or add a new language there, and a test makes sure nothing is left untranslated.

Found a big junk folder the app doesn't recognise? **That's the most useful contribution there is.** Add a one-line rule to [`src/rules.rs`](src/rules.rs):

```rust
rule(r"users\*\appdata\local\someapp\cache", Junk, "SomeApp cache", APP_CACHE_NOTE),
```

…and open a PR, or just [open an issue](https://github.com/FayFuhrer/disk-space-optimizer/issues) with the path and what it is.

## ⭐ If it saved you some gigabytes…

…a star helps other people find it. Thanks!

---

<div align="center">
<sub>MIT licensed · Made with 🦀 Rust and <a href="https://github.com/emilk/egui">egui</a> · Not affiliated with Microsoft</sub>
</div>
