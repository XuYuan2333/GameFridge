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
        let steamapps = Path::new(&lib).join("steamapps");
        let Ok(rd) = fs::read_dir(&steamapps) else {
            continue;
        };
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
            out.push(GameInstall::with_meta(
                &full_s,
                "",
                "Steam",
                &name,
                &appid,
                &steam_root,
            ));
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
    fn parses_xbox_config_attrs() {
        let xml = r#"<Game><ShellVisuals DefaultDisplayName="Test &amp; Game" /><Executable Name="Test.exe" /><Identity Name="Test.Game" /></Game>"#;
        assert_eq!(xml_tag_attr(xml, "ShellVisuals", "DefaultDisplayName").unwrap(), "Test & Game");
        assert_eq!(xml_tag_attr(xml, "Executable", "Name").unwrap(), "Test.exe");
        assert_eq!(xml_tag_attr(xml, "Identity", "Name").unwrap(), "Test.Game");
        assert!(xml_tag_attr(xml, "Identity", "Missing").is_none());
    }
}