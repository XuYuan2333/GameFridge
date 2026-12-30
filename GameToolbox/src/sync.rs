//! 局域网通用存档同步（手动勾选 + 一键同步）：
//! - `saves.json` 保存每台电脑手动添加的游戏存档条目：游戏名称、本机路径、封面、是否勾选同步；
//! - 工具箱运行期间通过 UDP 广播自动发现同一局域网的其它 GameToolbox，但不会自动同步或自动添加条目；
//! - 用户在「存档」页勾选要同步的游戏并点击「一键同步」后，双方按游戏名称配对，比较存档最后修改时间
//!   （时间相同则比较清单摘要），较新的一方整份覆盖较旧的一方；
//! - 标准用户目录（文档 / 保存的游戏 / AppData / 用户目录等）使用 `%TOKEN%\...` 路径令牌跨电脑自动匹配；
//! - 覆盖前会把本机旧存档副本备份到 `%LOCALAPPDATA%\GameToolbox\save_backups\<名称>_<hash>\<时间戳>`（保留 5 份）。
use crate::native;
use crate::store::data_dir;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAGIC: &str = "GTSYNC1";
const UDP_PORT: u16 = 47831;
const ANNOUNCE_EVERY: Duration = Duration::from_millis(1200);
const PEER_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_HEADER_BYTES: usize = 512 * 1024;
const MAX_REMOTE_SAVES: usize = 128;
const MAX_FILES_PER_SAVE: usize = 4096;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SAVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 32;
const BACKUP_KEEP: usize = 5;

// ============================================================ 数据模型 ============================================================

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

fn find_entry_idx(entries: &[SaveEntry], name: &str, appid: &str) -> Option<usize> {
    let a = sanitize_appid(appid);
    if !a.is_empty() {
        if let Some(i) = entries
            .iter()
            .position(|e| !e.appid.trim().is_empty() && sanitize_appid(&e.appid) == a)
        {
            return Some(i);
        }
        // 对方有 AppID 时，名称兜底只匹配本机尚未记录 AppID 的旧条目
        let n = norm_name(name);
        if !n.is_empty() {
            if let Some(i) = entries
                .iter()
                .position(|e| e.appid.trim().is_empty() && norm_name(&e.name) == n)
            {
                return Some(i);
            }
        }
        return None;
    }
    let n = norm_name(name);
    if !n.is_empty() {
        if let Some(i) = entries.iter().position(|e| norm_name(&e.name) == n) {
            return Some(i);
        }
    }
    None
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

/// 存档元信息摘要（用于比较新旧与判断是否一致）。
#[derive(Clone, Debug)]
struct SaveMeta {
    mtime_ms: u64,
    size: u64,
    file_count: u32,
    digest: String,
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

/// 对局域网其它工具箱公开的单个存档摘要。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct RemoteSaveInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub kind: SaveKind,
    #[serde(default)]
    pub mtime_ms: u64,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub file_count: u32,
    #[serde(default)]
    pub digest: String,
    #[serde(default = "default_sync_true")]
    pub sync: bool,
    #[serde(default)]
    pub appid: String,
}

#[derive(Clone, Debug)]
pub struct PeerView {
    pub id: String,
    pub name: String,
    pub ip: String,
    pub port: u16,
}

#[derive(Clone, Debug)]
struct Peer {
    id: String,
    name: String,
    ip: String,
    port: u16,
    last_seen: Instant,
}

#[derive(Serialize, Deserialize)]
struct Announce {
    magic: String,
    id: String,
    name: String,
    port: u16,
}

#[derive(Serialize, Deserialize, Default)]
struct SimpleResp {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    files: Vec<FileMeta>,
    #[serde(default)]
    kind: SaveKind,
}

#[derive(Serialize, Deserialize, Default)]
struct ManifestResp {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    saves: Vec<RemoteSaveInfo>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Manifest {
        #[serde(default)]
        from_id: String,
    },
    Ensure {
        #[serde(default)]
        from_id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        appid: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        kind: SaveKind,
    },
    Get {
        #[serde(default)]
        from_id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        appid: String,
    },
    Put {
        #[serde(default)]
        from_id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        appid: String,
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        kind: SaveKind,
        #[serde(default)]
        files: Vec<FileMeta>,
    },
    /// AI 配置联动：本机 AI 识别成功后，把游戏名 / AppID / 标准路径令牌发给局域网其它电脑，
    /// 对方按自己的用户目录映射出一个真实存在的存档文件夹后自动加入列表（不传任何文件）。
    Configure {
        #[serde(default)]
        from_id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        appid: String,
        #[serde(default)]
        tokens: Vec<String>,
    },
}

impl Request {
    fn from_id(&self) -> &str {
        match self {
            Request::Manifest { from_id }
            | Request::Ensure { from_id, .. }
            | Request::Get { from_id, .. }
            | Request::Put { from_id, .. }
            | Request::Configure { from_id, .. } => from_id,
        }
    }
}

struct Shared {
    peers: HashMap<String, Peer>,
    busy: bool,
}

enum JobMsg {
    Done(Result<SyncSummary, String>),
}

/// 后台发现 / 服务 / 同步任务句柄（App 持有；轻量轮询 tick）。
pub struct SyncService {
    store: Arc<Mutex<SaveStore>>,
    shared: Arc<Mutex<Shared>>,
    job_tx: mpsc::Sender<JobMsg>,
    job_rx: mpsc::Receiver<JobMsg>,
}

impl SyncService {
    pub fn new(store: Arc<Mutex<SaveStore>>) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            peers: HashMap::new(),
            busy: false,
        }));
        let (job_tx, job_rx) = mpsc::channel::<JobMsg>();
        {
            let store = store.clone();
            let shared = shared.clone();
            thread::Builder::new()
                .name("gt-sync-service".into())
                .spawn(move || service_loop(store, shared))
                .ok();
        }
        Self {
            store,
            shared,
            job_tx,
            job_rx,
        }
    }

    pub fn peers(&self) -> Vec<PeerView> {
        let now = Instant::now();
        let Ok(s) = self.shared.lock() else {
            return Vec::new();
        };
        let mut out: Vec<PeerView> = s
            .peers
            .values()
            .filter(|p| now.duration_since(p.last_seen) <= PEER_TIMEOUT)
            .map(|p| PeerView {
                id: p.id.clone(),
                name: p.name.clone(),
                ip: p.ip.clone(),
                port: p.port,
            })
            .collect();
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub fn is_busy(&self) -> bool {
        self.shared.lock().map(|s| s.busy).unwrap_or(false)
    }

    /// 手动触发一次同步：只处理本机已勾选（`sync == true`）的存档条目。
    pub fn start_sync(&mut self, ctx: &egui::Context, peer: PeerView) -> Result<(), String> {
        {
            let mut s = self.shared.lock().map_err(|_| "同步状态忙".to_string())?;
            if s.busy {
                return Err("正在同步中".into());
            }
            s.busy = true;
        }
        let store = self.store.clone();
        let shared = self.shared.clone();
        let tx = self.job_tx.clone();
        let ctx = ctx.clone();
        let res_spawn = thread::Builder::new()
            .name("gt-sync-job".into())
            .spawn(move || {
                let res = run_sync_job(&store, &shared, &peer);
                if let Ok(mut s) = shared.lock() {
                    s.busy = false;
                }
                let _ = tx.send(JobMsg::Done(res));
                ctx.request_repaint();
            });
        if let Err(e) = res_spawn {
            if let Ok(mut s) = self.shared.lock() {
                s.busy = false;
            }
            return Err(format!("启动同步失败：{e}"));
        }
        Ok(())
    }

    /// 轮询手动同步结果，返回需要弹出的 toast（文案, 是否错误）。
    pub fn tick(&mut self) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        while let Ok(msg) = self.job_rx.try_recv() {
            match msg {
                JobMsg::Done(res) => out.push(format_summary(res)),
            }
        }
        out
    }
}

