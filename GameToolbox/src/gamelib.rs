//! 已安装游戏库扫描：Steam / Epic / GOG / Xbox（XboxGames）。
//!
//! 思路参考 HaloDeck 的 RunningGameTracker + GameLibraryScanner：
//! 不在“全屏 / 内存大小 / 进程名黑名单”一条路上死磕，而是把机器上**已经安装的游戏**
//! 的安装目录（以及部分平台的主 exe）做成一份轻量索引；游戏进程的 exe 路径落在某个
//! 游戏安装目录里，就直接认定为游戏。这样窗口化、低内存、最小化、名字奇怪的独立游戏
//! 也能稳定识别，同时全屏浏览器 / 启动器 / 工具不会被误当成游戏。
//!
//! 扫描在后台线程按需执行，结果只保留路径字符串（几百个游戏通常 <100 KB）。

use crate::native;
use serde_json::Value as Json;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct GameInstall {
    pub platform: &'static str,
    /// 平台记录的游戏显示名（Steam appmanifest / Epic DisplayName / GOG 注册表 / Xbox 配置）
    pub name: String,
    /// 平台游戏 ID（Steam appid / Epic AppName / GOG 数字 ID / Xbox Identity Name）
    pub id: String,
    /// 游戏安装根目录（原始路径）
    pub install_dir: String,
    /// 商店根目录：Steam 为 Steam 主目录（用于解析 `<root>/userdata/...`），其它平台为空
    pub store_root: String,
    norm_root: String,
    norm_exe: String,
}

impl GameInstall {
    fn new(root: &str, exe: &str, platform: &'static str) -> Self {
        Self {
            platform,
            name: String::new(),
            id: String::new(),
            install_dir: root.to_string(),
            store_root: String::new(),
            norm_root: norm_path(root),
            norm_exe: norm_path(exe),
        }
    }

    /// 仅用于按名称 / 商店 ID 匹配存档规则（没有已安装目录时，标准用户目录模板仍可解析）。
    pub fn synthetic(platform: &'static str, name: &str, id: &str) -> Self {
        let mut g = Self::new("", "", platform);
        g.name = name.trim().to_string();
        g.id = id.trim().to_string();
        g
    }

    fn with_meta(
        root: &str,
        exe: &str,
        platform: &'static str,
        name: &str,
        id: &str,
        store_root: &str,
    ) -> Self {
        let mut g = Self::new(root, exe, platform);
        g.name = name.trim().to_string();
        g.id = id.trim().to_string();
        g.store_root = store_root.trim().to_string();
        g
    }
}

#[derive(Clone, Debug, Default)]
pub struct GameLibrary {
    pub games: Vec<GameInstall>,
}

impl GameLibrary {
    /// 用进程 exe 全路径匹配游戏库：先匹配精确主 exe，再匹配“位于安装目录内”。
    /// 多个安装目录嵌套时取最深的那个，避免父目录误归类。
    pub fn match_exe(&self, exe_path: &str) -> Option<&GameInstall> {
        let norm = norm_path(exe_path);
        if norm.len() <= 3 {
            return None;
        }
        let mut exact: Option<&GameInstall> = None;
        let mut prefix: Option<&GameInstall> = None;
        for g in &self.games {
            if !g.norm_exe.is_empty() && norm == g.norm_exe && exact.is_none() {
                exact = Some(g);
            }
            if g.norm_root.len() > 3
                && norm.starts_with(&g.norm_root)
                && norm.as_bytes().get(g.norm_root.len()) == Some(&b'\\')
            {
                if prefix
                    .map(|p| g.norm_root.len() > p.norm_root.len())
                    .unwrap_or(true)
                {
                    prefix = Some(g);
                }
            }
        }
        exact.or(prefix)
    }
}

/// 统一路径格式用于匹配：正斜杠转反斜杠、去首尾空白/引号、去尾部斜杠、转小写。
pub fn norm_path(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_lowercase()
}

