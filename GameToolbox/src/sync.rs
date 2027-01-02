//! 通用存档同步的本地基础：
//! - `saves.json` 保存本机手动添加的游戏存档条目：游戏名称、存档文件夹路径、封面、是否勾选参与云同步；
//! - 提供跨电脑通用的路径规范化 / `%TOKEN%` 标准路径令牌、文件枚举校验、备份与整份替换工具；
//! - 云同步的远端读写见 `cloud.rs`（阿里云盘），本模块不包含任何局域网发现或直连代码。
use crate::native;
use crate::store::data_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_FILES_PER_SAVE: usize = 4096;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SAVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 32;
const BACKUP_KEEP: usize = 5;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SaveKind {
    #[default]
    Folder,
    File,
}

fn default_sync_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SaveEntry {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub kind: SaveKind,
    /// 是否勾选参与「一键同步」（旧版本没有该字段时默认勾选，避免升级后全部失效）
    #[serde(default = "default_sync_true")]
    pub sync: bool,
    /// 本地封面缓存路径（`covers/c_<hash>.rgba`），空 = 未设置封面
    #[serde(default)]
    pub cover: String,
    /// Steam AppID（仅数字；空 = 未知）。两台电脑优先按 AppID 配对，避免语言 / 名称差异导致配不上
    #[serde(default)]
    pub appid: String,
    /// 游戏平台（Steam / Epic / GOG / Xbox / Ubisoft / 本地 / 空 = 未知），用于游戏库筛选与展示
    #[serde(default)]
    pub platform: String,
    /// 游戏安装目录（游戏库扫描导入或手动指定，空 = 未知）
    #[serde(default)]
    pub install_dir: String,
    /// 加入游戏库的时间（Unix 毫秒，0 = 旧数据未知）
    #[serde(default)]
    pub added_at: u64,
    /// 最近一次云同步时间（Unix 毫秒，0 = 从未同步）
    #[serde(default)]
    pub last_sync_at: u64,
    /// 最近一次云同步类型：上传 / 拉取 / 校验，空 = 从未同步
    #[serde(default)]
    pub last_sync_kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SaveStore {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub entries: Vec<SaveEntry>,
    /// 用户主动删除过的游戏键（规范化名称 / `steam:<appid>`），自动识别时不再加回
    #[serde(default)]
    pub ignored: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct FileMeta {
    #[serde(default)]
    pub(crate) rel: String,
    #[serde(default)]
    pub(crate) size: u64,
    #[serde(default)]
    pub(crate) mtime_ms: u64,
}

pub fn sanitize_appid(s: &str) -> String {
    let t = s.trim();
    if !t.is_empty() && t.len() <= 16 && t.bytes().all(|b| b.is_ascii_digit()) {
        t.to_string()
    } else {
        String::new()
    }
}

fn game_keys(name: &str, appid: &str) -> Vec<String> {
    let mut v = Vec::new();
    let n = norm_name(name);
    if !n.is_empty() {
        v.push(n);
    }
    let a = sanitize_appid(appid);
    if !a.is_empty() {
        v.push(format!("steam:{}", a));
    }
    v
}

impl SaveStore {
    pub fn is_ignored(&self, name: &str, appid: &str) -> bool {
        let keys = game_keys(name, appid);
        self.ignored.iter().any(|k| keys.iter().any(|x| x == k))
    }
    pub fn ignore_game(&mut self, name: &str, appid: &str) {
        for k in game_keys(name, appid) {
            if !self.ignored.iter().any(|x| *x == k) {
                self.ignored.push(k);
            }
        }
        if self.ignored.len() > 512 {
            let cut = self.ignored.len() - 512;
            self.ignored.drain(0..cut);
        }
    }
    pub fn unignore_game(&mut self, name: &str, appid: &str) {
        let keys = game_keys(name, appid);
        self.ignored.retain(|k| !keys.iter().any(|x| x == k));
    }
}

/// 判断两边的游戏条目是否同一款：两边都有 AppID 时严格按 AppID 比较；任一方缺少 AppID 时才按规范化名称兜底。
pub fn same_game(appid_a: &str, name_a: &str, appid_b: &str, name_b: &str) -> bool {
    let aa = sanitize_appid(appid_a);
    let ab = sanitize_appid(appid_b);
    if !aa.is_empty() && !ab.is_empty() {
        return aa == ab;
    }
    let na = norm_name(name_a);
    !na.is_empty() && na == norm_name(name_b)
}


impl SaveStore {
    pub fn load() -> Self {
        let path = data_dir().join("saves.json");
        let mut st = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<SaveStore>(&t).ok())
            .unwrap_or_default();
        let mut changed = false;
        if st.device_id.trim().is_empty() {
            st.device_id = generate_device_id();
            changed = true;
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut clean: Vec<SaveEntry> = Vec::new();
        for mut e in st.entries.drain(..) {
            e.name = sanitize_save_name(&e.name);
            e.path = normalize_win_path(&e.path);
            if e.name.is_empty() || e.path.is_empty() || e.kind != SaveKind::Folder {
                changed = true;
                continue;
            }
            let clean_appid = sanitize_appid(&e.appid);
            if clean_appid != e.appid {
                e.appid = clean_appid;
                changed = true;
            }
            let key = norm_name(&e.name);
            let path_key = normalize_win_path(&e.path).to_lowercase();
            if clean.len() >= 256 || !seen.insert(key) || !seen_paths.insert(path_key) {
                changed = true;
                continue;
            }
            if !e.cover.trim().is_empty() && !crate::cover::is_valid_cover_path(&e.cover) {
                e.cover.clear();
                changed = true;
            }
            let clean_platform: String = e.platform.trim().chars().take(16).collect();
            if clean_platform != e.platform {
                e.platform = clean_platform;
                changed = true;
            }
            let clean_install = normalize_win_path(&e.install_dir);
            if clean_install != e.install_dir {
                e.install_dir = clean_install;
                changed = true;
            }
            let clean_kind: String = e.last_sync_kind.trim().chars().take(8).collect();
            if clean_kind != e.last_sync_kind {
                e.last_sync_kind = clean_kind;
                changed = true;
            }
            clean.push(e);
        }
        st.entries = clean;
        if changed {
            st.save();
        }
        st
    }

    pub fn save(&self) {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string(self) {
            let _ = fs::write(dir.join("saves.json"), json);
        }
    }
}

fn generate_device_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = fnv_hash(format!("{}:{}:{}", device_name(), std::process::id(), nanos).as_bytes());
    let mut s = format!("{:016x}", h);
    h = fnv_hash(s.as_bytes());
    s.push_str(&format!("{:08x}", (h & 0xffff_ffff) as u32));
    s
}

pub fn device_name() -> String {
    let raw = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Windows PC".to_string());
    let t: String = raw.trim().chars().take(MAX_NAME_CHARS).collect();
    if t.is_empty() {
        "Windows PC".to_string()
    } else {
        t
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn system_time_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn fnv_update(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn fnv_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    fnv_update(&mut h, bytes);
    h
}

pub fn sanitize_save_name(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect()
}

pub(crate) fn norm_name(s: &str) -> String {
    s.trim().to_lowercase()
}

pub fn normalize_win_path(p: &str) -> String {
    // 资源管理器「复制路径」可能带首尾引号，统一去掉；Windows 路径本身不允许引号
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    if let Some(rest) = s.strip_prefix("\\\\?\\") {
        if rest.len() >= 3 && rest.as_bytes()[1] == b':' {
            s = rest.to_string();
        }
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    if !s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    if s.len() == prefix.len() {
        Some("")
    } else if s.as_bytes()[prefix.len()] == b'\\' {
        Some(&s[prefix.len() + 1..])
    } else {
        None
    }
}

fn roots_sorted() -> Vec<(&'static str, String)> {
    let mut v: Vec<(&'static str, String)> = native::known_save_roots()
        .into_iter()
        .map(|(tag, p)| (tag, normalize_win_path(&p)))
        .filter(|(_, p)| p.len() > 3)
        .collect();
    v.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    v
}

fn roots() -> &'static Vec<(&'static str, String)> {
    static R: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    R.get_or_init(roots_sorted)
}

/// 把本机路径转换成跨电脑可识别的标准路径令牌（在已知用户目录下时），例如 `%DOCUMENTS%\My Game\Save`。
pub fn to_token_path(path: &str) -> Option<String> {
    let norm = normalize_win_path(path);
    for (tag, root) in roots() {
        if let Some(suffix) = strip_prefix_ci(&norm, root) {
            if suffix.is_empty() {
                continue;
            }
            return Some(format!("%{}%\\{}", tag, suffix));
        }
    }
    None
}


fn is_drive_absolute(norm: &str) -> bool {
    let b = norm.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

fn is_known_root(norm: &str) -> bool {
    roots().iter().any(|(_, r)| norm.eq_ignore_ascii_case(r))
}

fn is_inside_toolbox_data(norm: &str) -> bool {
    let dd = normalize_win_path(&data_dir().to_string_lossy());
    if dd.is_empty() {
        return false;
    }
    if norm.eq_ignore_ascii_case(&dd) {
        return true;
    }
    norm.len() > dd.len()
        && norm.is_char_boundary(dd.len())
        && norm[..dd.len()].eq_ignore_ascii_case(&dd)
        && norm.as_bytes().get(dd.len()) == Some(&b'\\')
}

fn acceptable_path_structure(norm: &str) -> bool {
    if !is_drive_absolute(norm) {
        return false;
    }
    let parts: Vec<&str> = norm[3..].split('\\').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return false;
    }
    if parts.iter().any(|s| {
        *s == "."
            || *s == ".."
            || s.contains(':')
            || s.contains('\0')
            || s.ends_with('.')
            || s.ends_with(' ')
            || s.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*')
            })
    }) {
        return false;
    }
    if is_known_root(norm) || is_inside_toolbox_data(norm) {
        return false;
    }
    true
}

/// 手动添加 / 编辑存档时校验本机路径：必须已存在、是文件或文件夹、不能是磁盘根 / 系统已知目录根 / 工具箱数据目录；
/// 返回实际类型（文件夹 / 文件）。
pub fn validate_save_path(path: &str) -> Result<SaveKind, String> {
    let norm = normalize_win_path(path);
    if norm.is_empty() {
        return Err("请选择本机存档路径".into());
    }
    if !is_drive_absolute(&norm) || norm[3..].split('\\').all(|s| s.is_empty()) {
        return Err("不能选择磁盘根目录".into());
    }
    if is_known_root(&norm) {
        return Err("不能选择系统文件夹".into());
    }
    if is_inside_toolbox_data(&norm) {
        return Err("不能选择工具箱数据目录".into());
    }
    if !acceptable_path_structure(&norm) {
        return Err("路径无效".into());
    }
    let meta = fs::metadata(Path::new(&norm)).map_err(|_| "路径不存在".to_string())?;
    if meta.is_dir() {
        Ok(SaveKind::Folder)
    } else if meta.is_file() {
        Ok(SaveKind::File)
    } else {
        Err("路径不是普通文件或文件夹".into())
    }
}

/// 手动添加 / 编辑存档：只允许选择文件夹（游戏存档按整个文件夹同步）。
pub fn validate_save_folder(path: &str) -> Result<(), String> {
    let kind = validate_save_path(path)?;
    if kind != SaveKind::Folder {
        return Err("请选择存档文件夹".into());
    }
    Ok(())
}

/// 只校验路径结构（不要求目录已存在）：用于 AI 推荐的存档位置。
pub fn validate_save_folder_shape(path: &str) -> Result<String, String> {
    let norm = normalize_win_path(path);
    if norm.is_empty() {
        return Err("请选择或输入本机存档文件夹".into());
    }
    if !is_drive_absolute(&norm) || norm[3..].split('\\').all(|s| s.is_empty()) {
        return Err("不能选择磁盘根目录".into());
    }
    if is_known_root(&norm) {
        return Err("不能选择系统文件夹".into());
    }
    if is_inside_toolbox_data(&norm) {
        return Err("不能选择工具箱数据目录".into());
    }
    if !acceptable_path_structure(&norm) {
        return Err("路径无效".into());
    }
    Ok(norm)
}

/// 保存游戏时使用：路径不存在则自动创建（AI 推荐的存档文件夹可能还没被游戏生成），最后按正常规则校验。
pub fn ensure_save_folder(path: &str) -> Result<String, String> {
    let norm = validate_save_folder_shape(path)?;
    let p = Path::new(&norm);
    if !p.exists() {
        fs::create_dir_all(p).map_err(|e| format!("无法创建存档文件夹：{e}"))?;
    }
    validate_save_folder(&norm)?;
    Ok(norm)
}

// ============================================================ 存档文件枚举与摘要 ============================================================

#[derive(Clone)]
pub(crate) struct LocalFile {
    pub(crate) rel: String,
    pub(crate) abs: PathBuf,
    pub(crate) size: u64,
    pub(crate) mtime_ms: u64,
}

/// 传输前后比对文件快照（相对路径 / 大小 / 修改时间），防止游戏同时写存档导致半截文件被提交。
pub(crate) fn files_match_snapshot(a: &[LocalFile], b: &[LocalFile]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.rel == y.rel && x.size == y.size && x.mtime_ms == y.mtime_ms)
}

pub(crate) fn collect_local_files(path: &str, kind: SaveKind) -> Result<Vec<LocalFile>, String> {
    let p = Path::new(path);
    if !p.exists() {
        return Ok(Vec::new());
    }
    match kind {
        SaveKind::File => {
            let meta = fs::metadata(p).map_err(|e| format!("读取失败：{e}"))?;
            if !meta.is_file() {
                return Err("本机路径不是文件".into());
            }
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("save")
                .to_string();
            Ok(vec![LocalFile {
                rel: name,
                abs: p.to_path_buf(),
                size: meta.len(),
                mtime_ms: meta.modified().ok().map(system_time_ms).unwrap_or(0),
            }])
        }
        SaveKind::Folder => {
            let meta = fs::metadata(p).map_err(|e| format!("读取失败：{e}"))?;
            if !meta.is_dir() {
                return Err("本机路径不是文件夹".into());
            }
            let mut out: Vec<LocalFile> = Vec::new();
            walk_dir(p, p, &mut out)?;
            out.sort_by(|a, b| {
                a.rel
                    .to_lowercase()
                    .cmp(&b.rel.to_lowercase())
                    .then_with(|| a.rel.cmp(&b.rel))
            });
            Ok(out)
        }
    }
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<LocalFile>) -> Result<(), String> {
    if out.len() > MAX_FILES_PER_SAVE {
        return Err("存档文件数量过多".into());
    }
    let rd = fs::read_dir(dir).map_err(|e| format!("读取目录失败：{e}"))?;
    for ent in rd {
        let ent = ent.map_err(|e| format!("读取目录失败：{e}"))?;
        let ft = ent.file_type().map_err(|e| format!("读取文件类型失败：{e}"))?;
        if ft.is_symlink() {
            continue;
        }
        let p = ent.path();
        if ft.is_dir() {
            walk_dir(root, &p, out)?;
        } else if ft.is_file() {
            let rel = p
                .strip_prefix(root)
                .map_err(|_| "读取相对路径失败".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if rel.is_empty() {
                continue;
            }
            let meta = fs::metadata(&p).map_err(|e| format!("读取失败：{e}"))?;
            out.push(LocalFile {
                rel,
                abs: p,
                size: meta.len(),
                mtime_ms: meta.modified().ok().map(system_time_ms).unwrap_or(0),
            });
            if out.len() > MAX_FILES_PER_SAVE {
                return Err("存档文件数量过多".into());
            }
        }
    }
    Ok(())
}

fn valid_rel(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > 1024 || rel.starts_with('/') || rel.starts_with('\\') || rel.contains('\0') {
        return false;
    }
    for seg in rel.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains('\\')
            || seg.contains(':')
            || seg.ends_with('.')
            || seg.ends_with(' ')
            || seg
                .chars()
                .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return false;
        }
    }
    true
}

