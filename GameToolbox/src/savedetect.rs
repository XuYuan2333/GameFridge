//! 自动识别已安装游戏的存档文件夹。
//!
//! 数据源：内置 Ludusavi manifest 快照（assets/ludusavi_saves.tsv，只保留 Windows 下带 save 标签的
//! 存档路径模板）；已安装游戏列表复用 gamelib 的 Steam / Epic / GOG / Xbox 扫描。
//! 识别在后台线程执行，不阻塞界面；未识别到的游戏可在管理弹窗手动选择存档文件夹。

use crate::gamelib;
use crate::native;
use crate::sync;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const DB: &str = include_str!("../assets/ludusavi_saves.tsv");

#[derive(Clone, Debug)]
pub struct DetectedSave {
    pub name: String,
    pub path: String,
    /// Steam AppID（其它平台为空）
    pub appid: String,
}

#[derive(Clone, Debug, Default)]
pub struct DetectOutcome {
    pub installed: usize,
    pub detected: Vec<DetectedSave>,
}

fn norm_title(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

struct RootCtx {
    home: String,
    local: String,
    roaming: String,
    docs: String,
    saved: String,
    program_data: String,
    public: String,
    windir: String,
    username: String,
}

impl RootCtx {
    fn new() -> Self {
        let roots = native::known_save_roots();
        let get = |tag: &str| -> String {
            roots
                .iter()
                .find(|(t, _)| *t == tag)
                .map(|(_, p)| sync::normalize_win_path(p))
                .unwrap_or_default()
        };
        let home = get("USERPROFILE");
        let username = Path::new(&home)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let env_norm = |k: &str, fb: &str| -> String {
            std::env::var(k)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .map(|v| sync::normalize_win_path(&v))
                .unwrap_or_else(|| fb.to_string())
        };
        let public_fb = if !home.is_empty() {
            Path::new(&home)
                .parent()
                .map(|p| p.join("Public").to_string_lossy().into_owned())
                .unwrap_or_else(|| "C:\\Users\\Public".to_string())
        } else {
            "C:\\Users\\Public".to_string()
        };
        Self {
            home,
            local: get("LOCALAPPDATA"),
            roaming: get("APPDATA"),
            docs: get("DOCUMENTS"),
            saved: get("SAVEDGAMES"),
            program_data: env_norm("ProgramData", "C:\\ProgramData"),
            public: env_norm("PUBLIC", &public_fb),
            windir: env_norm("SystemRoot", "C:\\Windows"),
            username,
        }
    }

    fn token(&self, seg: &str) -> Option<&str> {
        let v = match seg {
            "<home>" => self.home.as_str(),
            "<winLocalAppData>" => self.local.as_str(),
            "<winAppData>" => self.roaming.as_str(),
            "<winDocuments>" | "<documents>" => self.docs.as_str(),
            "<savedGames>" => self.saved.as_str(),
            "<winProgramData>" => self.program_data.as_str(),
            "<winPublic>" => self.public.as_str(),
            "<winDir>" => self.windir.as_str(),
            _ => return None,
        };
        if v.trim().is_empty() {
            None
        } else {
            Some(v)
        }
    }
}

fn normalize_template(tpl: &str) -> String {
    let mut s = tpl.trim().to_string();
    // 少数 manifest 条目占位符后漏了斜杠（例如 <home>Documents/...）：先补齐分隔符
    for tok in [
        "<home>",
        "<winLocalAppData>",
        "<winAppData>",
        "<winDocuments>",
        "<winProgramData>",
        "<winPublic>",
        "<winDir>",
        "<base>",
        "<root>",
    ] {
        if let Some(idx) = s.find(tok) {
            let after = idx + tok.len();
            if let Some(ch) = s[after..].chars().next() {
                if ch != '/' && ch != '<' {
                    s.insert(after, '/');
                }
            }
        }
    }
    for (from, to) in [
        ("<home>/Saved Games", "<savedGames>"),
        ("<home>/Documents", "<documents>"),
    ] {
        if s == from {
            s = to.to_string();
        } else if let Some(rest) = s.strip_prefix(from) {
            if rest.starts_with('/') {
                s = format!("{}{}", to, rest);
            }
        }
    }
    s
}

fn resolve_template(template: &str, game: &gamelib::GameInstall, ctx: &RootCtx) -> Vec<PathBuf> {
    let tpl = normalize_template(template);
    if tpl.is_empty() || tpl.starts_with('(') {
        return Vec::new();
    }
    let segs: Vec<&str> = tpl
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segs.iter().any(|s| *s == "..") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut guard = 0usize;
    expand_segments(&segs, 0, PathBuf::new(), game, ctx, &mut out, &mut guard);
    out
}

fn child_names(dir: &Path, want_dir: bool, cap: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return names;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if want_dir && !ft.is_dir() {
            continue;
        }
        if let Some(n) = e.file_name().to_str() {
            if !n.is_empty() {
                names.push(n.to_string());
            }
        }
        if names.len() >= cap {
            break;
        }
    }
    names.sort();
    names.truncate(cap);
    names
}