fn clean_dir(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn dir_exists(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_dir()
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let s = String::from_utf8_lossy(&bytes);
    Some(s.trim_start_matches('\u{feff}').to_string())
}

fn push_unique_dir(list: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
    let p = clean_dir(raw);
    if p.is_empty() || !dir_exists(&p) {
        return;
    }
    if seen.insert(norm_path(&p)) {
        list.push(p);
    }
}

fn push_game(
    out: &mut Vec<GameInstall>,
    seen: &mut HashSet<(String, String)>,
    g: GameInstall,
) {
    if g.norm_root.len() <= 3 {
        return;
    }
    if seen.insert((g.norm_root.clone(), g.norm_exe.clone())) {
        out.push(g);
    }
}

// ------------------------------------------------------------ VDF / ACF 解析

/// 从行首读取一个 VDF 引号 token，返回 (反转义后的值, 剩余字符串)。
fn quoted_token(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let mut chars = s.char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    let mut end = None;
    for (i, ch) in chars {
        if escaped {
            match ch {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            end = Some(i);
            break;
        } else {
            out.push(ch);
        }
    }
    let end = end?;
    Some((out, &s[end + 1..]))
}

fn vdf_kv(line: &str) -> Option<(String, String)> {
    let (k, rest) = quoted_token(line)?;
    let (v, _) = quoted_token(rest)?;
    Some((k, v))
}

fn parse_libraryfolders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in text.lines().filter_map(vdf_kv) {
        // 新版 libraryfolders.vdf："path" "D:\\SteamLibrary"；
        // 旧版直接是 "1" "D:\\SteamLibrary"（数字键 + 带盘符的路径）。
        let is_modern = k.eq_ignore_ascii_case("path");
        let is_legacy = k.chars().all(|c| c.is_ascii_digit())
            && v.contains(':')
            && (v.contains('\\') || v.contains('/'));
        if is_modern || is_legacy {
            let p = clean_dir(&v);
            if dir_exists(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// 从 appmanifest_*.acf 里取 (appid, name, installdir)。
fn parse_appmanifest(text: &str) -> Option<(String, String, String)> {
    let mut appid = String::new();
    let mut name = String::new();
    let mut installdir = String::new();
    for (k, v) in text.lines().filter_map(vdf_kv) {
        if k.eq_ignore_ascii_case("appid") {
            appid = v;
        } else if k.eq_ignore_ascii_case("name") {
            name = v;
        } else if k.eq_ignore_ascii_case("installdir") {
            installdir = v;
        }
    }
    if installdir.trim().is_empty() {
        return None;
    }
    Some((appid, name, installdir))
}

/// Steam appmanifest 的 StateFlags 第 3 位（值 4）= 已完整安装；缺失时不据此过滤。
fn appmanifest_is_incomplete(text: &str) -> bool {
    for (k, v) in text.lines().filter_map(vdf_kv) {
        if k.eq_ignore_ascii_case("stateflags") {
            if let Ok(flags) = v.trim().parse::<u32>() {
                return flags & 4 == 0;
            }
        }
    }
    false
}

// ------------------------------------------------------------ Steam

const STEAM_SKIP_APPIDS: &[&str] = &[
    "228980",  // Steamworks Common Redistributables
    "1070560", // Steam Linux Runtime
    "1391110", // Steam Linux Runtime - Soldier
    "1628350", // Steam Linux Runtime - Sniper
    "250820",  // SteamVR
    "1826330", // SteamVR Beta
    "1493710", // Proton Experimental
    "993090",  // Lossless Scaling
    "241100",  // Steam Controller Configs
    "431960",  // Wallpaper Engine
    "223850",  // 3DMark
    "388080",  // Borderless Gaming
    "966610",  // FPS Monitor
    "367670",  // Controller Companion
    "629520",  // Soundpad
];

const STEAM_SKIP_NAME_TOKENS: &[&str] = &[
    "steamworks common redistributables",
    "steamvr",
    "steam linux runtime",
    "proton experimental",
    "proton hotfix",
    "wallpaper engine",
    "lossless scaling",
    "controller companion",
    "soundpad",
    "borderless gaming",
    "fps monitor",
];

fn steam_should_skip(appid: &str, name: &str) -> bool {
    if STEAM_SKIP_APPIDS.iter().any(|x| *x == appid.trim()) {
        return true;
    }
    let lower = name.to_lowercase();
    STEAM_SKIP_NAME_TOKENS
        .iter()
        .any(|t| lower.contains(t))
}

fn scan_steam() -> Vec<GameInstall> {
    let mut roots: Vec<String> = Vec::new();
    let mut seen_roots = HashSet::new();
    if let Some(s) = native::reg_read_hkcu("Software\\Valve\\Steam", "SteamPath") {
        push_unique_dir(&mut roots, &mut seen_roots, &s);
    }
    if let Some(s) = native::reg_read_hklm("SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath") {
        push_unique_dir(&mut roots, &mut seen_roots, &s);
    }
    let pf86 = env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
    push_unique_dir(
        &mut roots,
        &mut seen_roots,
        &format!("{}\\Steam", pf86.trim_end_matches(['\\', '/'])),
    );

    // Steam 主目录（存 userdata/<账号ID> 的地方，用于解析 Ludusavi `<root>` 与 Steam 云存档路径）
    let steam_root = roots
        .iter()
        .find(|r| Path::new(r).join("userdata").is_dir())
        .cloned()
        .or_else(|| roots.first().cloned())
        .unwrap_or_default();
    // libraryfolders.vdf 里记录了所有 Steam 库（可能分布在其他盘符）
    let mut libraries = roots.clone();
    let mut seen_libs: HashSet<String> = roots.iter().map(|r| norm_path(r)).collect();
    for r in &roots {
        let vdf = Path::new(r).join("steamapps").join("libraryfolders.vdf");
        if let Some(text) = read_text(&vdf) {
            for p in parse_libraryfolders(&text) {
                push_unique_dir(&mut libraries, &mut seen_libs, &p);
            }
        }
    }

    let mut out = Vec::new();
    for lib in libraries {
        out.extend(steam_games_in_lib(&lib, &steam_root));
    }
    out
}

/// 读取单个 Steam 库目录里的已安装游戏（appmanifest + common 下的无清单目录兜底）。
fn steam_games_in_lib(lib: &str, steam_root: &str) -> Vec<GameInstall> {
    let mut out = Vec::new();
    let steamapps = Path::new(lib).join("steamapps");
    let mut have_dirs: HashSet<String> = HashSet::new();
    let mut rd_ok = false;
    if let Ok(rd) = fs::read_dir(&steamapps) {
        rd_ok = true;
        for entry in rd.flatten() {
            let fname = entry.file_name();
            let fname = fname.to_string_lossy();
            let lower = fname.to_lowercase();
            if !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
                continue;
            }
            let Some(text) = read_text(&entry.path()) else {
                continue;
            };
            if appmanifest_is_incomplete(&text) {
                continue;
            }
            let Some((appid, name, installdir)) = parse_appmanifest(&text) else {
                continue;
            };
            let installdir = installdir.trim();
            if installdir.is_empty() || steam_should_skip(&appid, &name) {
                continue;
            }
            let full = steamapps.join("common").join(installdir);
            let full_s = full.to_string_lossy().into_owned();
            if !full.is_dir() {
                continue;
            }
            have_dirs.insert(norm_path(&full_s));
            out.push(GameInstall::with_meta(&full_s, "", "Steam", &name, &appid, steam_root));
        }
    }
    // 社区工具常见兜底：steamapps/common 下存在但缺少 appmanifest 的目录也按文件夹名纳入
    if rd_ok {
        if let Ok(rd) = fs::read_dir(steamapps.join("common")) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let ps = p.to_string_lossy().into_owned();
                if have_dirs.contains(&norm_path(&ps)) {
                    continue;
                }
                let folder = p
                    .file_name()
                    .map(|x| x.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if folder.is_empty() || folder.starts_with('.') {
                    continue;
                }
                let lower = folder.to_lowercase();
                if STEAM_SKIP_NAME_TOKENS.iter().any(|t| lower.contains(t)) {
                    continue;
                }
                out.push(GameInstall::with_meta(&ps, "", "Steam", &folder, "", steam_root));
            }
        }
    }
    out
}

// ------------------------------------------------------------ Epic

fn scan_epic() -> Vec<GameInstall> {
    let mut out = Vec::new();
    let base = env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\ProgramData"));
    let dir = base
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    let Ok(rd) = fs::read_dir(&dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let is_item = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("item"))
            .unwrap_or(false);
        if !is_item {
            continue;
        }
        let Some(text) = read_text(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Json>(&text) else {
            continue;
        };
        if v.get("bIsIncompleteInstall")
            .and_then(|x| x.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(loc) = v.get("InstallLocation").and_then(|x| x.as_str()) else {
            continue;
        };
        let loc = clean_dir(loc);
        if !dir_exists(&loc) {
            continue;
        }
        let app_name = v
            .get("AppName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let display = v
            .get("DisplayName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let fallback = Path::new(&loc)
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        let name = if !display.is_empty() {
            display
        } else if !app_name.is_empty() {
            app_name.clone()
        } else {
            fallback
        };
        let id = if !app_name.is_empty() {
            app_name
        } else {
            v.get("CatalogItemId")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string()
        };
        out.push(GameInstall::with_meta(&loc, "", "Epic", &name, &id, ""));
    }
    out
}

// ------------------------------------------------------------ GOG

fn scan_gog() -> Vec<GameInstall> {
    let mut out = Vec::new();
    for base in [
        "SOFTWARE\\WOW6432Node\\GOG.com\\Games",
        "SOFTWARE\\GOG.com\\Games",
    ] {
        for id in native::reg_enum_subkeys_hklm(base) {
            let key = format!("{}\\{}", base, id);
            let Some(raw_path) = native::reg_read_hklm(&key, "path") else {
                continue;
            };
            let path = clean_dir(&raw_path);
            if !dir_exists(&path) {
                continue;
            }
            let rel = native::reg_read_hklm(&key, "exe").unwrap_or_default();
            let exe = if rel.trim().is_empty() {
                String::new()
            } else {
                let rel = rel.trim().trim_matches('"');
                if rel.contains(':') || rel.starts_with("\\\\") {
                    clean_dir(rel)
                } else {
                    format!(
                        "{}\\{}",
                        path.trim_end_matches('\\'),
                        rel.trim_start_matches(['\\', '/'])
                    )
                }
            };
            let game_name = native::reg_read_hklm(&key, "gameName")
                .or_else(|| native::reg_read_hklm(&key, "name"))
                .unwrap_or_else(|| id.clone());
            out.push(GameInstall::with_meta(
                &path, &exe, "GOG", &game_name, &id, "",
            ));
        }
    }
    out
}

// ------------------------------------------------------------ Xbox（XboxGames）

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn attr_in_segment(seg: &str, attr: &str) -> Option<String> {
    let mut from = 0;
    while let Some(rel) = seg[from..].find(attr) {
        let abs = from + rel;
        let prev_ok = abs == 0
            || seg[..abs]
                .chars()
                .last()
                .map(|c| c.is_whitespace())
                .unwrap_or(true);
        if prev_ok {
            let after = &seg[abs + attr.len()..];
            if let Some(rest) = after.strip_prefix("=\"") {
                if let Some(end) = rest.find('"') {
                    return Some(xml_unescape(&rest[..end]));
                }
            }
            if let Some(rest) = after.strip_prefix("='") {
                if let Some(end) = rest.find('\'') {
                    return Some(xml_unescape(&rest[..end]));
                }
            }
        }
        from = abs + attr.len();
        if from >= seg.len() {
            break;
        }
    }
    None
}

/// 在 XML 文本里找 `<tag ... attr="value">` 的属性（忽略命名空间前缀与注释）。
fn xml_tag_attr(text: &str, tag: &str, attr: &str) -> Option<String> {
    let pat = format!("<{}", tag);
    let mut from = 0;
    while let Some(rel) = text[from..].find(&pat) {
        let abs = from + rel;
        let rest = &text[abs + pat.len()..];
        let boundary = rest
            .chars()
            .next()
            .map(|c| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(false);
        if !boundary {
            from = abs + pat.len();
            continue;
        }
        let end = rest.find('>').unwrap_or(rest.len());
        let seg = &rest[..end];
        if let Some(v) = attr_in_segment(seg, attr) {
            return Some(v);
        }
        from = abs + pat.len() + end + 1;
        if from >= text.len() {
            break;
        }
    }
    None
}

fn scan_xbox() -> Vec<GameInstall> {
    let mut out = Vec::new();
    for letter in b'C'..=b'Z' {
        // 默认安装目录 + 带空格的常见写法
        for xbox_root in [
            format!("{}:\\XboxGames", letter as char),
            format!("{}:\\Xbox Games", letter as char),
        ] {
            let Ok(rd) = fs::read_dir(&xbox_root) else {
                continue;
            };
            for entry in rd.flatten() {
                let game_dir = entry.path();
                if !game_dir.is_dir() {
                    continue;
                }
                let content = game_dir.join("Content");
                let search_root = if content.is_dir() {
                    content
                } else {
                    game_dir.clone()
                };
                let cfg = search_root.join("MicrosoftGame.config");
                let Some(text) = read_text(&cfg) else {
                    continue;
                };
                let exe_name = xml_tag_attr(&text, "Executable", "Name").unwrap_or_default();
                let root_s = search_root.to_string_lossy().into_owned();
                let exe = if exe_name.trim().is_empty() {
                    String::new()
                } else {
                    format!(
                        "{}\\{}",
                        root_s.trim_end_matches('\\'),
                        exe_name.trim().trim_start_matches(['\\', '/'])
                    )
                };
                let folder_name = game_dir
                    .file_name()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_string();
                let identity = xml_tag_attr(&text, "Identity", "Name").unwrap_or_default();
                let display = xml_tag_attr(&text, "ShellVisuals", "DefaultDisplayName")
                    .filter(|x| !x.trim().is_empty())
                    .or_else(|| {
                        let x = xml_tag_attr(&text, "Identity", "Name").unwrap_or_default();
                        if x.trim().is_empty() {
                            None
                        } else {
                            Some(x)
                        }
                    })
                    .unwrap_or(folder_name);
                out.push(GameInstall::with_meta(
                    &root_s, &exe, "Xbox", &display, &identity, "",
                ));
            }
        }
    }
    out
}

// ------------------------------------------------------------ Ubisoft Connect（补充常见启动器）

fn scan_ubisoft() -> Vec<GameInstall> {
    let mut out = Vec::new();
    for base in [
        "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs",
        "SOFTWARE\\Ubisoft\\Launcher\\Installs",
    ] {
        for id in native::reg_enum_subkeys_hklm(base) {
            let key = format!("{}\\{}", base, id);
            let Some(raw_path) = native::reg_read_hklm(&key, "InstallDir") else {
                continue;
            };
            let path = clean_dir(&raw_path);
            if !dir_exists(&path) {
                continue;
            }
            let uninstall = format!(
                "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Uplay Install {}",
                id
            );
            let name = native::reg_read_hklm(&uninstall, "DisplayName")
                .filter(|x| !x.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            out.push(GameInstall::with_meta(&path, "", "Ubisoft", &name, &id, ""));
        }
    }
    out
}

// ------------------------------------------------------------ 自定义游戏目录 / 文件扫描
// 参考社区游戏库扫描器（Playnite / Ludusavi）：只在用户指定的目录内做有限深度扫描，
// 通过 PE 版本资源 + 文件位置 + 文件名启发式找主程序，排除安装器 / 运行库 / 反作弊辅助程序；
// 同时兼容 Steam 库目录（steamapps）、steamapps/common、appmanifest .acf 与普通游戏文件夹。

fn norm_alnum_lower(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn generic_product_title(v: &str) -> bool {
    let t = v.trim().to_lowercase();
    if t.len() < 2 {
        return true;
    }
    matches!(
        t.as_str(),
        "unreal engine"
            | "unity"
            | "unity crash handler"
            | "microsoft visual c++ redistributable"
            | "directx"
            | "steam"
            | "application"
    ) || t.contains("redistributable")
        || t.contains("crash handler")
        || t.contains("setup")
}

fn usable_product_title(v: &str) -> bool {
    let t = v.trim();
    !t.is_empty() && t.len() <= 80 && !generic_product_title(t)
}

fn is_skippable_dir_name(name: &str) -> bool {
    let l = name.trim().to_lowercase();
    matches!(
        l.as_str(),
        "redist"
            | "_commonredist"
            | "commonredist"
            | "redistributable"
            | "redistributables"
            | "directx"
            | "dxredist"
            | "vcredist"
            | "support"
            | "supportfiles"
            | "easyanticheat"
            | "easyanticheat_eos"
            | "battleye"
            | "crashreport"
            | "crashpad"
            | "crashreporter"
            | "crashhandler"
            | "dotnet"
            | "mono"
            | "pdb"
            | "symbols"
            | "logs"
            | "screenshots"
            | "movies"
            | "cache"
            | "temp"
            | "tmp"
            | "uninstall"
            | "steamworks shared"
            | "engine"
    )
}

fn is_junk_exe_name(stem_lower: &str) -> bool {
    const HARD: &[&str] = &[
        "unins000",
        "unins001",
        "uninstall",
        "setup",
        "installer",
        "install",
        "dxsetup",
        "dxwebsetup",
        "vcredist_x86",
        "vcredist_x64",
        "vcredist_arm64",
        "oalinst",
        "dotnetfx40_client_setup",
        "easyanticheat_setup",
        "easyanticheat_eos_setup",
        "battleye_setup",
        "start_protected_game",
        "steamerrorreporter",
        "steamservice",
        "epicwebhelper",
        "ue4prereqsetup_x64",
        "ueprereqsetup_x64",
        "unrealcefsubprocess",
        "cefsharp",
    ];
    if HARD.contains(&stem_lower) {
        return true;
    }
    stem_lower.starts_with("unins")
        || stem_lower.contains("prereq")
        || stem_lower.contains("redist")
        || stem_lower.contains("vcredist")
        || stem_lower.contains("dxsetup")
        || stem_lower.contains("dxwebsetup")
        || stem_lower.contains("crashreport")
        || stem_lower.contains("crashhandler")
        || stem_lower.contains("crashpad")
        || stem_lower.contains("easyanticheat")
        || stem_lower.contains("battleye")
}

fn collect_game_exes(
    dir: &Path,
    depth: usize,
    rel: &str,
    out: &mut Vec<(PathBuf, usize)>,
    budget: &mut usize,
) {
    if depth > 3 || *budget == 0 || out.len() >= 90 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if *budget == 0 || out.len() >= 90 {
            break;
        }
        *budget = budget.saturating_sub(1);
        let Some(name) = p.file_name().and_then(|x| x.to_str()) else {
            continue;
        };
        if p.is_dir() {
            if name.starts_with('.') || is_skippable_dir_name(name) {
                continue;
            }
            let child_rel = if rel.is_empty() {
                name.to_string()
            } else {
                format!("{}\\{}", rel, name)
            };
            collect_game_exes(&p, depth + 1, &child_rel, out, budget);
        } else if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
            if ext.eq_ignore_ascii_case("exe") {
                let stem = name
                    .strip_suffix(".exe")
                    .or_else(|| name.strip_suffix(".EXE"))
                    .unwrap_or(name)
                    .to_lowercase();
                if is_junk_exe_name(&stem) {
                    continue;
                }
                out.push((p.clone(), depth));
            }
        }
    }
}

fn exe_version_titles(path: &str) -> (String, String, bool) {
    let fields = native::file_version_fields(path);
    let mut product = String::new();
    let mut desc = String::new();
    let mut bad_company = false;
    for (k, v) in fields {
        if k == "ProductName" && product.is_empty() {
            product = v.trim().to_string();
        } else if k == "FileDescription" && desc.is_empty() {
            desc = v.trim().to_string();
        } else if k == "CompanyName" {
            let l = v.to_lowercase();
            if l.contains("microsoft") || l.contains("valve") || l.contains("epic games") {
                bad_company = true;
            }
        }
    }
    (product, desc, bad_company)
}

/// 在一个游戏目录内挑选最可能的主程序，返回 (exe 路径, 标题)。最多检查 3 层子目录。
fn find_best_main_exe(game_dir: &Path, forced: Option<&str>) -> Option<(String, String)> {
    if let Some(f) = forced {
        let p = Path::new(f);
        if p.is_file() {
            let (product, desc, _) = exe_version_titles(f);
            let title = if usable_product_title(&product) {
                product
            } else if usable_product_title(&desc) {
                desc
            } else {
                String::new()
            };
            return Some((f.to_string(), title));
        }
    }
    let folder_name = game_dir
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_string();
    let folder_norm = norm_alnum_lower(&folder_name);
    let mut exes = Vec::new();
    let mut budget = 420usize;
    collect_game_exes(game_dir, 0, "", &mut exes, &mut budget);
    if exes.is_empty() {
        return None;
    }
    let mut prelim: Vec<(i32, PathBuf, usize)> = Vec::new();
    for (p, depth) in exes {
        let stem = p
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        let stem_l = stem.to_lowercase();
        let stem_norm = norm_alnum_lower(&stem);
        let mut score = 0i32;
        if depth == 0 {
            score += 3;
        } else if depth == 1 {
            score += 1;
        } else {
            score -= 1;
        }
        if !folder_norm.is_empty() && stem_norm == folder_norm {
            score += 9;
        } else if !folder_norm.is_empty()
            && folder_norm.len() >= 3
            && (stem_norm.contains(&folder_norm) || folder_norm.contains(&stem_norm))
        {
            score += 5;
        }
        if stem_l.contains("launcher") || stem_l.contains("bootstrap") || stem_l.contains("start") {
            score -= 3;
        }
        if stem_l.contains("server")
            || stem_l.contains("benchmark")
            || stem_l.contains("config")
            || stem_l.contains("tool")
            || stem_l.contains("editor")
            || stem_l.contains("helper")
        {
            score -= 3;
        }
        if stem_l.contains("game") || stem_l.contains("client") {
            score += 1;
        }
        if let Ok(meta) = fs::metadata(&p) {
            if meta.len() >= 512 * 1024 {
                score += 2;
            }
            if meta.len() >= 50 * 1024 * 1024 {
                score += 2;
            }
            if meta.len() < 64 * 1024 {
                score -= 2;
            }
        }
        prelim.push((score, p, depth));
    }
    prelim.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut best: Option<(i32, String, String)> = None;
    for (base, p, _depth) in prelim.into_iter().take(12) {
        let ps = p.to_string_lossy().into_owned();
        let (product, desc, bad_company) = exe_version_titles(&ps);
        let mut score = base;
        if usable_product_title(&product) {
            score += 4;
        }
        if usable_product_title(&desc) {
            score += 1;
        }
        if bad_company {
            score -= 8;
        }
        let title = if usable_product_title(&product) {
            product
        } else if usable_product_title(&desc) {
            desc
        } else {
            String::new()
        };
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, ps, title));
        }
    }
    best.and_then(|(score, exe, title)| {
        if score >= 2 {
            Some((exe, title))
        } else {
            None
        }
    })
}

fn read_steam_appid_file(dir: &Path) -> String {
    let Ok(t) = fs::read_to_string(dir.join("steam_appid.txt")) else {
        return String::new();
    };
    let digits: String = t.trim().chars().filter(|c| c.is_ascii_digit()).take(12).collect();
    if digits.is_empty() || digits.len() > 10 {
        String::new()
    } else {
        digits
    }
}

fn detect_game_in_dir(
    dir: &Path,
    platform: &'static str,
    forced_exe: Option<&str>,
) -> Option<GameInstall> {
    if !dir.is_dir() {
        return None;
    }
    let dir_s = clean_dir(&dir.to_string_lossy());
    if dir_s.is_empty() {
        return None;
    }
    let folder_name = dir
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_string();
    // Xbox / MicrosoftGame.config
    let content = dir.join("Content");
    let xbox_root = if content.join("MicrosoftGame.config").is_file() {
        Some(content)
    } else if dir.join("MicrosoftGame.config").is_file() {
        Some(dir.to_path_buf())
    } else {
        None
    };
    if let Some(xr) = xbox_root {
        if let Some(text) = read_text(&xr.join("MicrosoftGame.config")) {
            let root_s = clean_dir(&xr.to_string_lossy());
            let exe_name = xml_tag_attr(&text, "Executable", "Name").unwrap_or_default();
            let exe = if exe_name.trim().is_empty() {
                String::new()
            } else {
                format!("{}\\{}", root_s, exe_name.trim().replace('/', "\\"))
            };
            let display = xml_tag_attr(&text, "ShellVisuals", "DefaultDisplayName")
                .filter(|x| !x.trim().is_empty())
                .unwrap_or_else(|| folder_name.clone());
            let identity = xml_tag_attr(&text, "Identity", "Name").unwrap_or_default();
            return Some(GameInstall::with_meta(
                &root_s, &exe, "Xbox", &display, &identity, "",
            ));
        }
    }
    let appid = read_steam_appid_file(dir);
    let has_steam_marker = dir.join("steam_api64.dll").is_file()
        || dir.join("steam_api.dll").is_file()
        || dir.join("steam_appid.txt").is_file();
    let has_manifest = dir.join(".ludusavi.yaml").is_file();
    let found = find_best_main_exe(dir, forced_exe);
    if found.is_none() && appid.is_empty() && !has_steam_marker && !has_manifest {
        return None;
    }
    let (exe, title) = found.unwrap_or_default();
    let name = if !title.trim().is_empty() {
        title
    } else if !folder_name.trim().is_empty() {
        folder_name
    } else {
        "未知游戏".to_string()
    };
    let plat = if !appid.is_empty() && platform == "自定义" { "Steam" } else { platform };
    Some(GameInstall::with_meta(&dir_s, &exe, plat, &name, &appid, ""))
}

fn is_system_scan_root(dir: &Path) -> bool {
    let s = norm_path(&dir.to_string_lossy());
    if s.is_empty() {
        return true;
    }
    let bytes = s.as_bytes();
    if bytes.len() <= 3 {
        return true;
    }
    let fixed = [
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\programdata",
        "c:\\users",
        "c:\\$recycle.bin",
        "c:\\system volume information",
    ];
    fixed.iter().any(|x| s == *x)
}

fn scan_steam_library_root(dir: &Path) -> Vec<GameInstall> {
    let lib_s = clean_dir(&dir.to_string_lossy());
    steam_games_in_lib(&lib_s, &lib_s)
}

fn scan_steam_common_dir(common_dir: &Path) -> Vec<GameInstall> {
    // common_dir = ...\steamapps\common；向上找 steamapps 读取 appmanifest 补充 AppID / 官方名称
    let steamapps = common_dir.parent();
    let lib_root = steamapps.and_then(|p| p.parent());
    let steam_root = lib_root.map(|p| clean_dir(&p.to_string_lossy())).unwrap_or_default();
    let mut meta: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    if let Some(sa) = steamapps {
        if let Ok(rd) = fs::read_dir(sa) {
            for entry in rd.flatten() {
                let fname = entry.file_name();
                let lower = fname.to_string_lossy().to_lowercase();
                if !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
                    continue;
                }
                let Some(text) = read_text(&entry.path()) else { continue };
                if appmanifest_is_incomplete(&text) {
                    continue;
                }
                if let Some((appid, name, installdir)) = parse_appmanifest(&text) {
                    meta.insert(installdir.trim().to_lowercase(), (appid, name));
                }
            }
        }
    }
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(common_dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let folder = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        if folder.is_empty() || folder.starts_with('.') || is_skippable_dir_name(&folder) {
            continue;
        }
        let m = meta.get(&folder.to_lowercase());
        if let Some((appid, name)) = m {
            let exe = find_best_main_exe(&p, None).map(|x| x.0).unwrap_or_default();
            let dir_s = clean_dir(&p.to_string_lossy());
            out.push(GameInstall::with_meta(
                &dir_s, &exe, "Steam", name, appid, &steam_root,
            ));
            continue;
        }
        if let Some(mut g) = detect_game_in_dir(&p, "Steam", None) {
            g.store_root = steam_root.clone();
            out.push(g);
        }
    }
    out
}

/// 目录自身是否带有“这是一个游戏根目录”的直接特征（根目录 exe / 常见 bin 子目录 exe / Steam 标记 / 专用清单）。
fn dir_has_direct_game_signature(dir: &Path) -> bool {
    if dir.join("steam_appid.txt").is_file()
        || dir.join("steam_api64.dll").is_file()
        || dir.join("steam_api.dll").is_file()
        || dir.join(".ludusavi.yaml").is_file()
        || dir.join("MicrosoftGame.config").is_file()
        || dir.join("Content").join("MicrosoftGame.config").is_file()
    {
        return true;
    }
    let is_valid_exe = |p: &Path| -> bool {
        if !p.is_file() {
            return false;
        }
        let Some(name) = p.file_name().and_then(|x| x.to_str()) else {
            return false;
        };
        let lower = name.to_lowercase();
        if !lower.ends_with(".exe") {
            return false;
        }
        !is_junk_exe_name(lower.trim_end_matches(".exe"))
    };
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && is_valid_exe(&p) {
                return true;
            }
        }
    }
    const BIN_DIRS: &[&str] = &[
        "bin", "binaries", "win64", "win32", "x64", "x86", "steam", "game", "win-x64", "win-x86",
    ];
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !BIN_DIRS.contains(&name.as_str()) {
            continue;
        }
        // 检查 bin 子目录及再下一层（如 Binaries/Win64/Game.exe）
        if let Ok(rd2) = fs::read_dir(&p) {
            for e2 in rd2.flatten() {
                let p2 = e2.path();
                if p2.is_file() && is_valid_exe(&p2) {
                    return true;
                }
                if p2.is_dir() {
                    if let Ok(rd3) = fs::read_dir(&p2) {
                        for e3 in rd3.flatten() {
                            if is_valid_exe(&e3.path()) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

fn scan_generic_dir(dir: &Path, depth: usize, out: &mut Vec<GameInstall>) {
    if depth > 2 || out.len() >= 160 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    children.sort();
    children.truncate(300);
    let mut found = Vec::new();
    let mut containers: Vec<PathBuf> = Vec::new();
    for child in &children {
        let name = child.file_name().and_then(|x| x.to_str()).unwrap_or("");
        if name.starts_with('.') || is_skippable_dir_name(name) {
            continue;
        }
        if dir_has_direct_game_signature(child) {
            if let Some(g) = detect_game_in_dir(child, "自定义", None) {
                found.push(g);
                if found.len() >= 160 {
                    break;
                }
            }
        } else {
            containers.push(child.clone());
        }
    }
    if !found.is_empty() {
        out.extend(found);
        return;
    }
    if depth < 2 {
        for child in &containers {
            scan_generic_dir(child, depth + 1, out);
            if out.len() >= 160 {
                return;
            }
        }
    }
    if out.is_empty() {
        if let Some(g) = detect_game_in_dir(dir, "自定义", None) {
            out.push(g);
        }
    }
}

/// 校验用户手动添加的来源路径是否可接受（存在，且不是磁盘根目录 / Windows 系统根目录）。
pub fn custom_source_allowed(raw: &str) -> bool {
    let p_s = clean_dir(raw);
    if p_s.is_empty() {
        return false;
    }
    let p = Path::new(&p_s);
    match fs::metadata(p) {
        Ok(m) if m.is_dir() => !is_system_scan_root(p),
        Ok(m) if m.is_file() => true,
        _ => false,
    }
}

/// 扫描用户手动添加的文件夹 / 文件：
/// - 文件夹：Steam 库目录、steamapps / common、普通父目录（其下每个子文件夹视为游戏）或单个游戏目录
/// - 文件：.acf 清单、某个 exe（直接识别所在游戏），或其它文件（扫描其所在目录下的游戏）
pub fn scan_custom_source(raw: &str) -> Vec<GameInstall> {
    let path = clean_dir(raw);
    if path.is_empty() {
        return Vec::new();
    }
    let p = Path::new(&path);
    let meta = match fs::metadata(p) {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    if meta.is_file() {
        let ext = p
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_lowercase();
        if ext == "acf" {
            let Some(text) = read_text(p) else { return Vec::new() };
            if appmanifest_is_incomplete(&text) {
                return Vec::new();
            }
            let Some((appid, name, installdir)) = parse_appmanifest(&text) else {
                return Vec::new();
            };
            let Some(steamapps) = p.parent() else { return Vec::new() };
            let full = steamapps.join("common").join(installdir.trim());
            if !full.is_dir() {
                return Vec::new();
            }
            let dir_s = clean_dir(&full.to_string_lossy());
            let steam_root = steamapps
                .parent()
                .map(|x| clean_dir(&x.to_string_lossy()))
                .unwrap_or_default();
            let exe = find_best_main_exe(&full, None).map(|x| x.0).unwrap_or_default();
            return vec![GameInstall::with_meta(&dir_s, &exe, "Steam", &name, &appid, &steam_root)];
        }
        let Some(parent) = p.parent() else { return Vec::new() };
        if ext == "exe" {
            // 用户在 Binaries/Win64/Game.exe 这类子目录里选 exe 时，向上回溯到游戏根目录
            let mut root: &Path = parent;
            for _ in 0..4 {
                let fname = root
                    .file_name()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_bin_sub = matches!(
                    fname.as_str(),
                    "win64" | "win32" | "binaries" | "bin" | "x64" | "x86" | "win-x64" | "win-x86"
                );
                if !is_bin_sub {
                    break;
                }
                if let Some(up) = root.parent() {
                    if is_system_scan_root(up) {
                        break;
                    }
                    root = up;
                } else {
                    break;
                }
            }
            if let Some(g) = detect_game_in_dir(root, "自定义", Some(&path)) {
                return vec![g];
            }
        }
        let mut out = Vec::new();
        scan_generic_dir(parent, 1, &mut out);
        return out;
    }
    if is_system_scan_root(p) {
        return Vec::new();
    }
    // Steam 库根目录（含 steamapps）
    if p.join("steamapps").is_dir() {
        let games = scan_steam_library_root(p);
        if !games.is_empty() {
            return games;
        }
    }
    // steamapps 目录本身
    if p.file_name()
        .and_then(|x| x.to_str())
        .map(|x| x.eq_ignore_ascii_case("steamapps"))
        .unwrap_or(false)
        && p.join("common").is_dir()
    {
        let games = scan_steam_common_dir(&p.join("common"));
        if !games.is_empty() {
            return games;
        }
    }
    // steamapps/common 目录
    if p.file_name()
        .and_then(|x| x.to_str())
        .map(|x| x.eq_ignore_ascii_case("common"))
        .unwrap_or(false)
        && p.parent()
            .and_then(|x| x.file_name())
            .and_then(|x| x.to_str())
            .map(|x| x.eq_ignore_ascii_case("steamapps"))
            .unwrap_or(false)
    {
        let games = scan_steam_common_dir(p);
        if !games.is_empty() {
            return games;
        }
    }
    // 单个游戏目录（根目录有可执行文件 / 常见 bin 目录 exe / Steam 标记）→ 直接识别，避免把子目录误拆成多个游戏
    if dir_has_direct_game_signature(p) {
        if let Some(g) = detect_game_in_dir(p, "自定义", None) {
            return vec![g];
        }
    }
    let mut out = Vec::new();
    scan_generic_dir(p, 0, &mut out);
    out
}

/// 扫描全部支持的游戏平台。任意平台读取失败只跳过该平台，不影响其他平台。
pub fn scan_library() -> GameLibrary {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    for g in scan_steam() {
        push_game(&mut games, &mut seen, g);
    }
    for g in scan_epic() {
        push_game(&mut games, &mut seen, g);
    }
    for g in scan_gog() {
        push_game(&mut games, &mut seen, g);
    }
    for g in scan_xbox() {
        push_game(&mut games, &mut seen, g);
    }
    for g in scan_ubisoft() {
        push_game(&mut games, &mut seen, g);
    }
    GameLibrary { games }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vdf_lines_and_escaped_paths() {
        let line = r#""path"		"D:\\SteamLibrary""#;
        let (k, v) = vdf_kv(line).unwrap();
        assert_eq!(k, "path");
        assert_eq!(v, r"D:\SteamLibrary");
        assert!(vdf_kv("	\"0\"").is_none());
        assert!(vdf_kv("	{").is_none());
    }

    #[test]
    fn parses_appmanifest_fields() {
        let txt = "\"AppState\"\n{\n\t\"appid\"\t\t\"123\"\n\t\"name\"\t\t\"测试 Game\"\n\t\"installdir\"\t\t\"Test Game\"\n}\n";
        let (a, n, d) = parse_appmanifest(txt).unwrap();
        assert_eq!((a.as_str(), n.as_str(), d.as_str()), ("123", "测试 Game", "Test Game"));
    }

    #[test]
    fn matches_exact_and_prefix() {
        let mut lib = GameLibrary::default();
        lib.games.push(GameInstall::new(
            r"D:\SteamLibrary\steamapps\common\Demo",
            "",
            "Steam",
        ));
        let g = lib
            .match_exe(r"d:\steamlibrary\steamapps\common\Demo\bin\Demo.exe")
            .unwrap();
        assert_eq!(g.platform, "Steam");
        assert!(lib
            .match_exe(r"D:\SteamLibrary\steamapps\common\Demo2\Demo.exe")
            .is_none());
    }

    #[test]
    fn skips_incomplete_appmanifest_and_junk_exes() {
        let complete = "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"4\"\n}\n";
        let incomplete = "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"2\"\n}\n";
        assert!(!appmanifest_is_incomplete(complete));
        assert!(appmanifest_is_incomplete(incomplete));
        assert!(!appmanifest_is_incomplete("\"AppState\"\n{\n\t\"appid\"\t\t\"1\"\n}\n"));
        assert!(is_junk_exe_name("unins000"));
        assert!(is_junk_exe_name("ue4prereqsetup_x64"));
        assert!(!is_junk_exe_name("phasmophobia"));
        assert_eq!(norm_alnum_lower("Black Myth: Wukong"), "blackmythwukong");
    }

    #[test]
    fn parses_xbox_config_attrs() {
        let xml = r#"<Game><ShellVisuals DefaultDisplayName="Test &amp; Game" /><Executable Name="Test.exe" /><Identity Name="Test.Game" /></Game>"#;
        assert_eq!(xml_tag_attr(xml, "ShellVisuals", "DefaultDisplayName").unwrap(), "Test & Game");
        assert_eq!(xml_tag_attr(xml, "Executable", "Name").unwrap(), "Test.exe");
        assert_eq!(xml_tag_attr(xml, "Identity", "Name").unwrap(), "Test.Game");
        assert!(xml_tag_attr(xml, "Identity", "Missing").is_none());
    }
}