pub(crate) fn validate_incoming_files(files: &[FileMeta], kind: SaveKind) -> Result<u64, String> {
    if files.is_empty() {
        return Err("存档为空".into());
    }
    if files.len() > MAX_FILES_PER_SAVE {
        return Err("存档文件数量过多".into());
    }
    let mut total = 0u64;
    let mut seen: HashSet<String> = HashSet::new();
    for f in files {
        if !valid_rel(&f.rel) {
            return Err("文件名无效".into());
        }
        if f.size > MAX_FILE_BYTES {
            return Err("单个文件过大".into());
        }
        total = total.checked_add(f.size).ok_or_else(|| "存档过大".to_string())?;
        if total > MAX_SAVE_BYTES {
            return Err("存档总大小过大".into());
        }
        if !seen.insert(f.rel.to_lowercase()) {
            return Err("存档包含重名文件".into());
        }
    }
    if kind == SaveKind::File && files.len() != 1 {
        return Err("文件类存档只能包含一个文件".into());
    }
    Ok(total)
}

pub(crate) fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for seg in rel.split('/') {
        p.push(seg);
    }
    p
}

pub(crate) fn unique_sibling(path: &Path, tag: &str) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("save");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    parent.join(format!(".{}.{}_{}_{}", name, tag, std::process::id(), stamp))
}