fn expand_segments(
    segs: &[&str],
    idx: usize,
    base: PathBuf,
    game: &gamelib::GameInstall,
    ctx: &RootCtx,
    out: &mut Vec<PathBuf>,
    guard: &mut usize,
) {
    if *guard > 4096 {
        return;
    }
    if idx >= segs.len() {
        if !base.as_os_str().is_empty() {
            out.push(base);
        }
        return;
    }
    *guard += 1;
    let seg = segs[idx];
    if let Some(root) = ctx.token(seg) {
        expand_segments(
            segs,
            idx + 1,
            PathBuf::from(root),
            game,
            ctx,
            out,
            guard,
        );
        return;
    }
    match seg {
        "<base>" => {
            if !game.install_dir.trim().is_empty() {
                expand_segments(
                    segs,
                    idx + 1,
                    PathBuf::from(&game.install_dir),
                    game,
                    ctx,
                    out,
                    guard,
                );
            }
        }
        "<root>" => {
            if !game.store_root.trim().is_empty() {
                expand_segments(
                    segs,
                    idx + 1,
                    PathBuf::from(&game.store_root),
                    game,
                    ctx,
                    out,
                    guard,
                );
            }
        }
        "<osUserName>" => {
            if !ctx.username.is_empty() {
                expand_segments(
                    segs,
                    idx + 1,
                    base.join(&ctx.username),
                    game,
                    ctx,
                    out,
                    guard,
                );
            }
        }
        "<storeUserId>" => {
            // 独立目录段：枚举父目录下的实际子目录（不依赖 Steam / Epic 账号 ID 规则）
            if base.is_dir() {
                for n in child_names(&base, true, 32) {
                    expand_segments(
                        segs,
                        idx + 1,
                        base.join(n),
                        game,
                        ctx,
                        out,
                        guard,
                    );
                }
            }
        }
        _ if seg.contains("<storeUserId>") => {
            // 嵌入文件名/目录名（例如 <storeUserId>.data）：按父目录真实条目匹配前后缀
            let Some(pos) = seg.find("<storeUserId>") else {
                return;
            };
            let prefix = &seg[..pos];
            let suffix = &seg[pos + "<storeUserId>".len()..];
            if base.is_dir() {
                for n in child_names(&base, false, 32) {
                    if n.len() > prefix.len() + suffix.len()
                        && n.starts_with(prefix)
                        && n.ends_with(suffix)
                    {
                        expand_segments(
                            segs,
                            idx + 1,
                            base.join(n),
                            game,
                            ctx,
                            out,
                            guard,
                        );
                    }
                }
            }
        }
        _ if seg.contains("<osUserName>") => {
            if !ctx.username.is_empty() {
                let filled = seg.replace("<osUserName>", &ctx.username);
                if !filled.contains('<') {
                    expand_segments(
                        segs,
                        idx + 1,
                        base.join(filled),
                        game,
                        ctx,
                        out,
                        guard,
                    );
                }
            }
        }
        _ if seg.contains('<') => {}
        _ => {
            expand_segments(
                segs,
                idx + 1,
                base.join(seg),
                game,
                ctx,
                out,
                guard,
            );
        }
    }
}

/// 递归检查文件夹里是否有文件，并返回 (最新文件修改时间毫秒, 文件数上限内计数)。
fn folder_stats(dir: &Path) -> Option<(u64, u32)> {
    let mut latest = 0u64;
    let mut count = 0u32;
    let mut stack: Vec<(PathBuf, u8)> = vec![(dir.to_path_buf(), 0)];
    while let Some((cur, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth < 6 && stack.len() < 64 {
                    stack.push((p, depth + 1));
                }
            } else if ft.is_file() {
                count = count.saturating_add(1);
                if let Ok(meta) = e.metadata() {
                    if let Ok(t) = meta.modified() {
                        let ms = t
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        if ms > latest {
                            latest = ms;
                        }
                    }
                }
                if count >= 500 {
                    return Some((latest, count));
                }
            }
        }
    }
    if count > 0 {
        Some((latest, count))
    } else {
        None
    }
}

fn finalize_candidate(p: PathBuf, game: &gamelib::GameInstall) -> Option<(PathBuf, u64, u32)> {
    let meta = fs::metadata(&p).ok()?;
    let folder = if meta.is_dir() {
        p
    } else if meta.is_file() {
        p.parent()?.to_path_buf()
    } else {
        return None;
    };
    let norm = sync::normalize_win_path(&folder.to_string_lossy());
    // 复用安全校验：必须是存在的文件夹、非磁盘根 / 已知用户目录根 / 工具箱数据目录
    sync::validate_save_folder(&norm).ok()?;
    if !game.install_dir.trim().is_empty()
        && norm.eq_ignore_ascii_case(&sync::normalize_win_path(&game.install_dir))
    {
        return None;
    }
    let (latest, count) = folder_stats(&folder)?;
    Some((folder, latest, count))
}

