//! Tiny translation layer. Strings are written in English in the code and
//! looked up in a per-language table at display time; missing entries fall
//! back to English. Placeholders are positional: `{0}`, `{1}`, ...

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Zh,
    Id,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Zh, Lang::Id];

    /// Shown in the language picker, always in the language itself.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Zh => "简体中文",
            Lang::Id => "Bahasa Indonesia",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh-CN",
            Lang::Id => "id",
        }
    }

    pub fn from_code(s: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == s)
    }

    /// The language matching a Windows UI language id, if we have it.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn from_windows_langid(id: u16) -> Option<Lang> {
        match id {
            0x0804 | 0x1004 => Some(Lang::Zh), // Simplified Chinese (PRC, Singapore)
            _ if id & 0x3ff == 0x21 => Some(Lang::Id), // Indonesian
            _ => None,
        }
    }

    /// The language matching a POSIX locale such as `zh_CN.UTF-8`, `id_ID`
    /// or `en_US`, if we have it (Traditional Chinese locales are not matched).
    #[cfg_attr(windows, allow(dead_code))]
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let base = locale.split(['.', '@']).next().unwrap_or("").replace('-', "_").to_ascii_lowercase();
        let (lang, region) = base.split_once('_').unwrap_or((base.as_str(), ""));
        match (lang, region) {
            ("zh", "" | "cn" | "sg" | "hans") => Some(Lang::Zh),
            ("id" | "in", _) => Some(Lang::Id),
            ("en", _) => Some(Lang::En),
            _ => None,
        }
    }

    /// Linux wording that replaces the Windows wording of some messages.
    fn linux_table(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Lang::En => crate::i18n_linux::EN,
            Lang::Zh => crate::i18n_linux::ZH,
            Lang::Id => crate::i18n_linux::ID,
        }
    }

    fn table(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Lang::En => &[],
            Lang::Zh => ZH,
            Lang::Id => crate::i18n_id::ID,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Relaxed);
}

pub fn lang() -> Lang {
    let v = LANG.load(Relaxed);
    Lang::ALL.into_iter().find(|l| *l as u8 == v).unwrap_or(Lang::En)
}

fn map(l: Lang) -> &'static HashMap<&'static str, &'static str> {
    static M: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();
    &M.get_or_init(|| Lang::ALL.iter().map(|l| l.table().iter().copied().collect()).collect())[l as usize]
}

fn linux_map(l: Lang) -> &'static HashMap<&'static str, &'static str> {
    static M: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();
    &M.get_or_init(|| Lang::ALL.iter().map(|l| l.linux_table().iter().copied().collect()).collect())[l as usize]
}

/// Translate a fixed string.
pub fn tr(en: &str) -> &str {
    let l = lang();
    if cfg!(not(windows)) {
        if let Some(t) = linux_map(l).get(en) {
            return t;
        }
    }
    match l {
        Lang::En => en,
        l => map(l).get(en).copied().unwrap_or(en),
    }
}