pub(crate) fn remove_path(p: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(meta) => {
            if meta.is_dir() {
                fs::remove_dir_all(p)
            } else {
                fs::remove_file(p)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for ent in fs::read_dir(src)? {
        let ent = ent?;
        let ft = ent.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let to = dst.join(ent.file_name());
        if ft.is_dir() {
            copy_dir_all(&ent.path(), &to)?;
        } else if ft.is_file() {
            fs::copy(ent.path(), &to)?;
            if let Ok(meta) = fs::metadata(ent.path()) {
                if let Ok(mtime) = meta.modified() {
                    if let Ok(f) = File::open(&to) {
                        let _ = f.set_modified(mtime);
                    }
                }
            }
        }
    }
    Ok(())
}

fn backup_dir_for(name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .take(24)
        .collect();
    let base = if safe.is_empty() { "save".to_string() } else { safe };
    data_dir()
        .join("save_backups")
        .join(format!("{}_{:08x}", base, (fnv_hash(name.as_bytes()) & 0xffff_ffff) as u32))
}

/// 覆盖前把本机旧存档复制一份到数据目录（每个存档最多保留最近 5 份）。
pub(crate) fn backup_existing(name: &str, target: &Path, kind: SaveKind) -> Result<(), String> {
    if !target.exists() {
        return Ok(());
    }
    let meta = fs::metadata(target).map_err(|e| format!("读取旧存档失败：{e}"))?;
    if meta.is_dir() != (kind == SaveKind::Folder) {
        return Err("本机存档路径类型不一致".into());
    }
    let dir = backup_dir_for(name);
    fs::create_dir_all(&dir).map_err(|e| format!("创建备份目录失败：{e}"))?;
    let stamp = now_ms();
    let mut dst = dir.join(stamp.to_string());
    let mut n = 1;
    while dst.exists() && n < 100 {
        dst = dir.join(format!("{}_{}", stamp, n));
        n += 1;
    }
    if meta.is_dir() {
        if let Err(e) = copy_dir_all(target, &dst) {
            let _ = remove_path(&dst);
            return Err(format!("备份旧存档失败：{e}"));
        }
    } else if let Err(e) = fs::copy(target, &dst) {
        let _ = remove_path(&dst);
        return Err(format!("备份旧存档失败：{e}"));
    }
    if let Ok(rd) = fs::read_dir(&dir) {
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        while names.len() > BACKUP_KEEP {
            let old = names.remove(0);
            let _ = remove_path(&dir.join(old));
        }
    }
    Ok(())
}

/// 用同盘临时目录 / 文件替换目标；先改名为旧备份临时名，失败时尽量回滚。
pub(crate) fn replace_target(target: &Path, stage: &Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "无效的存档路径".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    let old = unique_sibling(target, "gt_old");
    let had = target.exists();
    if had {
        fs::rename(target, &old).map_err(|e| {
            let _ = remove_path(stage);
            format!("无法替换存档（文件可能被占用）：{e}")
        })?;
    }
    match fs::rename(stage, target) {
        Ok(()) => {
            if had {
                let _ = remove_path(&old);
            }
            Ok(())
        }
        Err(e) => {
            if had {
                let _ = fs::rename(&old, target);
            }
            let _ = remove_path(stage);
            Err(format!("写入存档失败：{e}"))
        }
    }
}