// ============================================================ 基础工具 ============================================================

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
    let mut s = p.trim().replace('/', "\\");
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

/// 把对方传来的标准路径令牌解析成本机已知目录下的路径；拒绝 `..` / 绝对路径 / 盘符等危险片段。
pub fn resolve_token_local(token: &str) -> Option<PathBuf> {
    let rest = token.trim().strip_prefix('%')?;
    let (tag, tail) = rest.split_once('%')?;
    let suffix = tail.trim_start_matches(['\\', '/']);
    if suffix.is_empty() {
        return None;
    }
    let tag_up = tag.trim().to_ascii_uppercase();
    let root = roots().iter().find(|(t, _)| *t == tag_up)?.1.clone();
    let mut p = PathBuf::from(root);
    for seg in suffix.split(['\\', '/']) {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains(':')
            || seg.contains('\0')
        {
            return None;
        }
        p.push(seg);
    }
    Some(p)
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

fn safe_auto_path(path: &Path) -> bool {
    let norm = normalize_win_path(&path.to_string_lossy());
    acceptable_path_structure(&norm)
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

fn meta_from_local(files: &[LocalFile], kind: SaveKind) -> SaveMeta {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut mtime_ms = 0u64;
    let mut size = 0u64;
    for f in files {
        size = size.saturating_add(f.size);
        mtime_ms = mtime_ms.max(f.mtime_ms);
        // 单文件存档两端文件名可能不同（各自路径不同），摘要不包含文件名，避免永远判定不一致
        if kind == SaveKind::Folder {
            fnv_update(&mut h, f.rel.as_bytes());
        }
        fnv_update(&mut h, &f.size.to_le_bytes());
        fnv_update(&mut h, &f.mtime_ms.to_le_bytes());
    }
    let digest = if files.is_empty() {
        String::new()
    } else {
        format!("{:016x}", h)
    };
    SaveMeta {
        mtime_ms,
        size,
        file_count: files.len() as u32,
        digest,
    }
}

fn scan_meta(path: &str, kind: SaveKind) -> Result<SaveMeta, String> {
    let files = collect_local_files(path, kind)?;
    Ok(meta_from_local(&files, kind))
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

// ============================================================ 文件读写 / 备份替换 ============================================================

pub(crate) fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for seg in rel.split('/') {
        p.push(seg);
    }
    p
}

fn write_json_line<W: Write>(w: &mut W, v: &impl Serialize) -> Result<(), String> {
    let mut b = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    b.push(b'\n');
    w.write_all(&b).map_err(|e| format!("发送失败：{e}"))?;
    w.flush().map_err(|e| format!("发送失败：{e}"))?;
    Ok(())
}

fn read_json_line<R: BufRead>(r: &mut R, max: usize) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        let buf = r.fill_buf().map_err(|e| format!("读取失败：{e}"))?;
        if buf.is_empty() {
            return Err("连接已断开".into());
        }
        let (take, done) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if out.len() + take > max + 1 {
            return Err("数据过长".into());
        }
        out.extend_from_slice(&buf[..take]);
        r.consume(take);
        if done {
            break;
        }
    }
    if out.len() > max {
        return Err("数据过长".into());
    }
    while matches!(out.last(), Some(b'\n') | Some(b'\r')) {
        out.pop();
    }
    if out.is_empty() {
        return Err("数据为空".into());
    }
    Ok(out)
}

fn copy_exact_to<W: Write>(file: &mut File, w: &mut W, mut remain: u64) -> Result<(), String> {
    let mut buf = [0u8; 64 * 1024];
    while remain > 0 {
        let want = remain.min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..want]).map_err(|e| format!("读取本机存档失败：{e}"))?;
        if n == 0 {
            return Err("本机存档在传输中发生变化".into());
        }
        w.write_all(&buf[..n]).map_err(|e| format!("发送失败：{e}"))?;
        remain -= n as u64;
    }
    Ok(())
}