/// Translate a template and fill in `{0}`, `{1}`, ... in a single pass, so
/// argument text containing braces is never re-substituted.
pub fn trf(en: &str, args: &[&dyn Display]) -> String {
    let t = tr(en);
    let mut out = String::with_capacity(t.len() + 16);
    let mut rest = t;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('}');
        match end.and_then(|e| after[..e].parse::<usize>().ok().map(|i| (e, i))) {
            Some((e, i)) if i < args.len() => {
                out.push_str(&args[i].to_string());
                rest = &after[e + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// English → Simplified Chinese.
static ZH: &[(&str, &str)] = &[
    // ---- Categories
    ("Junk / cache", "垃圾 / 缓存"),
    ("Non-essential apps & games", "非必要应用和游戏"),
    ("Other apps (review)", "其他应用（需检查）"),
    ("Personal files", "个人文件"),
    ("System (keep)", "系统（保留）"),
    ("Highest", "最高"),
    ("High", "高"),
    ("Medium", "中"),
    ("Low", "低"),
    ("Keep", "保留"),
    ("Temporary files and caches. Safe to delete; apps rebuild them when needed.", "临时文件和缓存。可以安全删除，应用会在需要时自动重建。"),
    ("Games, launchers and apps Windows doesn't need. Uninstall the ones you don't use.", "Windows 运行不需要的游戏、启动器和应用。卸载你不用的即可。"),
    ("Installed software and app data. Check if you still use it before uninstalling.", "已安装的软件和应用数据。卸载前请确认你是否还在使用。"),
    ("Your own files. Only you can decide; review them yourself.", "你自己的文件。只有你能决定，请自行检查。"),
    ("Needed by Windows, drivers or installers. Don't delete these manually.", "Windows、驱动程序或安装程序需要这些文件。请勿手动删除。"),
    ("Priority {0} - {1}", "优先级 {0} - {1}"),
    ("Priority levels", "优先级说明"),

    // ---- Shared rule notes
    ("Browser cache. Safe to delete; pages just load a bit slower the first time. Close the browser first for best results.", "浏览器缓存。可以安全删除，只是网页第一次打开会稍慢一些。最好先关闭浏览器。"),
    ("Cache folder of an app. Safe to delete; the app rebuilds it. Close the app first.", "应用的缓存文件夹。可以安全删除，应用会自动重建。请先关闭该应用。"),
    ("Graphics shader cache. Rebuilt automatically by games (first launch may stutter briefly).", "图形着色器缓存。游戏会自动重建（首次启动可能短暂卡顿）。"),
    ("Developer package cache. Safe to delete; packages are re-downloaded when a project needs them.", "开发者软件包缓存。可以安全删除，项目需要时会重新下载。"),
    ("Leftovers from a Windows upgrade/installation. Remove with Disk Cleanup → 'Clean up system files'.", "Windows 升级/安装的残留文件。请用“磁盘清理”→“清理系统文件”删除。"),

    // ---- Junk rules
    ("Recycle Bin", "回收站"),
    ("Files you already deleted. Emptying the Recycle Bin frees this space for good.", "你已经删除的文件。清空回收站即可彻底释放这些空间。"),
    ("Windows temp files", "Windows 临时文件"),
    ("Temporary files from installers and Windows services. Files in use are skipped. Needs administrator rights.", "安装程序和 Windows 服务产生的临时文件。正在使用的文件会被跳过。需要管理员权限。"),
    ("User temp files", "用户临时文件"),
    ("Temporary files created by apps. Safe to clear; files in use are skipped automatically.", "应用创建的临时文件。可以安全清理，正在使用的文件会自动跳过。"),
    ("Windows Update download cache", "Windows 更新下载缓存"),
    ("Update packages that are already installed. Windows re-downloads anything it still needs. Needs administrator rights.", "已安装的更新包。Windows 会重新下载仍需要的内容。需要管理员权限。"),
    ("Delivery Optimization cache", "传递优化缓存"),
    ("Update files cached to share with other PCs. Safe to clear (administrator).", "为与其他电脑共享而缓存的更新文件。可以安全清理（需管理员）。"),
    ("Previous Windows installation", "以前的 Windows 安装"),
    ("Left over after a Windows upgrade. Remove it with Disk Cleanup → 'Clean up system files' → 'Previous Windows installation(s)'. You lose the option to roll back.", "Windows 升级后留下的文件。请用“磁盘清理”→“清理系统文件”→“以前的 Windows 安装”删除。删除后将无法回退到旧版本。"),
    ("Windows upgrade temp files", "Windows 升级临时文件"),
    ("Windows installation files (ESD)", "Windows 安装文件 (ESD)"),
    ("AMD driver installer leftovers", "AMD 驱动安装残留"),
    ("NVIDIA driver installer leftovers", "NVIDIA 驱动安装残留"),
    ("Extracted driver setup files. Safe to delete after the driver is installed.", "解压出的驱动安装文件。驱动安装完成后可以安全删除。"),
    ("System crash dumps", "系统崩溃转储"),
    ("Memory dumps from past crashes; only useful for debugging.", "以往崩溃时的内存转储，仅用于调试。"),
    ("Kernel crash reports", "内核崩溃报告"),
    ("Diagnostic dumps from past driver/GPU hangs; only useful for debugging.", "以往驱动/显卡卡死时的诊断转储，仅用于调试。"),
    ("Windows servicing logs", "Windows 维护日志"),
    ("Log files from Windows updates. Safe to delete (administrator).", "Windows 更新产生的日志文件。可以安全删除（需管理员）。"),
    ("Windows Error Reporting files", "Windows 错误报告文件"),
    ("Crash reports queued for Microsoft. Safe to delete.", "等待发送给微软的崩溃报告。可以安全删除。"),
    ("NVIDIA driver downloads", "NVIDIA 驱动下载"),
    ("Downloaded driver installers. Safe to delete.", "已下载的驱动安装程序。可以安全删除。"),
    ("NVIDIA App update downloads", "NVIDIA App 更新下载"),
    ("Downloaded driver/app installers that are already applied. Safe to delete.", "已安装过的驱动/应用安装包。可以安全删除。"),
    ("ByteDance/CapCut installer cache", "字节跳动/剪映安装缓存"),
    ("Cached installer packages of CapCut and other ByteDance apps. Safe to delete.", "剪映 (CapCut) 等字节跳动应用缓存的安装包。可以安全删除。"),
    ("Unity web player cache", "Unity 网页播放器缓存"),
    ("Unity cache", "Unity 缓存"),
    ("App crash dumps", "应用崩溃转储"),
    ("Memory dumps from crashed apps. Safe to delete.", "应用崩溃时的内存转储。可以安全删除。"),
    ("Error reports", "错误报告"),
    ("Internet cache", "Internet 缓存"),
    ("Cached web content used by Windows and older apps. Safe to delete.", "Windows 和旧版应用使用的网页缓存。可以安全删除。"),
    ("DirectX shader cache", "DirectX 着色器缓存"),
    ("NVIDIA shader cache", "NVIDIA 着色器缓存"),
    ("AMD shader cache", "AMD 着色器缓存"),
    ("Chrome cache", "Chrome 缓存"),
    ("Chrome code cache", "Chrome 代码缓存"),
    ("Chrome GPU cache", "Chrome GPU 缓存"),
    ("Chrome site storage cache", "Chrome 网站存储缓存"),
    ("Edge cache", "Edge 缓存"),
    ("Edge code cache", "Edge 代码缓存"),
    ("Edge GPU cache", "Edge GPU 缓存"),
    ("Edge site storage cache", "Edge 网站存储缓存"),
    ("Brave cache", "Brave 缓存"),
    ("Brave code cache", "Brave 代码缓存"),
    ("Brave site storage cache", "Brave 网站存储缓存"),
    ("Vivaldi cache", "Vivaldi 缓存"),
    ("Firefox cache", "Firefox 缓存"),
    ("Opera cache", "Opera 缓存"),
    ("Spotify cache", "Spotify 缓存"),
    ("Streaming cache (also removes songs downloaded for offline use).", "在线播放缓存（也会删除为离线收听下载的歌曲）。"),
    ("Teams cache", "Teams 缓存"),
    ("Steam web cache", "Steam 网页缓存"),
    ("Epic launcher web cache", "Epic 启动器网页缓存"),
    ("Steam app cache", "Steam 应用缓存"),
    ("Steam crash dumps", "Steam 崩溃转储"),
    ("Crash dumps. Safe to delete.", "崩溃转储。可以安全删除。"),
    ("Steam logs", "Steam 日志"),
    ("Log files. Safe to delete.", "日志文件。可以安全删除。"),
    ("Steam shader cache", "Steam 着色器缓存"),
    ("Steam unfinished downloads", "Steam 未完成的下载"),
    ("Partially downloaded updates. Steam re-downloads them if needed.", "下载了一部分的更新。需要时 Steam 会重新下载。"),
    ("Steam temp files", "Steam 临时文件"),
    ("Temporary update files. Safe to delete.", "临时更新文件。可以安全删除。"),
    ("npm cache", "npm 缓存"),
    ("Yarn cache", "Yarn 缓存"),
    ("pnpm store", "pnpm 存储"),
    ("pip cache", "pip 缓存"),
    ("Go build cache", "Go 构建缓存"),
    ("Playwright browsers", "Playwright 浏览器"),
    ("NuGet package cache", "NuGet 软件包缓存"),
    ("Gradle cache", "Gradle 缓存"),
    ("Maven repository cache", "Maven 仓库缓存"),
    ("Cargo registry cache", "Cargo 注册表缓存"),
    ("Tool caches (.cache)", "工具缓存 (.cache)"),
    ("Caches of developer/AI tools (e.g. downloaded models). Re-downloaded when needed.", "开发者/AI 工具的缓存（例如下载的模型）。需要时会重新下载。"),
    ("node_modules (reinstallable)", "node_modules（可重新安装）"),
    ("JavaScript dependencies of a project. Run 'npm install' to get them back.", "项目的 JavaScript 依赖。运行 'npm install' 即可恢复。"),
    ("Store app web cache", "应用商店应用网页缓存"),
    ("Store app cache", "应用商店应用缓存"),
    ("App cache", "应用缓存"),
    ("App code cache", "应用代码缓存"),
    ("App GPU cache", "应用 GPU 缓存"),

    // ---- Games
    ("Steam game", "Steam 游戏"),
    ("Uninstall from Steam (Library → right-click → Manage → Uninstall) to free this space.", "在 Steam 中卸载（库 → 右键 → 管理 → 卸载）即可释放空间。"),
    ("Epic Games item", "Epic Games 项目"),
    ("Uninstall from the Epic Games Launcher (Library → ... → Uninstall).", "在 Epic Games 启动器中卸载（库 → ... → 卸载）。"),
    ("Uninstall from the Epic Games Launcher.", "在 Epic Games 启动器中卸载。"),
    ("Riot game", "Riot 游戏"),
    ("Uninstall via Settings → Apps.", "通过“设置”→“应用”卸载。"),
    ("GOG game", "GOG 游戏"),
    ("Uninstall from GOG Galaxy.", "在 GOG Galaxy 中卸载。"),
    ("Uninstall from GOG Galaxy or Settings → Apps.", "在 GOG Galaxy 或“设置”→“应用”中卸载。"),
    ("Ubisoft game", "育碧游戏"),
    ("Uninstall from Ubisoft Connect.", "在 Ubisoft Connect 中卸载。"),
    ("EA game", "EA 游戏"),
    ("Uninstall from the EA app.", "在 EA app 中卸载。"),
    ("EA / Origin game", "EA / Origin 游戏"),
    ("Xbox / Game Pass game", "Xbox / Game Pass 游戏"),
    ("Uninstall from the Xbox app or Settings → Apps.", "在 Xbox 应用或“设置”→“应用”中卸载。"),
    ("Xbox / Store game", "Xbox / 应用商店游戏"),
    ("Game", "游戏"),
    ("Uninstall it if you no longer play it.", "如果不再玩了就卸载它。"),
    ("Roblox", "Roblox"),
    ("Uninstall via Settings → Apps if unused.", "如不使用，可通过“设置”→“应用”卸载。"),
    ("Minecraft data", "Minecraft 数据"),
    ("Game files, worlds and mods. Back up saves before deleting.", "游戏文件、世界存档和模组。删除前请备份存档。"),

    // ---- Personal
    ("Downloads", "下载"),
    ("Often full of installers and archives you no longer need. Sort by size and clean it yourself.", "这里常常堆满不再需要的安装包和压缩包。按大小排序后自行清理。"),
    ("Videos", "视频"),
    ("Your videos. Consider moving them to another drive or cloud storage.", "你的视频。可以考虑移到其他磁盘或云存储。"),
    ("Pictures", "图片"),
    ("Your photos. Consider moving them to another drive or cloud storage.", "你的照片。可以考虑移到其他磁盘或云存储。"),
    ("Music", "音乐"),
    ("Your music library.", "你的音乐库。"),
    ("Documents", "文档"),
    ("Your documents (games sometimes store large saves/mods here too).", "你的文档（游戏有时也会在这里存放较大的存档/模组）。"),
    ("Desktop", "桌面"),
    ("Files on your desktop.", "桌面上的文件。"),
    ("OneDrive", "OneDrive"),
    ("Synced files. Use 'Free up space' in OneDrive to make files cloud-only (cloud-only files are not counted here).", "同步的文件。可在 OneDrive 中使用“释放空间”让文件仅保存在云端（仅云端文件不计入此处）。"),

    // ---- System
    ("Windows", "Windows"),
    ("The operating system. Never delete files here manually. Tip: run 'Dism /Online /Cleanup-Image /StartComponentCleanup' as administrator to shrink WinSxS. Hard links inside WinSxS are counted only once.", "操作系统本身。切勿手动删除这里的文件。提示：以管理员身份运行 'Dism /Online /Cleanup-Image /StartComponentCleanup' 可以缩小 WinSxS。WinSxS 中的硬链接只计算一次。"),
    ("Microsoft Store apps", "Microsoft Store 应用"),
    ("Store apps and games. Remove them via Settings → Apps → Installed apps. Usually only readable as administrator.", "应用商店的应用和游戏。请通过“设置”→“应用”→“已安装的应用”删除。通常需要管理员权限才能读取。"),
    ("Installer package cache", "安装包缓存"),
    ("Used by Visual Studio, .NET, etc. to repair and uninstall. Deleting it breaks uninstallers.", "Visual Studio、.NET 等用它来修复和卸载。删除会导致卸载程序失效。"),
    ("Windows program data", "Windows 程序数据"),
    ("Windows components (Defender, search index, etc.). Keep.", "Windows 组件（Defender、搜索索引等）。请保留。"),
    ("System Restore points", "系统还原点"),
    ("Shrink via Control Panel → System → System protection → Configure → Max usage. Only readable as administrator.", "可通过“控制面板”→“系统”→“系统保护”→“配置”→“最大使用量”缩小。仅管理员可读取。"),
    ("Recovery files", "恢复文件"),
    ("Windows recovery environment. Keep.", "Windows 恢复环境。请保留。"),
    ("Store app data", "应用商店应用数据"),
    ("Data of Microsoft Store apps (including WSL Linux distros). Removed when you uninstall the app.", "Microsoft Store 应用的数据（包括 WSL Linux 发行版）。卸载应用时会一并删除。"),

    // ---- Fallback classifications
    ("System component: {0}", "系统组件：{0}"),
    ("Part of Windows, drivers or shared runtimes. Keep it.", "属于 Windows、驱动程序或共享运行库。请保留。"),
    ("Program: {0}", "程序：{0}"),
    ("App data: {0}", "应用数据：{0}"),
    ("Not required by Windows. If you don't use it, uninstall it (button below or Settings → Apps) instead of deleting the folder.", "Windows 运行不需要它。如果不用，请卸载（下方按钮或“设置”→“应用”），不要直接删除文件夹。"),
    ("Installed software. Check whether you still use it, and uninstall it properly instead of deleting the folder.", "已安装的软件。确认是否还在使用，并通过正规方式卸载，不要直接删除文件夹。"),
    ("Settings and data stored by an app. Usually removed when that app is uninstalled; deleting it by hand can reset or break the app.", "应用保存的设置和数据。通常在卸载该应用时一并删除；手动删除可能导致应用被重置或无法使用。"),
    ("Folder: {0}", "文件夹：{0}"),
    ("A random hex-named folder at the drive root is usually a leftover from an installer or update that extracted files here and didn't clean up. Check its contents; it's normally safe to delete.", "磁盘根目录下随机十六进制名称的文件夹，通常是安装程序或更新解压文件后未清理的残留。检查内容后一般可以安全删除。"),
    ("A folder at the top of the drive that the rules don't recognise. Check what created it before removing it.", "磁盘根目录下一个规则无法识别的文件夹。删除前请先确认是什么程序创建的。"),
    ("Tool data: {0}", "工具数据：{0}"),
    ("Settings, toolchains or caches of a developer tool or app (dot-folder). Removing it uninstalls or resets that tool.", "开发工具或应用的设置、工具链或缓存（以点开头的文件夹）。删除会卸载或重置该工具。"),
    ("User folder: {0}", "用户文件夹：{0}"),
    ("A folder in your user profile. Review its contents yourself.", "你的用户目录中的文件夹。请自行检查其内容。"),

    // ---- Large files
    ("Hibernation file. To reclaim it, run 'powercfg -h off' in an administrator terminal (turns off hibernate and Fast Startup).", "休眠文件。如需释放空间，请在管理员终端中运行 'powercfg -h off'（会关闭休眠和快速启动）。"),
    ("Virtual memory file. Can be resized under System → Advanced system settings → Performance → Virtual memory.", "虚拟内存文件。可在“系统”→“高级系统设置”→“性能”→“虚拟内存”中调整大小。"),
    ("Crash dump from a past system crash. Safe to delete.", "以往系统崩溃的转储文件。可以安全删除。"),
    ("Installer or archive in Downloads. Usually safe to delete once installed/extracted.", "“下载”中的安装包或压缩包。安装/解压后通常可以安全删除。"),
    ("Inside: {0}", "位于：{0}"),
    ("Not recognised. Check what it is before deleting.", "无法识别。删除前请先确认它是什么。"),

    // ---- Top bar
    ("Disk Space Optimizer", "磁盘空间优化器"),
    ("Drive:", "磁盘："),
    ("Cancel", "取消"),
    ("Rescan", "重新扫描"),
    ("Scan drive", "扫描磁盘"),
    ("Running as administrator", "正在以管理员身份运行"),
    ("Restart as administrator", "以管理员身份重启"),
    ("Needed to scan protected folders and clean Windows\\Temp or the Windows Update cache.", "扫描受保护的文件夹以及清理 Windows\\Temp 或 Windows 更新缓存时需要。"),
    ("Administrator restart was cancelled.", "已取消以管理员身份重启。"),
    ("Theme:", "主题："),
    ("System", "跟随系统"),
    ("Light", "浅色"),
    ("Dark", "深色"),
    ("Language:", "语言："),
    ("{0} used of {1}  -  {2} free", "已用 {0} / 共 {1}  -  可用 {2}"),
    ("Scanning... {0} files, {1} counted, {2}s", "正在扫描... {0} 个文件，已统计 {1}，{2} 秒"),
    ("Cleaning... {0} of {1} folders", "正在清理... 第 {0} / {1} 个文件夹"),
    ("Show:", "显示："),

    // ---- Status messages
    ("Scan finished in {0}s.", "扫描完成，用时 {0} 秒。"),
    ("Scan cancelled - results are partial.", "扫描已取消，结果不完整。"),
    (" {0} folders couldn't be read.", " 有 {0} 个文件夹无法读取。"),
    (" {0} folders couldn't be read (restart as administrator to include them).", " 有 {0} 个文件夹无法读取（以管理员身份重启即可包含它们）。"),
    (" {0} of WinSxS hard links were counted only once.", " WinSxS 中 {0} 的硬链接只计算了一次。"),
    ("Recycle Bin emptied - freed {0}.", "回收站已清空，释放了 {0}。"),
    ("Could not empty the Recycle Bin: {0}", "无法清空回收站：{0}"),
    ("Freed {0} from {1} folder(s), {2} items deleted.", "已从 {1} 个文件夹释放 {0}，删除了 {2} 项。"),
    (" {0} skipped because they're in use or need administrator rights.", " 有 {0} 项因正在使用或需要管理员权限而被跳过。"),
    (" Items are in the Recycle Bin: empty it to actually free the space.", " 内容已移到回收站：清空回收站后才会真正释放空间。"),
    ("Deleted {0} ({1}).", "已删除 {0}（{1}）。"),
    (" It is in the Recycle Bin until you empty it.", " 清空回收站前它仍在回收站中。"),
    ("Couldn't delete {0}: {1}", "无法删除 {0}：{1}"),
    ("Emptying Recycle Bin...", "正在清空回收站..."),
    ("Cleaning {0} folder(s)...", "正在清理 {0} 个文件夹..."),
    ("Started the uninstaller for {0}. Rescan when it's finished to update the sizes.", "已启动 {0} 的卸载程序。完成后请重新扫描以更新大小。"),
    ("Couldn't start the uninstaller: {0}", "无法启动卸载程序：{0}"),

    // ---- Main views
    ("Scanning the drive. This can take a few minutes on a full disk...", "正在扫描磁盘。磁盘很满时可能需要几分钟..."),
    ("Pick a drive and press \"Scan drive\" to see what is using your storage.", "选择一个磁盘，然后点击“扫描磁盘”，看看是什么占用了你的空间。"),
    ("Cleanup priorities", "清理优先级"),
    ("Folder explorer", "文件夹浏览"),
    ("Largest files", "最大的文件"),
    ("Treemap", "空间分布图"),
    ("{0}  -  {1}. Each block is a folder, sized by the space it uses. Click to select, double-click to open.", "{0}  -  {1}。每个方块代表一个文件夹，面积与它占用的空间成正比。单击选择，双击打开。"),
    ("Search:", "搜索："),
    ("Sorted by priority (P1 = delete first), then size. Click a row for details and actions.", "按优先级（P1 = 优先删除）和大小排序。点击一行查看详情和操作。"),
    ("Clean {0} selected junk folders ({1})", "清理选中的 {0} 个垃圾文件夹（{1}）"),
    ("Select all junk", "全选垃圾"),
    ("Select none", "全不选"),
    ("Delete permanently", "永久删除"),
    ("Junk is rebuilt automatically, so it is deleted for good by default. Untick to send it to the Recycle Bin instead (frees no space until you empty it).", "垃圾文件会自动重建，所以默认永久删除。取消勾选则移到回收站（清空回收站前不会释放空间）。"),
    ("Priority", "优先级"),
    ("Size", "大小"),
    ("What it is", "这是什么"),
    ("Location", "位置"),
    ("Include in bulk clean", "加入批量清理"),
    ("Up", "上一级"),
    ("{0}  -  {1} in {2} files. Double-click a folder to open it.", "{0}  -  {1}，共 {2} 个文件。双击文件夹即可打开。"),
    ("Name", "名称"),
    ("Share of folder", "占文件夹比例"),
    ("Files", "文件数"),
    ("(files directly in this folder)", "（直接位于此文件夹中的文件）"),
    ("[dir] {0}", "[文件夹] {0}"),
    ("[locked] {0}", "[无法读取] {0}"),
    ("Files of {0} or more, largest first.", "大于等于 {0} 的文件，从大到小排列。"),
    ("File", "文件"),

    // ---- Details panel
    ("Details", "详情"),
    ("Select an item in the list to see what it is and what you can do with it.", "在列表中选择一项，查看它是什么以及可以做什么。"),
    ("Whole folder is {0}; items inside it are listed separately.", "整个文件夹为 {0}；其中部分内容已单独列出。"),
    ("Registered program: {0}", "已注册的程序：{0}"),
    ("Actions", "操作"),
    ("Open in Explorer", "在资源管理器中打开"),
    ("Delete permanently (frees space right away)", "永久删除（立即释放空间）"),
    ("Items go to the Recycle Bin; the space is freed when you empty it.", "内容会移到回收站；清空回收站后才会释放空间。"),
    ("Clean contents...", "清理内容..."),
    ("Empty Recycle Bin...", "清空回收站..."),
    ("Open Disk Cleanup", "打开磁盘清理"),
    ("In Disk Cleanup, click 'Clean up system files' and tick the matching entry.", "在“磁盘清理”中点击“清理系统文件”，然后勾选对应的项目。"),
    ("Uninstall {0}...", "卸载 {0}..."),
    ("Uninstall in Steam...", "在 Steam 中卸载..."),
    ("Opens Steam's own uninstall dialog for this game.", "打开 Steam 自带的卸载窗口来卸载这个游戏。"),
    ("Open Installed apps (Settings)", "打开“已安装的应用”（设置）"),
    ("Personal files are never deleted in bulk. Open the folder and decide yourself.", "个人文件绝不会被批量删除。请打开文件夹自行决定。"),
    ("Don't delete this manually.", "请勿手动删除。"),
    ("Show in folder explorer", "在文件夹浏览中显示"),
    ("{0} files, {1} subfolders", "{0} 个文件，{1} 个子文件夹"),
    ("This folder couldn't be read (access denied). Run as administrator to include it.", "无法读取此文件夹（拒绝访问）。以管理员身份运行即可包含它。"),
    ("Show in cleanup list", "在清理列表中显示"),
    ("Select a file to see details.", "选择一个文件以查看详情。"),
    ("Show in Explorer", "在资源管理器中显示"),
    ("The file goes to the Recycle Bin; the space is freed when you empty it.", "文件会移到回收站；清空回收站后才会释放空间。"),
    ("Delete file...", "删除文件..."),

    // ---- Confirmation dialogs
    ("PERMANENTLY deleted. This cannot be undone.", "永久删除，且无法撤销。"),
    ("moved to the Recycle Bin.", "移到回收站。"),
    ("Clean folder contents?", "清理文件夹内容？"),
    ("Everything inside\n{0}\n({1}) will be {2}\nThe folder itself is kept. Files in use are skipped.", "以下文件夹中的所有内容\n{0}\n（{1}）将被{2}\n文件夹本身会保留。正在使用的文件会被跳过。"),
    ("Clean", "清理"),
    ("Clean selected junk?", "清理选中的垃圾？"),
    ("The contents of {0} junk folders ({1}) will be {2}\n\n{3}\nThe folders themselves are kept. Files in use are skipped.", "{0} 个垃圾文件夹中的内容（{1}）将被{2}\n\n{3}\n文件夹本身会保留。正在使用的文件会被跳过。"),
    ("  ... and {0} more\n", "  ……以及另外 {0} 个\n"),
    ("Clean all", "全部清理"),
    ("Empty the Recycle Bin?", "清空回收站？"),
    ("All items in the Recycle Bin on {0} ({1}) will be permanently deleted. This cannot be undone.", "{0} 上回收站中的所有内容（{1}）将被永久删除，且无法撤销。"),
    ("Empty Recycle Bin", "清空回收站"),
    ("this program", "此程序"),
    ("Uninstall program?", "卸载程序？"),
    ("This starts the official uninstaller of\n{0}\nFollow its steps to remove the program.", "这将启动以下程序的官方卸载程序：\n{0}\n请按照其步骤完成卸载。"),
    ("Start uninstaller", "启动卸载程序"),
    ("Delete file?", "删除文件？"),
    ("{0}\n({1}) will be {2}", "{0}\n（{1}）将被{2}"),
    ("Delete", "删除"),    // ---- Updates and About
    ("About", "关于"),
    ("Check for updates", "检查更新"),
    ("Checking for updates...", "正在检查更新..."),
    ("Update available", "有可用更新"),
    ("Version {0} is out (you have {1}). Click to open the download page.", "版本 {0} 已发布（你当前是 {1}）。点击打开下载页面。"),
    ("Version {0} is available. Click \"Update available\" to download it.", "版本 {0} 已可用。点击“有可用更新”进行下载。"),
    ("You have the latest version ({0}).", "已是最新版本（{0}）。"),
    ("Could not check for updates: {0}", "无法检查更新：{0}"),
    ("Version {0}", "版本 {0}"),
    ("A tiny, fast Windows app that scans your drive, finds what is eating your storage and tells you what is safe to delete. Junk first.", "一个小巧快速的 Windows 应用：扫描你的磁盘，找出占用空间的内容，并告诉你哪些可以安全删除。垃圾优先。"),
    ("Free and open source (MIT license). No install, no account, no ads, no telemetry.", "免费开源（MIT 许可证）。无需安装，无需账号，无广告，无遥测。"),
    ("Made by WhyFii with Rust and egui.", "由 WhyFii 使用 Rust 和 egui 制作。"),
    ("GitHub repository", "GitHub 仓库"),
    ("All releases", "所有版本"),
    ("Report a problem or suggest a rule", "报告问题或建议规则"),
    ("Check for updates once a day", "每天检查一次更新"),
    ("The check only asks GitHub for the latest version number. Nothing about you or your files is sent.", "检查只会向 GitHub 查询最新版本号，不会发送任何关于你或你文件的信息。"),
    ("{0} min ago", "{0} 分钟前"),
    ("{0} h ago", "{0} 小时前"),
    ("Last checked: {0}", "上次检查：{0}"),
    // ---- Linux
    ("{0}\n({1}) will be cleaned with this command, run as administrator:\n{2}\nYour system asks for your password first.", "{0}\n（{1}）将以管理员身份运行以下命令进行清理：\n{2}\n系统会先要求你输入密码。"),
    ("AI model cache", "AI 模型缓存"),
    ("AI models downloaded with Ollama. Remove the ones you don't use with 'ollama rm <model>'.", "用 Ollama 下载的 AI 模型。用 'ollama rm <模型>' 删除不用的模型。"),
    ("APT package cache", "APT 软件包缓存"),
    ("Boot files and kernels", "启动文件和内核"),
    ("Bottles (Windows apps)", "Bottles（Windows 应用）"),
    ("Cache folder of an app (~/.cache). Safe to delete; the app rebuilds it. Close the app first.", "应用的缓存文件夹（~/.cache）。可以安全删除，应用会重新生成。请先关闭该应用。"),
    ("Cache: {0}", "缓存：{0}"),
    ("Chromium cache", "Chromium 缓存"),
    ("Clean with system tool...", "用系统工具清理..."),
    ("Cleared automatically when the computer restarts. Don't delete files here by hand while apps are running.", "电脑重启时会自动清空。应用运行时请勿手动删除这里的文件。"),
    ("Configuration of the system and its services. Keep.", "系统及其服务的配置。请保留。"),
    ("Copies of downloaded snap packages. Safe to delete; your system asks for your password.", "已下载的 snap 软件包副本。可以安全删除；系统会要求你输入密码。"),
    ("Crash reports from the system's error reporter. Safe to delete; your system asks for your password.", "系统错误报告程序生成的崩溃报告。可以安全删除；系统会要求你输入密码。"),
    ("Crash reports", "崩溃报告"),
    ("Created by the file system check. Usually empty; keep it.", "由文件系统检查创建，通常为空。请保留。"),
    ("Docker data", "Docker 数据"),
    ("Downloaded .deb packages that are already installed. Cleaned with 'apt-get clean'; your system asks for your password.", "已安装过的 .deb 安装包。用 'apt-get clean' 清理；系统会要求你输入密码。"),
    ("Downloaded AI models. Safe to delete, but programs download them again (often several GB) when they need them.", "已下载的 AI 模型。可以安全删除，但程序需要时会重新下载（通常有好几 GB）。"),
    ("Files you already deleted. Emptying the Trash frees this space for good.", "你已经删除的文件。清空回收站后才会真正释放这些空间。"),
    ("Flatpak repository", "Flatpak 仓库"),
    ("Flatpak runtimes", "Flatpak 运行时"),
    ("Home folder of the administrator account. Only readable as root.", "管理员账户的主文件夹。只有 root 才能读取。"),
    ("Images, containers and volumes. Free space with 'docker system prune' instead of deleting files.", "镜像、容器和卷。请用 'docker system prune' 释放空间，不要直接删除文件。"),
    ("Installed snaps and their older revisions. Remove snaps you don't use with 'snap remove'; snap keeps up to 2 old revisions of each.", "已安装的 snap 及其旧版本。用 'snap remove' 删除不用的 snap；每个 snap 最多保留 2 个旧版本。"),
    ("Kernels and the boot loader. Old kernels are removed with 'sudo apt autoremove'.", "内核和启动引导程序。旧内核可用 'sudo apt autoremove' 删除。"),
    ("Libraries that Flatpak apps run on. Run 'flatpak uninstall --unused' to remove runtimes no app needs anymore.", "Flatpak 应用运行所需的库。运行 'flatpak uninstall --unused' 可删除不再被任何应用使用的运行时。"),
    ("Log files of the system and its services. Old logs are rotated and removed automatically.", "系统及其服务的日志文件。旧日志会自动轮换和删除。"),
    ("Memory dumps from crashed programs; only useful for debugging. Your system asks for your password to delete them.", "程序崩溃时生成的内存转储，仅用于调试。删除时系统会要求你输入密码。"),
    ("Mesa shader cache", "Mesa 着色器缓存"),
    ("Not required by the system. If you don't use it, uninstall it (button below or the software store) instead of deleting the folder.", "系统运行不需要它。如果不用，请卸载（下方按钮或软件商店），不要直接删除文件夹。"),
    ("Old system logs. Shrunk to 100 MB with 'journalctl --vacuum-size=100M'; your system asks for your password.", "旧的系统日志。用 'journalctl --vacuum-size=100M' 缩减到 100 MB；系统会要求你输入密码。"),
    ("Ollama models", "Ollama 模型"),
    ("Part of the desktop or the system. Keep it.", "桌面环境或系统的一部分。请保留。"),
    ("Programs and libraries installed by the package manager. Remove programs with the software store or 'sudo apt remove', never by deleting files.", "由软件包管理器安装的程序和库。请用软件商店或 'sudo apt remove' 删除程序，切勿直接删除文件。"),
    ("Proton game data", "Proton 游戏数据"),
    ("Recovered file fragments", "恢复的文件碎片"),
    ("Root user's home", "root 用户主文件夹"),
    ("Run system cleanup?", "运行系统清理？"),
    ("Run", "运行"),
    ("Running {0}... (your system asks for your password)", "正在运行 {0}...（系统会要求你输入密码）"),
    ("Runs '{0}' as administrator; your system asks for your password.", "以管理员身份运行 '{0}'；系统会要求你输入密码。"),
    ("Shared storage of all Flatpak apps and runtimes. Files are hard-linked into the apps and counted only once, so their size may show up here or under the apps.", "所有 Flatpak 应用和运行时共用的存储。文件以硬链接方式放入各应用，只计算一次，所以它们的大小可能显示在这里，也可能显示在应用下。"),
    ("Small previews of your pictures and videos. Safe to delete; they are recreated when you open the folders again.", "图片和视频的小预览图。可以安全删除；再次打开文件夹时会重新生成。"),
    ("Snap download cache", "Snap 下载缓存"),
    ("Snap packages", "Snap 软件包"),
    ("Swap file (virtual memory) used by Linux. Keep it; resize it only if you know how.", "Linux 使用的交换文件（虚拟内存）。请保留；只有在你清楚如何操作时才调整大小。"),
    ("System cleanup didn't run: {0}", "系统清理未运行：{0}"),
    ("System cleanup finished - freed {0}.", "系统清理完成，释放了 {0}。"),
    ("System logs (journal)", "系统日志（journal）"),
    ("System logs", "系统日志"),
    ("System programs", "系统程序"),
    ("System settings", "系统设置"),
    ("Temporary files", "临时文件"),
    ("Thumbnail cache", "缩略图缓存"),
    ("Trash", "回收站"),
    ("Windows compatibility folders of Proton games, often with save games inside. Steam removes a game's folder when you uninstall the game.", "Proton 游戏的 Windows 兼容文件夹，里面常有游戏存档。卸载游戏时 Steam 会删除对应的文件夹。"),
    ("Windows programs installed with Wine. Uninstall them with 'wine uninstaller', or delete the whole folder if you no longer need any of them.", "用 Wine 安装的 Windows 程序。用 'wine uninstaller' 卸载；如果都不再需要，可以删除整个文件夹。"),
    ("Windows programs run with Bottles. Remove the bottles you don't need in the Bottles app.", "用 Bottles 运行的 Windows 程序。在 Bottles 应用中删除不需要的 bottle。"),
    ("Wine prefix", "Wine 前缀"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Unescape the few escapes used in our string literals.
    fn unescape(s: &str) -> String {
        s.replace("\\n", "\n").replace("\\\"", "\"").replace("\\\\", "\\")
    }

    /// Every literal passed to tr()/trf()/lbl()/note() in the given source.
    fn literals(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for f in ["tr(", "trf(", "lbl(", "note("] {
            let mut from = 0;
            while let Some(pos) = src[from..].find(f) {
                let at = from + pos;
                from = at + f.len();
                let prev = src[..at].chars().next_back().unwrap_or(' ');
                if prev.is_alphanumeric() || prev == '_' {
                    continue;
                }
                // The string may start on the next line: `trf(\n    "..."`.
                let after = src[from..].trim_start();
                let Some(body) = after.strip_prefix('"') else { continue };
                let mut end = 0;
                let bytes = body.as_bytes();
                while end < bytes.len() && !(bytes[end] == b'"' && (end == 0 || bytes[end - 1] != b'\\' || (end >= 2 && bytes[end - 2] == b'\\'))) {
                    end += 1;
                }
                out.push(unescape(&body[..end]));
            }
        }
        out
    }

    #[test]
    fn every_ui_string_is_translated_in_every_language() {
        let mut keys: Vec<String> = Vec::new();
        for src in [include_str!("main.rs"), include_str!("rules.rs"), include_str!("rules_linux.rs")] {
            keys.extend(literals(src));
        }
        keys.extend(crate::rules::rule_texts().into_iter().map(String::from));
        assert!(keys.len() > 200, "parser found too few strings: {}", keys.len());
        for l in [Lang::Zh, Lang::Id] {
            let missing: Vec<&String> = keys.iter().filter(|k| !k.is_empty() && !map(l).contains_key(k.as_str())).collect();
            assert!(missing.is_empty(), "missing {} translations:\n{missing:#?}", l.native_name());
            // No stale entries either: every table key is used somewhere.
            let unused: Vec<&str> = l.table().iter().map(|e| e.0).filter(|k| !keys.iter().any(|x| x == k)).collect();
            assert!(unused.is_empty(), "unused {} entries:\n{unused:#?}", l.native_name());
            assert_eq!(map(l).len(), l.table().len(), "duplicate keys in the {} table", l.native_name());
        }
    }

    #[test]
    fn translations_keep_their_placeholders() {
        for l in [Lang::Zh, Lang::Id] {
            for (en, t) in l.table() {
                for i in 0..6 {
                    let p = format!("{{{i}}}");
                    assert_eq!(en.contains(&p), t.contains(&p), "{}: placeholder {p} mismatch in {en:?}", l.native_name());
                }
                assert_eq!(en.starts_with(' '), t.starts_with(' '), "{}: leading space mismatch in {en:?}", l.native_name());
            }
        }
    }

    #[test]
    fn trf_fills_positional_args_once() {
        set_lang(Lang::En);
        assert_eq!(trf("Freed {0} from {1} folder(s), {2} items deleted.", &[&"1 GB", &3, &"{0}"]), "Freed 1 GB from 3 folder(s), {0} items deleted.");
        set_lang(Lang::Zh);
        assert_eq!(trf("Freed {0} from {1} folder(s), {2} items deleted.", &[&"1 GB", &3, &7]), "已从 3 个文件夹释放 1 GB，删除了 7 项。");
        assert_eq!(tr("not in table"), "not in table");
        set_lang(Lang::Id);
        assert_eq!(trf("Freed {0} from {1} folder(s), {2} items deleted.", &[&"1 GB", &3, &7]), "1 GB dibebaskan dari 3 folder, 7 item dihapus.");
        set_lang(Lang::En);
    }

    fn placeholders(s: &str) -> Vec<usize> {
        (0..6).filter(|i| s.contains(&format!("{{{i}}}"))).collect()
    }

    #[test]
    fn linux_wording_covers_the_same_messages_in_every_language() {
        let ui: Vec<String> = [include_str!("main.rs"), include_str!("rules.rs")].iter().flat_map(|s| literals(s)).collect();
        let keys = |t: &'static [(&'static str, &'static str)]| t.iter().map(|e| e.0).collect::<Vec<_>>();
        let en = Lang::En.linux_table();
        for l in [Lang::Zh, Lang::Id] {
            assert_eq!(keys(en), keys(l.linux_table()), "{}: Linux table must list the same keys as English", l.native_name());
        }
        for l in Lang::ALL {
            for (key, t) in l.linux_table() {
                assert!(ui.iter().any(|k| k == key), "Linux wording for a message the UI doesn't use: {key:?}");
                let (pk, pt) = (placeholders(key), placeholders(t));
                assert!(pt.iter().all(|p| pk.contains(p)), "{}: Linux text adds a placeholder in {key:?}", l.native_name());
                assert_eq!(key.starts_with(' '), t.starts_with(' '), "{}: leading space mismatch in {key:?}", l.native_name());
            }
            for ((_, e), (_, t)) in en.iter().zip(l.linux_table()) {
                assert_eq!(placeholders(e), placeholders(t), "{}: placeholders differ from English in {t:?}", l.native_name());
            }
            assert_eq!(linux_map(l).len(), en.len(), "duplicate keys in the {} Linux table", l.native_name());
        }
    }

    #[test]
    fn linux_locale_picks_the_right_translation() {
        assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh_SG"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh_TW.UTF-8"), None);
        assert_eq!(Lang::from_locale("id_ID.UTF-8"), Some(Lang::Id));
        assert_eq!(Lang::from_locale("id"), Some(Lang::Id));
        assert_eq!(Lang::from_locale("en_US.UTF-8@euro"), Some(Lang::En));
        assert_eq!(Lang::from_locale("de_DE.UTF-8"), None);
    }

    #[test]
    fn windows_language_picks_the_right_translation() {
        assert_eq!(Lang::from_windows_langid(0x0804), Some(Lang::Zh));
        assert_eq!(Lang::from_windows_langid(0x1004), Some(Lang::Zh));
        assert_eq!(Lang::from_windows_langid(0x0404), None); // Traditional Chinese (Taiwan)
        assert_eq!(Lang::from_windows_langid(0x0421), Some(Lang::Id));
        assert_eq!(Lang::from_windows_langid(0x0409), None); // English (US)
    }
}