fn pick_best_candidate(mut items: Vec<(PathBuf, u64, u32)>) -> Option<PathBuf> {
    if items.is_empty() {
        return None;
    }
    items.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.as_os_str().len().cmp(&b.0.as_os_str().len()))
    });
    Some(items.remove(0).0)
}

/// 为一组游戏匹配内置数据库里的存档路径模板（按平台 ID / 规范化标题）。
fn collect_db_templates(games: &[gamelib::GameInstall]) -> Vec<Vec<String>> {
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, g) in games.iter().enumerate() {
        let id = g.id.trim();
        if g.platform == "Steam" && !id.is_empty() {
            by_id
                .entry(format!("steam:{}", id))
                .or_default()
                .push(i);
        } else if g.platform == "GOG" && !id.is_empty() {
            by_id
                .entry(format!("gog:{}", id))
                .or_default()
                .push(i);
        }
        let nt = norm_title(&g.name);
        if !nt.is_empty() {
            by_title.entry(nt).or_default().push(i);
        }
    }

    let mut matched: Vec<Vec<String>> = vec![Vec::new(); games.len()];
    for line in DB.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let Some(names_col) = parts.next() else { continue };
        let Some(ids_col) = parts.next() else { continue };
        let Some(paths_col) = parts.next() else { continue };
        let mut hits: Vec<usize> = Vec::new();
        for id in ids_col.split(',') {
            if !id.is_empty() {
                if let Some(v) = by_id.get(id) {
                    hits.extend(v.iter().copied());
                }
            }
        }
        for n in names_col.split('|') {
            let nt = norm_title(n);
            if !nt.is_empty() {
                if let Some(v) = by_title.get(&nt) {
                    hits.extend(v.iter().copied());
                }
            }
        }
        if hits.is_empty() {
            continue;
        }
        hits.sort_unstable();
        hits.dedup();
        let paths: Vec<&str> = paths_col.split('|').filter(|s| !s.is_empty()).collect();
        for i in hits {
            let slot = &mut matched[i];
            if slot.len() >= 32 {
                continue;
            }
            for p in &paths {
                let p = p.to_string();
                if !slot.contains(&p) {
                    slot.push(p);
                }
            }
        }
    }
    matched
}

/// 按用户输入的游戏名（可选 Steam AppID）尝试识别本机已存在的存档文件夹：
/// 已安装游戏走完整规则（含 `<base>` / `<root>`），未安装游戏的游戏按标题/ID 匹配标准用户目录模板。
/// 阻塞调用，应放在后台线程执行。
pub fn detect_save_for_game(name: &str, steam_appid: Option<&str>) -> Option<String> {
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let nt = norm_title(name);
    let appid = steam_appid
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    if nt.is_empty() && appid.is_none() {
        return None;
    }
    let lib = gamelib::scan_library();
    let mut appid = appid;
    let mut games: Vec<gamelib::GameInstall> = Vec::new();
    for g in &lib.games {
        let id_hit = appid
            .as_deref()
            .map(|a| g.platform == "Steam" && g.id == a)
            .unwrap_or(false);
        let title_hit = !nt.is_empty() && norm_title(&g.name) == nt;
        if id_hit || title_hit {
            games.push(g.clone());
        }
        if games.len() >= 8 {
            break;
        }
    }
    if games.is_empty() && appid.is_none() && !nt.is_empty() {
        // 已安装库里没按标题匹配上（例如 Steam 库名是英文、用户输入中文）：联网用 Steam 商店搜索
        // 补一个精确同名的 AppID，再回本地已安装库里按 AppID 找真实安装目录；网络失败不影响后续兜底。
        if let Ok(items) = crate::cover::search_covers(name) {
            if let Some(it) = items.iter().find(|it| norm_title(&it.name) == nt) {
                appid = Some(it.appid.clone());
                for g in &lib.games {
                    if g.platform == "Steam" && g.id == it.appid {
                        games.push(g.clone());
                        if games.len() >= 8 {
                            break;
                        }
                    }
                }
            }
        }
    }
    if games.is_empty() {
        // 未安装或未被平台扫描到：仍按名称 / AppID 匹配标准用户目录模板，供跨电脑路径一致的存档使用
        let platform = if appid.is_some() { "Steam" } else { "Manual" };
        games.push(gamelib::GameInstall::synthetic(
            platform,
            name,
            appid.as_deref().unwrap_or(""),
        ));
    }
    let matched = collect_db_templates(&games);
    let ctx = RootCtx::new();
    let mut cands: Vec<(PathBuf, u64, u32)> = Vec::new();
    let mut seen_resolved: HashSet<String> = HashSet::new();
    let mut seen_candidates: HashSet<String> = HashSet::new();
    for (gi, g) in games.iter().enumerate() {
        for tpl in &matched[gi] {
            for path in resolve_template(tpl, g, &ctx) {
                let key = sync::normalize_win_path(&path.to_string_lossy()).to_lowercase();
                if !seen_resolved.insert(key) {
                    continue;
                }
                if let Some(c) = finalize_candidate(path, g) {
                    let k = sync::normalize_win_path(&c.0.to_string_lossy()).to_lowercase();
                    if seen_candidates.insert(k) {
                        cands.push(c);
                    }
                }
            }
        }
    }
    pick_best_candidate(cands).map(|p| sync::normalize_win_path(&p.to_string_lossy()))
}