fn read_exact_to_file<R: Read>(
    r: &mut R,
    dest: &Path,
    size: u64,
    mtime_ms: u64,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let mut f = File::create(dest).map_err(|e| format!("写入文件失败：{e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut remain = size;
    while remain > 0 {
        let want = remain.min(buf.len() as u64) as usize;
        let n = r.read(&mut buf[..want]).map_err(|e| format!("接收失败：{e}"))?;
        if n == 0 {
            return Err("传输中断".into());
        }
        f.write_all(&buf[..n]).map_err(|e| format!("写入文件失败：{e}"))?;
        remain -= n as u64;
    }
    let _ = f.flush();
    if mtime_ms > 0 {
        if let Some(t) = UNIX_EPOCH.checked_add(Duration::from_millis(mtime_ms)) {
            let _ = f.set_modified(t);
        }
    }
    Ok(())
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

// ============================================================ 局域网发现 + 服务端 ============================================================

fn service_loop(store: Arc<Mutex<SaveStore>>, shared: Arc<Mutex<Shared>>) {
    let mut udp: Option<UdpSocket> = None;
    let mut listener: Option<TcpListener> = None;
    let mut tcp_port: u16 = 0;
    let mut last_announce = Instant::now() - ANNOUNCE_EVERY;
    let mut buf = [0u8; 2048];

    loop {
        if udp.is_none() || listener.is_none() {
            let u = UdpSocket::bind(("0.0.0.0", UDP_PORT));
            let l = TcpListener::bind(("0.0.0.0", 0));
            match (u, l) {
                (Ok(u), Ok(l)) => {
                    let _ = u.set_broadcast(true);
                    let _ = u.set_nonblocking(true);
                    let _ = l.set_nonblocking(true);
                    tcp_port = l.local_addr().map(|a| a.port()).unwrap_or(0);
                    udp = Some(u);
                    listener = Some(l);
                    last_announce = Instant::now() - ANNOUNCE_EVERY;
                }
                _ => {
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }

        // 1) 周期广播自己的设备信息（设备名 + TCP 端口），仅用于发现局域网设备
        if last_announce.elapsed() >= ANNOUNCE_EVERY {
            last_announce = Instant::now();
            if tcp_port != 0 {
                let own_id = store
                    .lock()
                    .map(|st| st.device_id.clone())
                    .unwrap_or_default();
                if !own_id.is_empty() {
                    let pkt = Announce {
                        magic: MAGIC.to_string(),
                        id: own_id,
                        name: device_name(),
                        port: tcp_port,
                    };
                    if let Ok(bytes) = serde_json::to_vec(&pkt) {
                        if let Some(u) = &udp {
                            let _ = u.send_to(&bytes, ("255.255.255.255", UDP_PORT));
                        }
                    }
                }
            }
        }

        // 2) 接收同一局域网内其它工具箱的广播
        let own_id = store
            .lock()
            .map(|s| s.device_id.clone())
            .unwrap_or_default();
        if let Some(u) = &udp {
            loop {
                match u.recv_from(&mut buf) {
                    Ok((n, addr)) => {
                        let pkt = match serde_json::from_slice::<Announce>(&buf[..n]) {
                            Ok(p) => p,
                            Err(_) => continue,
                        };
                        if pkt.magic != MAGIC || pkt.id.is_empty() || pkt.port == 0 || pkt.id == own_id {
                            continue;
                        }
                        let name = sanitize_save_name(&pkt.name);
                        let name = if name.is_empty() { "Windows PC".to_string() } else { name };
                        let ip = addr.ip().to_string();
                        if let Ok(mut s) = shared.lock() {
                            let now = Instant::now();
                            let entry = s.peers.entry(pkt.id.clone()).or_insert_with(|| Peer {
                                id: pkt.id.clone(),
                                name: name.clone(),
                                ip: ip.clone(),
                                port: pkt.port,
                                last_seen: now,
                            });
                            entry.name = name;
                            entry.ip = ip;
                            entry.port = pkt.port;
                            entry.last_seen = now;
                            if s.peers.len() > 32 {
                                let old: Vec<String> = s
                                    .peers
                                    .iter()
                                    .filter(|(_, p)| now.duration_since(p.last_seen) > PEER_TIMEOUT)
                                    .map(|(k, _)| k.clone())
                                    .collect();
                                for k in old {
                                    s.peers.remove(&k);
                                }
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }

        // 3) 清理超时设备
        {
            let now = Instant::now();
            if let Ok(mut s) = shared.lock() {
                s.peers
                    .retain(|_, p| now.duration_since(p.last_seen) <= PEER_TIMEOUT);
            }
        }

        // 4) 接受对方在手动同步时发来的清单 / 文件请求（每个连接单独线程，超时保护）
        if let Some(l) = &listener {
            loop {
                match l.accept() {
                    Ok((stream, addr)) => {
                        let store = store.clone();
                        let shared = shared.clone();
                        let _ = thread::Builder::new()
                            .name("gt-sync-conn".into())
                            .spawn(move || {
                                handle_conn(stream, addr, store, shared);
                            });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }

        thread::sleep(Duration::from_millis(60));
    }
}

fn peer_known(shared: &Arc<Mutex<Shared>>, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    shared
        .lock()
        .ok()
        .and_then(|s| {
            s.peers
                .get(id)
                .map(|p| p.last_seen.elapsed() <= PEER_TIMEOUT * 2)
        })
        .unwrap_or(false)
}

fn send_simple(
    stream: &mut TcpStream,
    ok: bool,
    error: &str,
    files: Vec<FileMeta>,
    kind: SaveKind,
) {
    let resp = SimpleResp {
        ok,
        error: error.to_string(),
        files,
        kind,
    };
    let _ = write_json_line(stream, &resp);
}

fn send_simple_err(stream: &mut TcpStream, error: &str) {
    send_simple(stream, false, error, Vec::new(), SaveKind::Folder);
}

fn handle_conn(
    stream: TcpStream,
    _addr: SocketAddr,
    store: Arc<Mutex<SaveStore>>,
    shared: Arc<Mutex<Shared>>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut stream = stream;
    let Ok(line) = read_json_line(&mut reader, MAX_HEADER_BYTES) else {
        return;
    };
    let req: Request = match serde_json::from_slice(&line) {
        Ok(r) => r,
        Err(_) => {
            send_simple_err(&mut stream, "无效请求");
            return;
        }
    };
    if !peer_known(&shared, req.from_id()) {
        send_simple_err(&mut stream, "未识别的设备");
        return;
    }

    match req {
        Request::Manifest { .. } => {
            let resp = build_manifest(&store);
            let _ = write_json_line(&mut stream, &resp);
        }
        Request::Ensure {
            name,
            appid,
            token,
            kind,
            ..
        } => {
            if kind != SaveKind::Folder {
                send_simple_err(&mut stream, "仅支持同步文件夹存档");
                return;
            }
            let display = sanitize_save_name(&name);
            if display.is_empty() {
                send_simple_err(&mut stream, "存档名称无效");
                return;
            }
            let clean_appid = sanitize_appid(&appid);
            let existing = store.lock().ok().map(|s| {
                (
                    s.is_ignored(&display, &clean_appid),
                    find_entry_idx(&s.entries, &display, &clean_appid)
                        .map(|i| (s.entries[i].sync, s.entries[i].appid.clone())),
                )
            });
            match existing {
                Some((_, Some((true, old_appid)))) => {
                    if clean_appid.is_empty() || old_appid == clean_appid {
                        send_simple(&mut stream, true, "", Vec::new(), kind);
                        return;
                    }
                }
                Some((_, Some((false, _)))) => {
                    send_simple(&mut stream, false, "对方未勾选该游戏", Vec::new(), kind);
                    return;
                }
                Some((true, None)) => {
                    send_simple(&mut stream, false, "对方已忽略该游戏", Vec::new(), kind);
                    return;
                }
                _ => {}
            }
            let Some(path) = resolve_token_local(&token) else {
                send_simple(&mut stream, false, "无法自动匹配路径", Vec::new(), kind);
                return;
            };
            if !safe_auto_path(&path) {
                send_simple(&mut stream, false, "自动匹配路径无效", Vec::new(), kind);
                return;
            }
            let norm = normalize_win_path(&path.to_string_lossy());
            let added = match store.lock() {
                Ok(mut st) => {
                    if let Some(idx) = find_entry_idx(&st.entries, &display, &clean_appid) {
                        if !st.entries[idx].sync {
                            false
                        } else {
                            if st.entries[idx].appid.trim().is_empty() && !clean_appid.is_empty() {
                                st.entries[idx].appid = clean_appid.clone();
                                st.save();
                            }
                            true
                        }
                    } else if st.is_ignored(&display, &clean_appid) {
                        false
                    } else if st.entries.len() >= 256
                        || st
                            .entries
                            .iter()
                            .any(|e| normalize_win_path(&e.path).eq_ignore_ascii_case(&norm))
                    {
                        false
                    } else {
                        st.entries.push(SaveEntry {
                            name: display,
                            path: norm,
                            kind,
                            sync: true,
                            cover: String::new(),
                            appid: clean_appid,
                        });
                        st.save();
                        true
                    }
                }
                Err(_) => false,
            };
            send_simple(&mut stream, added, if added { "" } else { "保存失败" }, Vec::new(), kind);
        }
        Request::Get { name, appid, .. } => {
            let entry = store.lock().ok().and_then(|s| {
                find_entry_idx(&s.entries, &name, &appid).map(|i| s.entries[i].clone())
            });
            let Some(entry) = entry else {
                send_simple_err(&mut stream, "对方没有这个存档");
                return;
            };
            if !entry.sync {
                send_simple_err(&mut stream, "对方未勾选该游戏");
                return;
            }
            handle_get(&mut stream, &entry);
        }
        Request::Put {
            name,
            appid,
            token,
            kind,
            files,
            ..
        } => {
            handle_put(
                &mut stream,
                &mut reader,
                &store,
                &name,
                &appid,
                &token,
                kind,
                files,
            );
        }
        Request::Configure {
            name,
            appid,
            tokens,
            ..
        } => {
            let display = sanitize_save_name(&name);
            if display.is_empty() {
                send_simple_err(&mut stream, "游戏名称无效");
                return;
            }
            let clean_appid = sanitize_appid(&appid);
            if store
                .lock()
                .ok()
                .map(|s| s.is_ignored(&display, &clean_appid))
                .unwrap_or(false)
            {
                send_simple_err(&mut stream, "对方已忽略该游戏");
                return;
            }
            // 对方按本机用户目录逐个尝试标准路径令牌，只接受真实存在的归档文件夹
            let mut found: Option<String> = None;
            for tok in tokens.iter().take(12) {
                let Some(p) = resolve_token_local(tok) else {
                    continue;
                };
                if !safe_auto_path(&p) {
                    continue;
                }
                let n = normalize_win_path(&p.to_string_lossy());
                if validate_save_folder(&n).is_ok() {
                    found = Some(n);
                    break;
                }
            }
            let Some(norm) = found else {
                send_simple_err(&mut stream, "对方未找到对应存档文件夹");
                return;
            };
            let mut added_new = false;
            let added = match store.lock() {
                Ok(mut st) => {
                    if let Some(idx) = find_entry_idx(&st.entries, &display, &clean_appid) {
                        let mut changed = false;
                        if st.entries[idx].appid.trim().is_empty() && !clean_appid.is_empty() {
                            st.entries[idx].appid = clean_appid.clone();
                            changed = true;
                        }
                        // 已存在但路径不同（例如以前手动配错）：AI 明确找到对应目录时更新路径
                        if !st.entries[idx].path.eq_ignore_ascii_case(&norm)
                            && validate_save_folder(&norm).is_ok()
                        {
                            st.entries[idx].path = norm.clone();
                            st.entries[idx].sync = true;
                            st.entries[idx].cover.clear();
                            added_new = true;
                            changed = true;
                        }
                        if changed {
                            st.save();
                        }
                        true
                    } else if st.entries.len() >= 256
                        || st
                            .entries
                            .iter()
                            .any(|e| normalize_win_path(&e.path).eq_ignore_ascii_case(&norm))
                    {
                        false
                    } else {
                        st.entries.push(SaveEntry {
                            name: display.clone(),
                            path: norm.clone(),
                            kind: SaveKind::Folder,
                            sync: true,
                            cover: String::new(),
                            appid: clean_appid.clone(),
                        });
                        st.save();
                        added_new = true;
                        true
                    }
                }
                Err(_) => false,
            };
            if added {
                if added_new {
                    let store2 = store.clone();
                    let name2 = display.clone();
                    let appid2 = clean_appid.clone();
                    let _ = thread::Builder::new().name("gt-ai-peer-cover".into()).spawn(move || {
                        let cover = crate::cover::scrape_cover(
                            &name2,
                            if appid2.is_empty() { None } else { Some(&appid2) },
                        );
                        if let Ok(cover) = cover {
                            if let Ok(mut st) = store2.lock() {
                                if let Some(idx) = find_entry_idx(&st.entries, &name2, &appid2) {
                                    if st.entries[idx].cover.trim().is_empty() {
                                        st.entries[idx].cover = cover;
                                        st.save();
                                    }
                                }
                            }
                        }
                    });
                }
                send_simple(&mut stream, true, "", Vec::new(), SaveKind::Folder);
            } else {
                send_simple_err(&mut stream, "对方列表已满或路径冲突");
            }
        }
    }
}

fn build_manifest(store: &Arc<Mutex<SaveStore>>) -> ManifestResp {
    let (device_id, entries) = match store.lock() {
        Ok(s) => (s.device_id.clone(), s.entries.clone()),
        Err(_) => (String::new(), Vec::new()),
    };
    let mut saves: Vec<RemoteSaveInfo> = Vec::new();
    for e in entries.into_iter().take(MAX_REMOTE_SAVES) {
        let token = to_token_path(&e.path);
        let meta = scan_meta(&e.path, e.kind).unwrap_or(SaveMeta {
            mtime_ms: 0,
            size: 0,
            file_count: 0,
            digest: String::new(),
        });
        saves.push(RemoteSaveInfo {
            name: e.name,
            path: e.path,
            token,
            kind: e.kind,
            mtime_ms: meta.mtime_ms,
            size: meta.size,
            file_count: meta.file_count,
            digest: meta.digest,
            sync: e.sync,
            appid: e.appid.clone(),
        });
    }
    ManifestResp {
        ok: true,
        error: String::new(),
        device_id,
        name: device_name(),
        saves,
    }
}

fn handle_get(stream: &mut TcpStream, entry: &SaveEntry) {
    let files = match collect_local_files(&entry.path, entry.kind) {
        Ok(f) => f,
        Err(e) => {
            send_simple_err(stream, &e);
            return;
        }
    };
    if files.is_empty() {
        send_simple(stream, true, "", Vec::new(), entry.kind);
        return;
    }
    let metas: Vec<FileMeta> = files
        .iter()
        .map(|f| FileMeta {
            rel: f.rel.clone(),
            size: f.size,
            mtime_ms: f.mtime_ms,
        })
        .collect();
    let resp = SimpleResp {
        ok: true,
        error: String::new(),
        files: metas,
        kind: entry.kind,
    };
    if write_json_line(stream, &resp).is_err() {
        return;
    }
    for f in &files {
        let Ok(mut fh) = File::open(&f.abs) else {
            return;
        };
        if copy_exact_to(&mut fh, stream, f.size).is_err() {
            return;
        }
    }
    let _ = stream.flush();
    let unchanged = match collect_local_files(&entry.path, entry.kind) {
        Ok(now) => files_match_snapshot(&files, &now),
        Err(_) => false,
    };
    let trailer = if unchanged {
        SimpleResp {
            ok: true,
            error: String::new(),
            files: Vec::new(),
            kind: entry.kind,
        }
    } else {
        SimpleResp {
            ok: false,
            error: "对方存档在传输过程中发生变化，请重试".to_string(),
            files: Vec::new(),
            kind: entry.kind,
        }
    };
    let _ = write_json_line(stream, &trailer);
    let _ = stream.flush();
}

fn resolve_put_entry(
    store: &Arc<Mutex<SaveStore>>,
    name: &str,
    appid: &str,
    token: &Option<String>,
    kind: SaveKind,
) -> Result<SaveEntry, String> {
    if kind != SaveKind::Folder {
        return Err("仅支持同步文件夹存档".into());
    }
    let display = sanitize_save_name(name);
    if display.is_empty() {
        return Err("存档名称无效".into());
    }
    let clean_appid = sanitize_appid(appid);
    {
        let st = store.lock().map_err(|_| "存档数据忙".to_string())?;
        if let Some(idx) = find_entry_idx(&st.entries, &display, &clean_appid) {
            let e = &st.entries[idx];
            if !e.sync {
                return Err("对方未勾选该游戏".into());
            }
            return Ok(e.clone());
        }
        if st.is_ignored(&display, &clean_appid) {
            return Err("对方已忽略该游戏".into());
        }
    }
    let tok = token.as_deref().ok_or_else(|| "对方尚未添加该存档".to_string())?;
    let path = resolve_token_local(tok).ok_or_else(|| "对方尚未添加该存档".to_string())?;
    if !safe_auto_path(&path) {
        return Err("对方尚未添加该存档".into());
    }
    let norm = normalize_win_path(&path.to_string_lossy());
    let mut st = store.lock().map_err(|_| "存档数据忙".to_string())?;
    if let Some(idx) = find_entry_idx(&st.entries, &display, &clean_appid) {
        if !st.entries[idx].sync {
            return Err("对方未勾选该游戏".into());
        }
        return Ok(st.entries[idx].clone());
    }
    if st.is_ignored(&display, &clean_appid) {
        return Err("对方已忽略该游戏".into());
    }
    if st.entries.len() >= 256
        || st
            .entries
            .iter()
            .any(|e| normalize_win_path(&e.path).eq_ignore_ascii_case(&norm))
    {
        return Err("对方尚未添加该存档".into());
    }
    let entry = SaveEntry {
        name: display,
        path: norm,
        kind,
        sync: true,
        cover: String::new(),
        appid: clean_appid,
    };
    st.entries.push(entry.clone());
    st.save();
    Ok(entry)
}

fn handle_put(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    store: &Arc<Mutex<SaveStore>>,
    name: &str,
    appid: &str,
    token: &Option<String>,
    kind: SaveKind,
    files: Vec<FileMeta>,
) {
    if kind != SaveKind::Folder {
        send_simple_err(stream, "仅支持同步文件夹存档");
        return;
    }
    let entry = match resolve_put_entry(store, name, appid, token, kind) {
        Ok(entry) => entry,
        Err(e) => {
            send_simple_err(stream, &e);
            return;
        }
    };
    if entry.kind != kind {
        send_simple_err(stream, "两台电脑的存档类型不一致");
        return;
    }
    if let Err(e) = validate_incoming_files(&files, kind) {
        send_simple_err(stream, &e);
        return;
    }
    let target = PathBuf::from(&entry.path);
    if let Some(parent) = target.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            send_simple_err(stream, &format!("创建目录失败：{e}"));
            return;
        }
    }
    if target.exists() {
        match fs::metadata(&target) {
            Ok(meta) => {
                if meta.is_dir() != (kind == SaveKind::Folder) {
                    send_simple_err(stream, "本机存档路径类型不一致");
                    return;
                }
            }
            Err(e) => {
                send_simple_err(stream, &format!("读取本机存档失败：{e}"));
                return;
            }
        }
    }
    let stage = unique_sibling(&target, "gt_new");
    if kind == SaveKind::Folder {
        if let Err(e) = fs::create_dir_all(&stage) {
            send_simple_err(stream, &format!("创建临时目录失败：{e}"));
            return;
        }
        for meta in &files {
            let dest = join_rel(&stage, &meta.rel);
            if let Err(_) = read_exact_to_file(reader, &dest, meta.size, meta.mtime_ms) {
                let _ = remove_path(&stage);
                return;
            }
        }
    } else if let Err(_) = read_exact_to_file(reader, &stage, files[0].size, files[0].mtime_ms) {
        let _ = remove_path(&stage);
        return;
    }
    // 等发送方确认（发送方发送完文件后会再次校验本机存档未被改动）
    let ack_line = match read_json_line(reader, MAX_HEADER_BYTES) {
        Ok(l) => l,
        Err(_) => {
            let _ = remove_path(&stage);
            send_simple_err(stream, "发送方未确认传输");
            return;
        }
    };
    let ack: SimpleResp = match serde_json::from_slice(&ack_line) {
        Ok(a) => a,
        Err(_) => {
            let _ = remove_path(&stage);
            send_simple_err(stream, "传输确认无效");
            return;
        }
    };
    if !ack.ok {
        let _ = remove_path(&stage);
        let msg = if ack.error.is_empty() {
            "发送方取消了传输".to_string()
        } else {
            ack.error
        };
        send_simple_err(stream, &msg);
        return;
    }
    if let Err(e) = backup_existing(&entry.name, &target, kind) {
        let _ = remove_path(&stage);
        send_simple_err(stream, &e);
        return;
    }
    match replace_target(&target, &stage) {
        Ok(()) => send_simple(stream, true, "", Vec::new(), kind),
        Err(e) => send_simple_err(stream, &e),
    }
}

// ============================================================ 客户端同步 ============================================================

fn connect_peer_with(
    peer: &PeerView,
    connect_ms: u64,
    io_secs: u64,
) -> Result<TcpStream, String> {
    let ip: IpAddr = peer
        .ip
        .parse()
        .map_err(|_| "对方地址无效".to_string())?;
    let addr = SocketAddr::new(ip, peer.port);
    let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(connect_ms))
        .map_err(|_| format!("连接 {} 失败", peer.name))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(io_secs)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(io_secs)));
    Ok(stream)
}

fn connect_peer(peer: &PeerView) -> Result<TcpStream, String> {
    connect_peer_with(peer, 900, 20)
}

/// 只读获取局域网其它电脑的存档清单（手动打开存档页 / 刷新时使用，不会触发任何文件同步）。
pub fn fetch_peer_saves(peer: &PeerView, own_id: &str) -> Result<Vec<RemoteSaveInfo>, String> {
    fetch_manifest_from(peer, own_id, 15).map(|r| r.saves)
}

/// 把对方标准路径令牌映射为本机已存在的存档文件夹；非标准路径 / 本机不存在返回 None。
pub fn local_path_for_remote(remote: &RemoteSaveInfo) -> Option<String> {
    let tok = remote.token.as_deref()?;
    let p = resolve_token_local(tok)?;
    if !safe_auto_path(&p) {
        return None;
    }
    let norm = normalize_win_path(&p.to_string_lossy());
    if validate_save_folder(&norm).is_ok() {
        Some(norm)
    } else {
        None
    }
}

fn fetch_manifest_from(
    peer: &PeerView,
    own_id: &str,
    io_secs: u64,
) -> Result<ManifestResp, String> {
    let mut stream = connect_peer_with(peer, 600, io_secs)?;
    let req = Request::Manifest {
        from_id: own_id.to_string(),
    };
    write_json_line(&mut stream, &req)?;
    let mut reader = BufReader::new(stream);
    let line = read_json_line(&mut reader, MAX_HEADER_BYTES)?;
    let mut resp: ManifestResp =
        serde_json::from_slice(&line).map_err(|_| "对方清单格式无效".to_string())?;
    if !resp.ok {
        return Err(if resp.error.is_empty() {
            "对方拒绝访问".to_string()
        } else {
            resp.error
        });
    }
    resp.saves.truncate(MAX_REMOTE_SAVES);
    for s in &mut resp.saves {
        s.name = sanitize_save_name(&s.name);
        if s.path.chars().count() > 512 {
            s.path.clear();
        }
        if s.digest.chars().count() > 32 {
            s.digest.truncate(32);
        }
        if s.token.as_ref().map(|t| t.chars().count() > 512).unwrap_or(false) {
            s.token = None;
        }
    }
    resp.saves.retain(|s| !s.name.is_empty() && !s.path.is_empty());
    Ok(resp)
}

#[derive(Clone, Debug)]
pub struct ConfigPushResult {
    pub peer_name: String,
    pub ok: bool,
    pub message: String,
}

/// 把 AI 识别出的游戏配置推送给局域网其它电脑（后台线程调用；每个电脑只做目录映射 + 加列表，不传输存档）。
pub fn push_config_to_peers(
    peers: Vec<PeerView>,
    own_id: &str,
    name: &str,
    appid: &str,
    tokens: &[String],
) -> Vec<ConfigPushResult> {
    let mut out = Vec::new();
    for peer in peers {
        match rpc_configure(&peer, own_id, name, appid, tokens) {
            Ok(resp) => out.push(ConfigPushResult {
                peer_name: peer.name.clone(),
                ok: resp.ok,
                message: if resp.ok {
                    "已自动配置".to_string()
                } else if resp.error.is_empty() {
                    "对方拒绝配置".to_string()
                } else {
                    resp.error
                },
            }),
            Err(e) => out.push(ConfigPushResult {
                peer_name: peer.name.clone(),
                ok: false,
                message: e,
            }),
        }
    }
    out
}

fn rpc_configure(
    peer: &PeerView,
    own_id: &str,
    name: &str,
    appid: &str,
    tokens: &[String],
) -> Result<SimpleResp, String> {
    let mut stream = connect_peer_with(peer, 900, 6)?;
    let req = Request::Configure {
        from_id: own_id.to_string(),
        name: name.to_string(),
        appid: appid.to_string(),
        tokens: tokens.iter().take(12).cloned().collect(),
    };
    write_json_line(&mut stream, &req)?;
    let mut reader = BufReader::new(stream);
    let line = read_json_line(&mut reader, MAX_HEADER_BYTES)?;
    serde_json::from_slice(&line).map_err(|_| "对方响应无效".to_string())
}

fn rpc_ensure(
    peer: &PeerView,
    own_id: &str,
    name: &str,
    appid: &str,
    token: &str,
    kind: SaveKind,
) -> Result<bool, String> {
    let mut stream = connect_peer_with(peer, 900, 4)?;
    let req = Request::Ensure {
        from_id: own_id.to_string(),
        name: name.to_string(),
        appid: appid.to_string(),
        token: token.to_string(),
        kind,
    };
    write_json_line(&mut stream, &req)?;
    let mut reader = BufReader::new(stream);
    let line = read_json_line(&mut reader, MAX_HEADER_BYTES)?;
    let resp: SimpleResp =
        serde_json::from_slice(&line).map_err(|_| "对方响应无效".to_string())?;
    Ok(resp.ok)
}

fn download_save(
    peer: &PeerView,
    own_id: &str,
    remote: &RemoteSaveInfo,
    local: &SaveEntry,
) -> Result<(), String> {
    if remote.kind != local.kind {
        return Err("两台电脑的存档类型不一致".into());
    }
    let mut writer = connect_peer(peer)?;
    let req = Request::Get {
        from_id: own_id.to_string(),
        name: remote.name.clone(),
        appid: if !remote.appid.trim().is_empty() {
            remote.appid.clone()
        } else {
            local.appid.clone()
        },
    };
    write_json_line(&mut writer, &req)?;
    let read_clone = writer.try_clone().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(read_clone);
    let line = read_json_line(&mut reader, MAX_HEADER_BYTES)?;
    let resp: SimpleResp =
        serde_json::from_slice(&line).map_err(|_| "对方响应无效".to_string())?;
    if !resp.ok {
        return Err(if resp.error.is_empty() {
            "读取对方存档失败".to_string()
        } else {
            resp.error
        });
    }
    if resp.kind != local.kind {
        return Err("两台电脑的存档类型不一致".into());
    }
    if resp.files.is_empty() {
        return Err("对方存档为空或已变化".into());
    }
    validate_incoming_files(&resp.files, local.kind)?;
    let target = PathBuf::from(&local.path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let stage = unique_sibling(&target, "gt_new");
    if local.kind == SaveKind::Folder {
        if let Err(e) = fs::create_dir_all(&stage) {
            return Err(format!("创建临时目录失败：{e}"));
        }
        for meta in &resp.files {
            let dest = join_rel(&stage, &meta.rel);
            if let Err(e) = read_exact_to_file(&mut reader, &dest, meta.size, meta.mtime_ms) {
                let _ = remove_path(&stage);
                return Err(e);
            }
        }
    } else if let Err(e) = read_exact_to_file(&mut reader, &stage, resp.files[0].size, resp.files[0].mtime_ms) {
        let _ = remove_path(&stage);
        return Err(e);
    }
    // 对方发完文件后会附带传输校验结果；校验失败 / 中断则丢弃临时副本，不动本机存档
    let trailer_line = match read_json_line(&mut reader, MAX_HEADER_BYTES) {
        Ok(l) => l,
        Err(e) => {
            let _ = remove_path(&stage);
            return Err(format!("对方存档传输中断：{e}"));
        }
    };
    let trailer: SimpleResp = match serde_json::from_slice(&trailer_line) {
        Ok(t) => t,
        Err(_) => {
            let _ = remove_path(&stage);
            return Err("对方存档传输校验失败".to_string());
        }
    };
    if !trailer.ok {
        let _ = remove_path(&stage);
        return Err(if trailer.error.is_empty() {
            "对方存档在传输过程中发生变化，请重试".to_string()
        } else {
            trailer.error
        });
    }
    if let Err(e) = backup_existing(&local.name, &target, local.kind) {
        let _ = remove_path(&stage);
        return Err(e);
    }
    replace_target(&target, &stage)
}

fn upload_save(peer: &PeerView, own_id: &str, entry: &SaveEntry) -> Result<(), String> {
    let files = collect_local_files(&entry.path, entry.kind)?;
    if files.is_empty() {
        return Err("本机存档为空".into());
    }
    let metas: Vec<FileMeta> = files
        .iter()
        .map(|f| FileMeta {
            rel: f.rel.clone(),
            size: f.size,
            mtime_ms: f.mtime_ms,
        })
        .collect();
    validate_incoming_files(&metas, entry.kind)?;
    let token = to_token_path(&entry.path);
    let mut writer = connect_peer(peer)?;
    let read_clone = writer.try_clone().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(read_clone);
    let req = Request::Put {
        from_id: own_id.to_string(),
        name: entry.name.clone(),
        appid: entry.appid.clone(),
        token,
        kind: entry.kind,
        files: metas,
    };
    write_json_line(&mut writer, &req)?;
    let mut write_err: Option<String> = None;
    for f in &files {
        let mut fh = match File::open(&f.abs) {
            Ok(x) => x,
            Err(e) => {
                write_err = Some(format!("读取本机存档失败：{e}"));
                break;
            }
        };
        if let Err(e) = copy_exact_to(&mut fh, &mut writer, f.size) {
            write_err = Some(e);
            break;
        }
    }
    let _ = writer.flush();
    if let Some(e) = write_err {
        // 通知对端本方向已结束发送，避免对方继续等待剩余字节（否则双方可能各自等到超时）
        let _ = writer.shutdown(std::net::Shutdown::Write);
        if let Ok(line) = read_json_line(&mut reader, MAX_HEADER_BYTES) {
            if let Ok(resp) = serde_json::from_slice::<SimpleResp>(&line) {
                if !resp.ok && !resp.error.is_empty() {
                    return Err(resp.error);
                }
            }
        }
        return Err(e);
    }
    // 发完字节后重新校验本机存档快照；若期间被游戏写入/改动，则取消提交并用错误确认告知对方清理临时文件
    let unchanged = match collect_local_files(&entry.path, entry.kind) {
        Ok(now) => files_match_snapshot(&files, &now),
        Err(_) => false,
    };
    let ack = if unchanged {
        SimpleResp {
            ok: true,
            error: String::new(),
            files: Vec::new(),
            kind: entry.kind,
        }
    } else {
        SimpleResp {
            ok: false,
            error: "本机存档在同步过程中发生变化，请重试".to_string(),
            files: Vec::new(),
            kind: entry.kind,
        }
    };
    write_json_line(&mut writer, &ack)?;
    let _ = writer.flush();
    if !unchanged {
        return Err(if ack.error.is_empty() {
            "本机存档在同步过程中发生变化，请重试".to_string()
        } else {
            ack.error
        });
    }
    let line = read_json_line(&mut reader, MAX_HEADER_BYTES)?;
    let resp: SimpleResp =
        serde_json::from_slice(&line).map_err(|_| "对方响应无效".to_string())?;
    if !resp.ok {
        return Err(if resp.error.is_empty() {
            "对方拒绝写入".to_string()
        } else {
            resp.error
        });
    }
    Ok(())
}

#[derive(Default)]
struct SyncSummary {
    downloaded: usize,
    uploaded: usize,
    same: usize,
    unpaired: usize,
    failed: usize,
    first_error: Option<String>,
}

impl SyncSummary {
    fn push_err(&mut self, name: &str, err: &str) {
        if self.first_error.is_none() {
            self.first_error = Some(format!("{}：{}", name, err));
        }
    }
}

fn format_summary(res: Result<SyncSummary, String>) -> (String, bool) {
    match res {
        Err(e) => (format!("同步失败：{}", e), true),
        Ok(s) => {
            if s.failed > 0 {
                if s.downloaded + s.uploaded > 0 {
                    (
                        format!(
                            "同步部分完成：下载 {}，上传 {}，{} 项失败",
                            s.downloaded, s.uploaded, s.failed
                        ),
                        true,
                    )
                } else {
                    (
                        format!(
                            "同步失败：{}",
                            s.first_error.unwrap_or_else(|| "未知错误".to_string())
                        ),
                        true,
                    )
                }
            } else if s.downloaded + s.uploaded == 0 {
                if s.unpaired > 0 && s.same == 0 {
                    ("没有可同步的配对存档".to_string(), false)
                } else {
                    ("存档已是最新".to_string(), false)
                }
            } else {
                let mut t = format!("同步完成：下载 {}，上传 {}", s.downloaded, s.uploaded);
                if s.unpaired > 0 {
                    t.push_str(&format!("，{} 个未配对", s.unpaired));
                }
                (t, false)
            }
        }
    }
}

fn run_sync_job(
    store: &Arc<Mutex<SaveStore>>,
    shared: &Arc<Mutex<Shared>>,
    peer: &PeerView,
) -> Result<SyncSummary, String> {
    let (own_id, selected) = {
        let st = store.lock().map_err(|_| "存档数据忙".to_string())?;
        let sel: Vec<SaveEntry> = st
            .entries
            .iter()
            .filter(|e| e.sync && !e.name.is_empty() && !e.path.is_empty())
            .cloned()
            .collect();
        (st.device_id.clone(), sel)
    };
    if selected.is_empty() {
        return Err("请先勾选要同步的游戏".into());
    }
    let resp = fetch_manifest_from(peer, &own_id, 15)?;
    let mut remote_saves = resp.saves;
    let _ = shared;

    // 如果本机勾选了对方清单里没有的标准路径存档，让对方按标准路径令牌补上条目（仅手动一键同步时发生）
    let need_ensure: Vec<(String, String, String, SaveKind)> = selected
        .iter()
        .filter_map(|e| {
            if remote_saves
                .iter()
                .any(|r| same_game(&e.appid, &e.name, &r.appid, &r.name))
            {
                return None;
            }
            to_token_path(&e.path).map(|t| (e.name.clone(), e.appid.clone(), t, e.kind))
        })
        .collect();
    let mut ensured = false;
    for (name, appid, token, kind) in need_ensure {
        match rpc_ensure(peer, &own_id, &name, &appid, &token, kind) {
            Ok(true) => ensured = true,
            Ok(false) => {}
            Err(e) => return Err(e),
        }
    }
    if ensured {
        let r2 = fetch_manifest_from(peer, &own_id, 15)?;
        remote_saves = r2.saves;
    }

    let mut summary = SyncSummary::default();
    for e in &selected {
        let Some(r) = remote_saves
            .iter()
            .find(|r| same_game(&e.appid, &e.name, &r.appid, &r.name))
        else {
            summary.unpaired += 1;
            continue;
        };
        if !r.sync {
            summary.failed += 1;
            summary.push_err(&e.name, "对方未勾选该游戏");
            continue;
        }
        let files = match collect_local_files(&e.path, e.kind) {
            Ok(f) => f,
            Err(err) => {
                summary.failed += 1;
                summary.push_err(&e.name, &err);
                continue;
            }
        };
        let lm = meta_from_local(&files, e.kind);
        let both_empty = lm.file_count == 0 && r.file_count == 0;
        if both_empty {
            summary.same += 1;
            continue;
        }
        let same = lm.mtime_ms == r.mtime_ms
            && lm.file_count == r.file_count
            && lm.size == r.size
            && lm.digest == r.digest;
        if same {
            summary.same += 1;
            continue;
        }
        let local_wins = if r.file_count == 0 && lm.file_count > 0 {
            true
        } else if lm.file_count == 0 && r.file_count > 0 {
            false
        } else if lm.mtime_ms != r.mtime_ms {
            lm.mtime_ms > r.mtime_ms
        } else {
            lm.digest.as_str() > r.digest.as_str()
        };
        if r.kind != e.kind {
            summary.failed += 1;
            summary.push_err(&e.name, "两台电脑的存档类型不一致（文件夹 / 文件）");
            continue;
        }
        if local_wins {
            match upload_save(peer, &own_id, e) {
                Ok(()) => summary.uploaded += 1,
                Err(err) => {
                    summary.failed += 1;
                    summary.push_err(&e.name, &err);
                }
            }
        } else {
            match download_save(peer, &own_id, r, e) {
                Ok(()) => summary.downloaded += 1,
                Err(err) => {
                    summary.failed += 1;
                    summary.push_err(&e.name, &err);
                }
            }
        }
    }
    Ok(summary)
}