/// 扫描已安装游戏并按内置 Ludusavi 规则匹配存档文件夹。阻塞调用，应放在后台线程执行。
pub fn scan_detected_saves() -> DetectOutcome {
    #[cfg(windows)]
    unsafe {
        // 后台线程首次调用 SHGetKnownFolderPath 前初始化 COM，保证重定向后的文档 / 存档目录解析正确
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let lib = gamelib::scan_library();
    let games = lib.games;
    let installed = games.len();
    if games.is_empty() {
        return DetectOutcome::default();
    }
    let ctx = RootCtx::new();
    let matched = collect_db_templates(&games);

    let mut detected: Vec<DetectedSave> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    for (i, g) in games.iter().enumerate() {
        if matched[i].is_empty() {
            continue;
        }
        let mut cands: Vec<(PathBuf, u64, u32)> = Vec::new();
        let mut seen_resolved: HashSet<String> = HashSet::new();
        let mut seen_candidates: HashSet<String> = HashSet::new();
        for tpl in &matched[i] {
            for path in resolve_template(tpl, g, &ctx) {
                let key = sync::normalize_win_path(&path.to_string_lossy()).to_lowercase();
                if !seen_resolved.insert(key) {
                    continue;
                }
                if let Some(c) = finalize_candidate(path, g) {
                    let k = sync::normalize_win_path(&c.0.to_string_lossy()).to_lowercase();
                    if seen_candidates.insert(k) {
                        cands.push(c);
                    }
                }
            }
        }
        let Some(best) = pick_best_candidate(cands) else {
            continue;
        };
        let norm = sync::normalize_win_path(&best.to_string_lossy());
        if !seen_paths.insert(norm.to_lowercase()) {
            continue;
        }
        let raw_name = if !g.name.trim().is_empty() {
            g.name.trim()
        } else {
            best.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("未知游戏")
        };
        let name = sync::sanitize_save_name(raw_name);
        if name.is_empty() {
            continue;
        }
        let appid = if g.platform == "Steam" {
            sync::sanitize_appid(&g.id)
        } else {
            String::new()
        };
        detected.push(DetectedSave {
            name,
            path: norm,
            appid,
        });
    }
    detected.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    DetectOutcome {
        installed,
        detected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_normalization_ignores_case_and_punctuation() {
        assert_eq!(norm_title("Hades II™"), norm_title("hades ii"));
        assert_eq!(norm_title("Cyberpunk 2077"), "cyberpunk2077");
        assert_eq!(norm_title("DARK SOULS™: REMASTERED"), "darksoulsremastered");
    }

    #[test]
    fn template_normalization_handles_special_folders_and_typos() {
        assert_eq!(
            normalize_template("<home>/Saved Games/Hades"),
            "<savedGames>/Hades"
        );
        assert_eq!(normalize_template("<home>Documents/Foo"), "<documents>/Foo");
        assert_eq!(
            normalize_template("<winLocalAppData>Low/Game"),
            "<winLocalAppData>/Low/Game"
        );
    }

    #[test]
    fn embedded_db_contains_only_supported_placeholders() {
        let mut games = 0usize;
        for line in DB.lines().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols.len(), 3, "bad db line: {}", &line[..line.len().min(80)]);
            assert!(!cols[0].is_empty());
            games += 1;
            for path in cols[2].split('|') {
                for seg in path.split('/') {
                    if let Some(pos) = seg.find('<') {
                        let closed = seg[pos..].find('>').map(|x| pos + x + 1);
                        assert!(closed.is_some(), "unclosed placeholder in {}", path);
                        let tok = &seg[pos..closed.unwrap()];
                        assert!(
                            seg == tok || tok == "<storeUserId>" || tok == "<osUserName>",
                            "unsupported embedded placeholder {} in {}",
                            tok,
                            path
                        );
                    }
                }
            }
        }
        assert!(games > 10_000, "manifest snapshot unexpectedly small: {}", games);
    }
}
