//! 「存档」独立标签页：游戏存档列表（封面 / 名称 / 路径）+ 阿里云盘单个游戏手动同步（云端无存档自动上传，有存档时询问覆盖方向）。
//! 添加 / 编辑游戏弹窗：可选游戏安装文件夹交给 AI（OpenAI 兼容接口 + 联网搜索）自动识别存档位置、
//! 下载封面；同时保留手动填写名称、手动选择存档文件夹、搜索/上传封面。
//! 云同步只走阿里云盘：扫码登录后自动获取并保存令牌，存档文件直连阿里云盘开放平台接口上传/下载。
//! 输入框使用原生 Win32 EDIT 浮层（见 native_input.rs），掌机触摸 / 输入法 / 物理键盘均可正常输入。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::cover;
use crate::sync::{self, SaveEntry, SaveKind};
use egui::{Align2, Color32, Id, Order, Painter, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CARD_H: f32 = 180.0;
const CARD_GAP: f32 = 10.0;
const COVER_H: f32 = 120.0;
const MODAL_RESULTS_EXTRA_H: f32 = 214.0;

// 原生输入框 ID（全局唯一）：名称 / 游戏安装文件夹 / 本机存档文件夹 / 游戏库搜索
const FIELD_NAME: u64 = 0x5F00_0001;
const FIELD_GAME_DIR: u64 = 0x5F00_0002;
const FIELD_PATH: u64 = 0x5F00_0003;
pub(super) const FIELD_LIB_SEARCH: u64 = 0x5F00_0010;

/// 游戏库页面（存档页）自己的视图状态：搜索、筛选、排序、详情页与本地存档统计缓存。
#[derive(Clone, Debug, Default)]
pub struct SaveLibraryUi {
    /// 搜索关键词（游戏名 / AppID / 存档路径）
    pub query: String,
    /// 0 全部 / 1 Steam / 2 其他平台（含本地） / 3 已同步过
    pub filter: u8,
    /// 0 名称 / 1 平台 / 2 最近加入
    pub sort: u8,
    /// 当前打开详情的游戏（规范化名称键），None = 游戏库列表
    pub detail_key: Option<String>,
    pub detail_scroll: f32,
    pub detail_delete_armed: bool,
    pub detail_info_key: String,
    pub detail_exists: bool,
    pub detail_files: usize,
    pub detail_bytes: u64,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 以 16:9 封面源图裁切填满目标矩形的 UV（不拉伸变形）。
fn cover_uv_fit(rect: Rect) -> Rect {
    let dst = (rect.width() / rect.height().max(1.0)).max(0.01);
    let src = 16.0 / 9.0;
    if dst > src {
        let vh = src / dst;
        let pad = ((1.0 - vh) * 0.5).clamp(0.0, 0.5);
        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
    } else {
        let vw = dst / src;
        let pad = ((1.0 - vw) * 0.5).clamp(0.0, 0.5);
        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
    }
}

fn fmt_bytes_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

fn fmt_ago_short(ms: u64) -> String {
    if ms == 0 {
        return "从未同步".to_string();
    }
    let secs = now_unix_ms().saturating_sub(ms) / 1000;
    if secs < 60 {
        "刚刚".to_string()
    } else if secs < 3600 {
        format!("{} 分钟前", secs / 60)
    } else if secs < 86400 {
        format!("{} 小时前", secs / 3600)
    } else {
        format!("{} 天前", secs / 86400)
    }
}

/// 统计本机存档文件夹（不存在的返回 exists=false）；限制遍历规模避免 UI 卡顿。
fn folder_summary(path: &str) -> (bool, usize, u64) {
    let root = std::path::Path::new(path.trim());
    if path.trim().is_empty() || !root.exists() {
        return (false, 0, 0);
    }
    if root.is_file() {
        let len = fs::metadata(root).map(|m| m.len()).unwrap_or(0);
        return (true, 1, len);
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack: Vec<std::path::PathBuf> = vec![root.to_path_buf()];
    let mut visited_dirs = 0usize;
    while let Some(dir) = stack.pop() {
        if visited_dirs >= 64 || files >= 4096 {
            break;
        }
        visited_dirs += 1;
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            if files >= 4096 {
                break;
            }
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_dir() {
                stack.push(ent.path());
            } else if ft.is_file() {
                files += 1;
                bytes = bytes.saturating_add(ent.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    (true, files, bytes)
}

/// 把 AI 联网搜索返回的来源 URL 归纳成简短的中文来源摘要，便于状态行提示可信度。
fn summarize_web_sources(sources: &[String]) -> String {
    let mut labels: Vec<String> = Vec::new();
    for u in sources.iter() {
        let l = u.to_lowercase();
        let label = if l.contains("pcgamingwiki.com") {
            "PCGamingWiki"
        } else if l.contains("steamcommunity.com") {
            "Steam 社区"
        } else if l.contains("ludusavi") {
            "Ludusavi"
        } else if l.contains("powerpyx.com") {
            "PowerPyx"
        } else if l.contains("game8.co") {
            "Game8"
        } else if l.contains("gamewith.net") {
            "GameWith"
        } else if l.contains("trueachievements.com") {
            "TrueAchievements"
        } else if l.contains("savegame.pro") {
            "SaveGame.pro"
        } else if l.contains("gamepressure.com") {
            "GamePressure"
        } else if l.contains("gamesradar.com") {
            "GamesRadar"
        } else if l.contains("gamefaqs.gamespot.com") {
            "GameFAQs"
        } else if l.contains("ign.com") {
            "IGN"
        } else if l.contains("gamespot.com") {
            "GameSpot"
        } else if l.contains("pcgamer.com") {
            "PC Gamer"
        } else if l.contains("3dmgame.com") {
            "3DM"
        } else if l.contains("ali213.net") {
            "游侠网"
        } else if l.contains("gamersky.com") {
            "游民星空"
        } else if l.contains("bilibili.com") {
            "Bilibili"
        } else if l.contains("zhihu.com") {
            "知乎"
        } else if l.contains("reddit.com") {
            "Reddit"
        } else if l.contains("nexusmods.com") {
            "Nexus Mods"
        } else {
            continue;
        };
        if !labels.iter().any(|x| x == label) {
            labels.push(label.to_string());
        }
        if labels.len() >= 3 {
            break;
        }
    }
    if labels.is_empty() {
        format!("{} 个来源", sources.len())
    } else {
        format!("{} 个来源：{}", sources.len(), labels.join(" / "))
    }
}

fn infer_platform(appid: &str, install_dir: &str) -> String {
    if !sync::sanitize_appid(appid).is_empty() {
        "Steam".to_string()
    } else if !install_dir.trim().is_empty() {
        "本地".to_string()
    } else {
        String::new()
    }
}

/// 在本机已安装游戏库里为存档条目找同名 / 同 AppID 的游戏：AppID 精确优先，其次规范化标题，最后唯一的包含匹配。
fn find_library_match<'a>(
    games: &'a [crate::gamelib::GameInstall],
    name: &str,
    appid: &str,
) -> Option<&'a crate::gamelib::GameInstall> {
    let aid = sync::sanitize_appid(appid);
    if !aid.is_empty() {
        if let Some(g) = games
            .iter()
            .find(|g| g.platform == "Steam" && sync::sanitize_appid(&g.id) == aid)
        {
            return Some(g);
        }
    }
    let nk = title_key(name);
    if nk.is_empty() {
        return None;
    }
    if let Some(g) = games.iter().find(|g| title_key(&g.name) == nk) {
        return Some(g);
    }
    // 允许「英文名（中文名）」这类双语标题：取括号前主标题再精确匹配；不做宽松的包含匹配，避免回填到别的游戏目录
    let main_name = |s: &str| -> String {
        let head = s
            .split(['(', '（', '['])
            .next()
            .unwrap_or(s)
            .trim();
        title_key(head)
    };
    let nm = main_name(name);
    if nm.len() >= 3 {
        if let Some(g) = games.iter().find(|g| main_name(&g.name) == nm) {
            return Some(g);
        }
    }
    None
}

fn lookup_installed_game(name: &str, appid: &str) -> Option<crate::gamelib::GameInstall> {
    let lib = crate::gamelib::scan_library();
    find_library_match(&lib.games, name, appid).cloned()
}

/// 把本机游戏库匹配到的安装目录 / 平台 / AppID 回填进条目；返回是否有改动。
/// 只在条目「没有保存过游戏目录」时补全安装目录，绝不覆盖用户已保存的路径（即使该路径当前不存在）。
fn apply_install_from_game(e: &mut SaveEntry, g: &crate::gamelib::GameInstall) -> bool {
    let mut changed = false;
    let dir = sync::normalize_win_path(&g.install_dir);
    if e.install_dir.trim().is_empty() && !dir.is_empty() {
        e.install_dir = dir;
        changed = true;
    }
    let plat = g.platform.trim();
    if !plat.is_empty() && e.platform.trim() != plat {
        e.platform = plat.to_string();
        changed = true;
    }
    if e.appid.trim().is_empty() && g.platform == "Steam" {
        let id = sync::sanitize_appid(&g.id);
        if !id.is_empty() {
            e.appid = id;
            changed = true;
        }
    }
    changed
}

fn cover_key(appid: &str, name: &str) -> String {
    let a = sync::sanitize_appid(appid);
    if a.is_empty() {
        format!("n:{}", norm_name(name))
    } else {
        format!("a:{}", a)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveCloudAction {
    Push,
    Pull,
}

/// 存档页后台任务：列表封面 / 阿里云盘云同步。
pub(crate) enum SaveAutoMsg {
    Cover {
        appid: String,
        name: String,
        result: Result<String, String>,
    },
    Cloud {
        idx: usize,
        name: String,
        result: Result<crate::cloud::SingleSyncResult, String>,
        auth: crate::cloud::CloudAuth,
    },
    /// 云同步进度回调（打包 / 上传 / 下载 / 解压）
    CloudProgress {
        idx: usize,
        progress: crate::cloud::SyncProgress,
    },
    /// 拉取前只读预览：Ok(None) = 云端还没有该游戏存档
    CloudPreview {
        idx: usize,
        name: String,
        result: Result<Option<crate::cloud::CloudCompare>, String>,
        auth: crate::cloud::CloudAuth,
    },
    /// 游戏库条目元数据后台回填完成（从已安装游戏库补齐安装目录 / 平台 / AppID）
    MetaDone {
        changed: bool,
    },
}

/// 后台任务（封面 / 搜索 / 自动识别存档位置）回传消息。
pub(crate) enum SaveBgMsg {
    Cover {
        gen: u64,
        result: Result<String, String>,
    },
    Search {
        gen: u64,
        result: Result<Vec<cover::CoverItem>, String>,
    },
    /// 搜索结果预览图：后台下载并解码为 160×90 RGBA 后回传，不写封面缓存文件
    Preview {
        gen: u64,
        index: usize,
        result: Result<(usize, usize, Vec<u8>), String>,
    },
    Ai {
        gen: u64,
        result: Result<crate::ai::AiSaveResult, String>,
    },
    /// 游戏库扫描结果（平台库 + 自定义来源，已在后台匹配好存档位置）
    Library {
        gen: u64,
        token: u64,
        result: Result<Vec<LibraryScanItem>, String>,
    },
}

/// 阿里云盘扫码登录后台任务消息。
pub(crate) enum CloudLoginMsg {
    Qr {
        gen: u64,
        result: Result<crate::cloud::QrCodeInfo, String>,
    },
    Status {
        gen: u64,
        text: String,
    },
    Scanned {
        gen: u64,
    },
    Done {
        gen: u64,
        result: Result<crate::cloud::CloudAuth, String>,
    },
}

impl CloudLoginMsg {
    fn gen(&self) -> u64 {
        match self {
            CloudLoginMsg::Qr { gen, .. }
            | CloudLoginMsg::Status { gen, .. }
            | CloudLoginMsg::Scanned { gen }
            | CloudLoginMsg::Done { gen, .. } => *gen,
        }
    }
}

fn cloud_login_worker(
    gen: u64,
    active: std::sync::Arc<AtomicU64>,
    tx: mpsc::Sender<CloudLoginMsg>,
    ctx: Context,
) {
    let alive = || active.load(Ordering::SeqCst) == gen;
    if !alive() {
        return;
    }
    let info = match crate::cloud::login_qr_start() {
        Ok(i) => i,
        Err(e) => {
            let _ = tx.send(CloudLoginMsg::Qr { gen, result: Err(e) });
            ctx.request_repaint();
            return;
        }
    };
    let _ = tx.send(CloudLoginMsg::Qr { gen, result: Ok(info.clone()) });
    ctx.request_repaint();
    let started = Instant::now();
    let ttl = Duration::from_secs(info.expires_in.clamp(60, 600));
    let mut errs = 0u32;
    let mut scanned = false;
    loop {
        if !alive() {
            return;
        }
        if started.elapsed() >= ttl {
            let _ = tx.send(CloudLoginMsg::Done {
                gen,
                result: Err("二维码已过期，请刷新二维码重试".into()),
            });
            ctx.request_repaint();
            return;
        }
        std::thread::sleep(Duration::from_millis(1800));
        if !alive() {
            return;
        }
        match crate::cloud::login_qr_poll(&info.session_id) {
            Ok(crate::cloud::QrPoll::Waiting) => {
                errs = 0;
            }
            Ok(crate::cloud::QrPoll::Scanned) => {
                errs = 0;
                if !scanned {
                    scanned = true;
                    let _ = tx.send(CloudLoginMsg::Scanned { gen });
                    ctx.request_repaint();
                }
            }
            Ok(crate::cloud::QrPoll::Expired) => {
                let _ = tx.send(CloudLoginMsg::Done {
                    gen,
                    result: Err("二维码已过期，请刷新二维码重试".into()),
                });
                ctx.request_repaint();
                return;
            }
            Ok(crate::cloud::QrPoll::Confirmed) => {
                let _ = tx.send(CloudLoginMsg::Status {
                    gen,
                    text: "已扫码并确认，正在换取登录令牌…".into(),
                });
                ctx.request_repaint();
                let (access_token, refresh_token, user_name) =
                    match crate::cloud::exchange_login(&info.session_id) {
                        Ok(t) => t,
                        Err(e) => {
                            let _ = tx.send(CloudLoginMsg::Done {
                                gen,
                                result: Err(e),
                            });
                            ctx.request_repaint();
                            return;
                        }
                    };
                if !alive() {
                    return;
                }
                let _ = tx.send(CloudLoginMsg::Status {
                    gen,
                    text: "已获取令牌，正在读取云盘信息…".into(),
                });
                ctx.request_repaint();
                let res = crate::cloud::finish_qr_login(&access_token, &refresh_token, &user_name);
                let _ = tx.send(CloudLoginMsg::Done { gen, result: res });
                ctx.request_repaint();
                return;
            }
            Err(e) => {
                errs += 1;
                if errs == 1 {
                    let _ = tx.send(CloudLoginMsg::Status {
                        gen,
                        text: "网络波动，正在重试…".into(),
                    });
                    ctx.request_repaint();
                }
                if errs >= 4 {
                    let _ = tx.send(CloudLoginMsg::Done {
                        gen,
                        result: Err(e),
                    });
                    ctx.request_repaint();
                    return;
                }
            }
        }
    }
}

/// 扫码登录弹窗状态（全局最上层弹窗，可从设置页或存档页打开）。
pub(crate) struct CloudLoginModal {
    pub gen: u64,
    pub qr_tex: Option<egui::TextureHandle>,
    pub status: String,
    pub error: Option<String>,
    pub busy: bool,
    pub scanned: bool,
    /// 登录进度：0 生成二维码 / 1 等待扫码 / 2 已扫码待确认 / 3 确认后登录中
    pub step: u8,
    /// 从存档页「云同步」触发时为 true：登录成功后自动开始同步
    pub pending_sync: bool,
}

/// 云存档覆盖确认弹窗：云端有存档且内容与本机不同，让用户选择拉取或上传覆盖。
pub(crate) struct SaveCloudChoiceModal {
    pub idx: usize,
    pub name: String,
    pub compare: crate::cloud::CloudCompare,
}

pub(crate) fn is_cloud_choice_item(id: u64) -> bool {
    matches!(
        id,
        ids::SAVE_CLOUD_CANCEL | ids::SAVE_CLOUD_PULL | ids::SAVE_CLOUD_PUSH
    )
}

enum CoverJobMode {
    Scrape,
    AppId(String),
    Url(String),
    Local(String),
}

/// 游戏库后台扫描返回的单个候选游戏。
#[derive(Clone, Debug)]
pub(crate) struct LibraryScanItem {
    pub dir: String,
    pub name: String,
    pub platform: String,
    pub appid: String,
    pub save_path: String,
    pub path_exists: bool,
    pub community_used: bool,
}

/// 游戏库弹窗中的游戏条目（含勾选 / 已添加状态）。
#[derive(Clone, Debug)]
pub(crate) struct LibraryCandidate {
    pub dir: String,
    pub name: String,
    pub platform: String,
    pub appid: String,
    pub save_path: String,
    pub path_exists: bool,
    pub community_used: bool,
    pub already_added: bool,
    pub checked: bool,
}

/// 存档页「游戏库」弹窗状态（复用 SaveGameModal 外壳）。
pub(crate) struct SaveLibraryState {
    pub busy: bool,
    /// 扫描会话代号：重新扫描时递增，忽略旧扫描结果
    pub token: u64,
    pub note: String,
    pub error: Option<String>,
    pub items: Vec<LibraryCandidate>,
    pub scroll: f32,
}

fn platform_rank(p: &str) -> u8 {
    match p {
        "Steam" => 0,
        "Epic" => 1,
        "GOG" => 2,
        "Xbox" => 3,
        "Ubisoft" => 4,
        _ => 5,
    }
}

fn platform_color(p: &str) -> (Color32, Color32) {
    match p {
        "Steam" => (BLUE, BLUE_BG),
        "Epic" => (PURPLE, PURPLE_BG),
        "GOG" => (AMBER, AMBER_BG),
        "Xbox" => (GREEN, GREEN_BG),
        "Ubisoft" => (RED, RED_BG),
        _ => (TEXT2, CARD3),
    }
}

/// 后台线程执行：扫描平台游戏库 + 自定义来源，并批量匹配社区存档位置。
fn scan_library_items(custom_paths: &[String]) -> Result<Vec<LibraryScanItem>, String> {
    let mut games: Vec<crate::gamelib::GameInstall> = crate::gamelib::scan_library().games;
    for p in custom_paths {
        games.extend(crate::gamelib::scan_custom_source(p));
    }
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut uniq: Vec<crate::gamelib::GameInstall> = Vec::new();
    for g in games {
        if g.install_dir.trim().is_empty() {
            continue;
        }
        let key = crate::gamelib::norm_path(&g.install_dir);
        if key.len() <= 3 || !seen.insert(key) {
            continue;
        }
        uniq.push(g);
    }
    uniq.sort_by(|a, b| {
        platform_rank(a.platform)
            .cmp(&platform_rank(b.platform))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let inputs: Vec<(String, String, String)> = uniq
        .iter()
        .map(|g| {
            let appid = if g.platform == "Steam" {
                sync::sanitize_appid(&g.id)
            } else {
                String::new()
            };
            (g.install_dir.clone(), g.name.clone(), appid)
        })
        .collect();
    let guesses = crate::ai::guess_saves_for_library(&inputs);
    let mut out = Vec::with_capacity(uniq.len());
    for (i, g) in uniq.into_iter().enumerate() {
        let guess = guesses.get(i).cloned().unwrap_or_default();
        let appid = if !guess.appid.trim().is_empty() {
            sync::sanitize_appid(&guess.appid)
        } else if g.platform == "Steam" {
            sync::sanitize_appid(&g.id)
        } else {
            String::new()
        };
        out.push(LibraryScanItem {
            dir: sync::normalize_win_path(&g.install_dir),
            name: if guess.game_name.trim().is_empty() {
                g.name
            } else {
                guess.game_name
            },
            platform: g.platform.to_string(),
            appid,
            save_path: guess.path,
            path_exists: guess.path_exists,
            community_used: guess.community_used,
        });
    }
    Ok(out)
}

pub(crate) struct SaveGameModal {
    /// 弹窗会话代号：重新打开后忽略旧会话的后台结果
    pub gen: u64,
    /// 编辑已有条目时的原名称；None = 新增
    pub editing: Option<String>,
    pub name: String,
    pub path: String,
    pub cover: String,
    pub error: Option<String>,
    pub focus_pending: bool,
    /// 游戏安装文件夹（交给 AI 分析目录并联网搜索存档位置）
    pub game_dir: String,
    /// 名称最近一次被修改的时刻（用于停顿 800ms 后自动刮削封面）
    pub name_edit_at: Option<Instant>,
    /// 已经为哪个规范化名称自动刮削过封面（避免同一名称反复请求）
    pub auto_done_for: String,
    pub ai_busy: bool,
    pub ai_note: String,
    pub cover_busy: bool,
    pub search_busy: bool,
    pub path_note: String,
    pub cover_note: String,
    pub results: Vec<cover::CoverItem>,
    pub results_open: bool,
    pub appid: Option<String>,
    /// 弹窗内删除按钮已点过一次（再点一次才真正删除）
    pub delete_armed: bool,
    /// Some = 当前弹窗处于「游戏库」扫描 / 批量导入模式；None = 添加 / 编辑单个游戏
    pub library: Option<SaveLibraryState>,
}

/// 添加 / 编辑游戏弹窗内可被手柄方向键选中的控件（屏蔽背后的页面控件）。
pub(crate) fn is_save_modal_item(id: u64) -> bool {
    matches!(
        id,
        ids::SAVE_EDIT_CANCEL
            | ids::SAVE_EDIT_SAVE
            | ids::SAVE_EDIT_AI
            | ids::SAVE_EDIT_AI_WEB
            | ids::SAVE_EDIT_PICK_GAME_DIR
            | ids::SAVE_EDIT_PICK_FOLDER
            | ids::SAVE_EDIT_COVER_SCRAPE
            | ids::SAVE_EDIT_COVER_SEARCH
            | ids::SAVE_EDIT_COVER_UPLOAD
            | ids::SAVE_EDIT_COVER_BACK
            | ids::SAVE_EDIT_DELETE
            | ids::LIB_CLOSE
            | ids::LIB_PICK_FOLDER
            | ids::LIB_PICK_FILE
            | ids::LIB_RESCAN
            | ids::LIB_CLEAR_CUSTOM
            | ids::LIB_IMPORT
            | ids::LIB_TOGGLE_ALL
    ) || ids::save_cover_result_idx(id).is_some()
        || ids::lib_item_idx(id).is_some()
}

/// 扫码登录弹窗内可被方向键选中的控件。
pub(crate) fn is_cloud_login_item(id: u64) -> bool {
    matches!(id, ids::CLOUD_LOGIN_CLOSE | ids::CLOUD_LOGIN_RETRY)
}

fn norm_name(s: &str) -> String {
    s.trim().to_lowercase()
}

fn title_key(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// 小型图标按钮（列表行的编辑 / 删除等）。
#[allow(clippy::too_many_arguments)]
fn icon_button(
    ui: &Ui,
    p: &Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    icon: &str,
    color: Color32,
    enabled: bool,
) -> bool {
    let resp = ui.interact(rect, Id::new(id), if enabled { Sense::click() } else { Sense::hover() });
    let focused = if enabled { nav.register(id, rect) } else { false };
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked();
    if clicked {
        nav.focus(id);
    }
    let hover_t = anim_bool(ui.ctx(), Id::new(("save_icon_btn", id)), hovered, 0.10);
    if hover_t > 0.01 {
        p.rect_filled(rect, Rounding::same(8.0), mix(Color32::TRANSPARENT, CARD_HOVER, hover_t));
    }
    draw_icon(p, icon, rect.center(), 6.0, if enabled { color } else { alpha(color, 90) }, 1.8);
    focus_ring(ui, p, id, rect, 8.0, focused);
    clicked
}

/// 垂直渐变（顶 → 底），用于封面底部压暗以保证叠加文字可读。
fn draw_vertical_gradient(p: &Painter, rect: Rect, top_color: Color32, bottom_color: Color32) {
    use egui::epaint::{Vertex, WHITE_UV};
    if rect.width() <= 0.5 || rect.height() <= 0.5 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    let i0 = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex {
        pos: rect.left_top(),
        uv: WHITE_UV,
        color: top_color,
    });
    mesh.vertices.push(Vertex {
        pos: rect.right_top(),
        uv: WHITE_UV,
        color: top_color,
    });
    mesh.vertices.push(Vertex {
        pos: rect.left_bottom(),
        uv: WHITE_UV,
        color: bottom_color,
    });
    mesh.vertices.push(Vertex {
        pos: rect.right_bottom(),
        uv: WHITE_UV,
        color: bottom_color,
    });
    mesh.indices
        .extend_from_slice(&[i0, i0 + 1, i0 + 2, i0 + 1, i0 + 3, i0 + 2]);
    p.add(egui::Shape::mesh(mesh));
}

/// 游戏库平台徽标（深色半透明胶囊 + 平台色圆点 + 名称），返回占用宽度。
fn draw_platform_badge(p: &Painter, left: f32, cy: f32, label: &str, accent: Color32) -> f32 {
    let text_font = bold(8.6);
    let tw = p
        .layout_no_wrap(label.to_string(), text_font.clone(), Color32::WHITE)
        .size()
        .x;
    let w = tw + 24.0;
    let rect = Rect::from_min_size(Pos2::new(left, cy - 10.0), egui::vec2(w, 20.0));
    p.rect(
        rect,
        Rounding::same(10.0),
        alpha(CARD, 232),
        Stroke::new(1.0_f32, alpha(accent, 160)),
    );
    p.circle_filled(Pos2::new(rect.left() + 10.0, cy), 2.6, accent);
    p.text(
        Pos2::new(rect.left() + 16.0, cy),
        Align2::LEFT_CENTER,
        label,
        text_font,
        Color32::WHITE,
    );
    w
}

impl App {
    // ============================================================ 封面纹理（低内存：160×90 RGBA）

    pub(super) fn save_cover_texture(&mut self, ctx: &Context, path: &str) -> Option<egui::TextureId> {
        if path.trim().is_empty() {
            return None;
        }
        if let Some(v) = self.save_cover_tex.get(path) {
            return v.as_ref().map(|t| t.id());
        }
        match cover::load_cover_raw(path) {
            Ok((w, h, rgba)) => {
                let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                let tex = ctx.load_texture(
                    format!("save_cover:{path}"),
                    img,
                    egui::TextureOptions::LINEAR,
                );
                let id = tex.id();
                self.save_cover_tex.insert(path.to_string(), Some(tex));
                Some(id)
            }
            Err(_) => {
                // 不缓存失败占位：文件可能稍后才写入/修复，下一帧重新读取即可显示。
                self.save_cover_tex.remove(path);
                None
            }
        }
    }

    // ============================================================ 后台任务

    fn spawn_save_job<F>(&self, ctx: &Context, f: F)
    where
        F: FnOnce() -> SaveBgMsg + Send + 'static,
    {
        let tx = self.save_bg_tx.clone();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-save-cover".into())
            .spawn(move || {
                let msg = f();
                let _ = tx.send(msg);
                ctx.request_repaint();
            });
    }

    /// 重新识别存档位置：优先直接查询 Ludusavi / PCGamingWiki 社区存档库（无需 AI 模型），
    /// 社区库未收录或暂不可用时再用已配置的 AI 模型兜底（分析游戏目录 + 联网搜索）。
    fn launch_ai_job(&mut self, ctx: &Context) {
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.ai_busy {
            return;
        }
        let mut game_dir = sync::normalize_win_path(m.game_dir.trim());
        // 游戏安装目录缺失 / 失效：先按 AppID / 游戏名从本机已安装游戏库找回
        if game_dir.is_empty() || !std::path::Path::new(&game_dir).is_dir() {
            let name_now = m.name.clone();
            let appid_now = m.appid.clone().unwrap_or_default();
            if let Some(g) = lookup_installed_game(&name_now, &appid_now) {
                let dir = sync::normalize_win_path(&g.install_dir);
                if !dir.is_empty() && std::path::Path::new(&dir).is_dir() {
                    m.game_dir = dir.clone();
                    game_dir = dir;
                    if m.appid.as_deref().unwrap_or("").trim().is_empty() && g.platform == "Steam" {
                        let id = sync::sanitize_appid(&g.id);
                        if !id.is_empty() {
                            m.appid = Some(id);
                        }
                    }
                    m.error = None;
                }
            }
        }
        let name_hint = m.name.trim().to_string();
        let dir_ok = !game_dir.is_empty() && std::path::Path::new(&game_dir).is_dir();
        if name_hint.is_empty() && !dir_ok {
            m.error = Some("请先填写游戏名称，或点「选择」指定游戏安装文件夹".into());
            m.ai_note.clear();
            ctx.request_repaint();
            return;
        }
        let appid_hint = m.appid.clone().unwrap_or_default();
        let game_dir_persist = m.game_dir.clone();
        self.persist_edit_game_dir(&game_dir_persist, ctx);
        let cfg = crate::ai::AiConfig::new(
            &self.settings.ai_base_url,
            &self.settings.ai_model,
            &self.settings.ai_api_key,
        );
        let cfg_ok = cfg.is_configured();
        let Some(m) = self.save_game_modal.as_mut() else { return };
        let gen = m.gen;
        m.ai_busy = true;
        m.error = None;
        m.ai_note = "正在查询社区存档库（Ludusavi / PCGamingWiki，首次使用需下载约 18MB）…".into();
        m.delete_armed = false;
        self.spawn_save_job(ctx, move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // 1) 直接查社区存档数据库（Ludusavi Manifest，数据来自 PCGamingWiki），不依赖 AI 模型
                if let Some(d) = crate::ai::lookup_save_database(
                    &name_hint,
                    &appid_hint,
                    if dir_ok { &game_dir } else { "" },
                ) {
                    let known_name = if !name_hint.trim().is_empty() {
                        name_hint.trim().to_string()
                    } else {
                        d.game_name.clone()
                    };
                    let known_appid = if !appid_hint.trim().is_empty() {
                        sync::sanitize_appid(&appid_hint)
                    } else {
                        d.appid.clone()
                    };
                    return Ok(crate::ai::AiSaveResult {
                        game_name: known_name,
                        appid: known_appid,
                        path: d.path,
                        path_exists: d.path_exists,
                        cover: String::new(),
                        tokens: Vec::new(),
                        notes: String::new(),
                        search_used: false,
                        community_used: true,
                        sources: vec!["Ludusavi Manifest（PCGamingWiki）".into()],
                        install_dir: d.install_dir,
                        direct_db: true,
                    });
                }
                // 2) 社区库没有收录 / 暂不可用：已配置 AI 模型时兜底识别
                if cfg_ok && dir_ok {
                    crate::ai::recognize_and_configure_ex(&cfg, &game_dir, &name_hint, &appid_hint)
                } else if !dir_ok {
                    Err("社区存档库（Ludusavi / PCGamingWiki）未收录或暂不可用；请点「选择」指定游戏安装文件夹后再试，或手动填写存档文件夹".to_string())
                } else if !cfg_ok {
                    Err("社区存档库（Ludusavi / PCGamingWiki）未收录该游戏；可在设置页配置 AI 模型后再识别，或手动选择存档文件夹".to_string())
                } else {
                    Err("未能识别存档位置，请手动选择存档文件夹".to_string())
                }
            }))
            .unwrap_or_else(|_| Err("识别过程异常中断，请重试或手动填写".to_string()));
            SaveBgMsg::Ai { gen, result }
        });
        ctx.request_repaint();
    }

    /// 编辑页「AI 联网搜索」：强制走 AI + 联网搜索（Bing/DDG 检索 PCGamingWiki / Steam 社区指南 / 攻略站摘录），
    /// 即使社区存档库已命中也可用它对高可信来源做交叉印证；没有游戏目录时按名称 + AppID 搜索。
    fn launch_ai_web_job(&mut self, ctx: &Context) {
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.ai_busy {
            return;
        }
        let cfg = crate::ai::AiConfig::new(
            &self.settings.ai_base_url,
            &self.settings.ai_model,
            &self.settings.ai_api_key,
        );
        if !cfg.is_configured() {
            let hint = cfg.missing_hint();
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some(hint);
                m.ai_note.clear();
            }
            ctx.request_repaint();
            return;
        }
        let mut game_dir = sync::normalize_win_path(m.game_dir.trim());
        if game_dir.is_empty() || !std::path::Path::new(&game_dir).is_dir() {
            let name_now = m.name.clone();
            let appid_now = m.appid.clone().unwrap_or_default();
            if let Some(g) = lookup_installed_game(&name_now, &appid_now) {
                let dir = sync::normalize_win_path(&g.install_dir);
                if !dir.is_empty() && std::path::Path::new(&dir).is_dir() {
                    m.game_dir = dir.clone();
                    game_dir = dir;
                    if m.appid.as_deref().unwrap_or("").trim().is_empty() && g.platform == "Steam" {
                        let id = sync::sanitize_appid(&g.id);
                        if !id.is_empty() {
                            m.appid = Some(id);
                        }
                    }
                    m.error = None;
                }
            }
        }
        let name_hint = m.name.trim().to_string();
        let appid_hint = m.appid.clone().unwrap_or_default();
        let dir_ok = !game_dir.is_empty() && std::path::Path::new(&game_dir).is_dir();
        if name_hint.is_empty() && !dir_ok {
            m.error = Some("请先填写游戏名称，或点「选择」指定游戏安装文件夹".into());
            m.ai_note.clear();
            ctx.request_repaint();
            return;
        }
        let game_dir_persist = m.game_dir.clone();
        self.persist_edit_game_dir(&game_dir_persist, ctx);
        let Some(m) = self.save_game_modal.as_mut() else { return };
        let gen = m.gen;
        m.ai_busy = true;
        m.error = None;
        m.ai_note = "AI 正在联网搜索高可信存档位置（PCGamingWiki / Steam 社区 / 攻略站交叉印证）…".into();
        m.delete_armed = false;
        self.spawn_save_job(ctx, move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::ai::ai_web_search_save(
                    &cfg,
                    &name_hint,
                    &appid_hint,
                    if dir_ok { &game_dir } else { "" },
                )
            }))
            .unwrap_or_else(|_| Err("AI 联网搜索异常中断，请重试或手动填写".to_string()));
            SaveBgMsg::Ai { gen, result }
        });
        ctx.request_repaint();
    }

    fn launch_cover_job(&mut self, ctx: &Context, mode: CoverJobMode) {
        let name = match self.save_game_modal.as_ref() {
            Some(m) => m.name.trim().to_string(),
            None => return,
        };
        if name.is_empty() && !matches!(mode, CoverJobMode::Local(_)) {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请先输入游戏名称".into());
            }
            return;
        }
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.cover_busy {
            return;
        }
        m.cover_busy = true;
        m.error = None;
        m.cover_note = match &mode {
            CoverJobMode::Scrape => "正在刮削封面（SteamGridDB / Steam）…".into(),
            CoverJobMode::AppId(_) | CoverJobMode::Url(_) => "正在下载封面…".into(),
            CoverJobMode::Local(_) => "正在处理图片…".into(),
        };
        let gen = m.gen;
        let appid = m.appid.clone();
        self.spawn_save_job(ctx, move || {
            let result = match mode {
                CoverJobMode::Scrape => cover::scrape_cover(&name, appid.as_deref(), None),
                CoverJobMode::AppId(id) => cover::fetch_cover_by_appid(&id),
                CoverJobMode::Url(url) => cover::fetch_cover_by_url(&url),
                CoverJobMode::Local(path) => cover::save_cover_from_file(&path),
            };
            SaveBgMsg::Cover { gen, result }
        });
    }

    fn launch_search_job(&mut self, ctx: &Context) {
        let name = match self.save_game_modal.as_ref() {
            Some(m) => m.name.trim().to_string(),
            None => return,
        };
        if name.is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请先输入游戏名称".into());
            }
            return;
        }
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.search_busy {
            return;
        }
        m.search_busy = true;
        m.error = None;
        m.cover_note = "正在搜索封面（SteamGridDB / Steam）…".into();
        m.results_open = false;
        m.results.clear();
        self.save_preview_tex.clear();
        let gen = m.gen;
        self.spawn_save_job(ctx, move || {
            let result = cover::search_covers(&name);
            SaveBgMsg::Search { gen, result }
        });
    }

    fn apply_library_scan_result(
        &mut self,
        gen: u64,
        token: u64,
        result: Result<Vec<LibraryScanItem>, String>,
    ) {
        let ok = self
            .save_game_modal
            .as_ref()
            .map(|m| {
                m.gen == gen
                    && m.library
                        .as_ref()
                        .map(|l| l.token == token && l.busy)
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        if !ok {
            return;
        }
        match result {
            Ok(items) => {
                let entries = self
                    .save_store
                    .lock()
                    .map(|s| s.entries.clone())
                    .unwrap_or_default();
                let total = items.len();
                let mut cands: Vec<LibraryCandidate> = Vec::with_capacity(total);
                for it in items {
                    let already = entries.iter().any(|e| {
                        sync::same_game(&e.appid, &e.name, &it.appid, &it.name)
                            || (!it.save_path.trim().is_empty()
                                && sync::normalize_win_path(&e.path).eq_ignore_ascii_case(
                                    &sync::normalize_win_path(&it.save_path),
                                ))
                    });
                    let has_path = !it.save_path.trim().is_empty();
                    cands.push(LibraryCandidate {
                        dir: it.dir,
                        name: it.name,
                        platform: it.platform,
                        appid: it.appid,
                        save_path: it.save_path,
                        path_exists: it.path_exists,
                        community_used: it.community_used,
                        already_added: already,
                        checked: !already && has_path,
                    });
                }
                if let Some(lib_state) = self
                    .save_game_modal
                    .as_mut()
                    .and_then(|m| m.library.as_mut())
                {
                    lib_state.busy = false;
                    lib_state.items = cands;
                    lib_state.scroll = 0.0;
                    lib_state.error = None;
                    lib_state.note = if total == 0 {
                        "未发现游戏，可点击「添加文件夹」或「添加游戏文件」再扫描".into()
                    } else {
                        format!("共发现 {} 个游戏，勾选后批量导入存档同步列表", total)
                    };
                }
            }
            Err(e) => {
                if let Some(lib_state) = self
                    .save_game_modal
                    .as_mut()
                    .and_then(|m| m.library.as_mut())
                {
                    lib_state.busy = false;
                    lib_state.error = Some(e);
                    lib_state.note = "扫描失败，可重试或手动添加游戏".into();
                }
            }
        }
    }

    pub(super) fn poll_save_bg(&mut self, ctx: &Context) {
        let mut stale_cover: Option<String> = None;
        let mut clear_cover_tex: Vec<String> = Vec::new();
        let mut new_previews: Option<Vec<(u64, usize, String, String)>> = None;
        let mut ready_previews: Vec<(u64, usize, (usize, usize, Vec<u8>))> = Vec::new();
        while let Ok(msg) = self.save_bg_rx.try_recv() {
            if self.save_game_modal.is_none() {
                // 弹窗已关闭：迟到的封面结果直接清理，避免遗留孤立封面文件
                if let SaveBgMsg::Cover {
                    result: Ok(path), ..
                } = msg
                {
                    let referenced = self
                        .save_store
                        .lock()
                        .map(|s| s.entries.iter().any(|e| e.cover == path))
                        .unwrap_or(true);
                    if !referenced && cover::is_valid_cover_path(&path) {
                        let _ = fs::remove_file(&path);
                    }
                }
                continue;
            }
            let msg = match msg {
                SaveBgMsg::Library { gen, token, result } => {
                    self.apply_library_scan_result(gen, token, result);
                    ctx.request_repaint();
                    continue;
                }
                other => other,
            };
            let Some(m) = self.save_game_modal.as_mut() else {
                continue;
            };
            match msg {
                SaveBgMsg::Library { .. } => {}
                SaveBgMsg::Cover { gen, result } => {
                    if gen != m.gen || !m.cover_busy {
                        // 迟到 / 已作废的封面结果：若未被当前弹窗或列表引用则清理，避免残留文件
                        if let Ok(path) = result {
                            let modal_uses = m.cover == path;
                            let list_uses = self
                                .save_store
                                .lock()
                                .map(|s| s.entries.iter().any(|e| e.cover == path))
                                .unwrap_or(true);
                            if !modal_uses && !list_uses && cover::is_valid_cover_path(&path) {
                                let _ = fs::remove_file(&path);
                            }
                        }
                        continue;
                    }
                    m.cover_busy = false;
                    match result {
                        Ok(path) => {
                            if !m.cover.trim().is_empty() && m.cover != path {
                                stale_cover = Some(m.cover.clone());
                            }
                            // 同一张封面重新刮削后缓存路径相同：必须清掉旧纹理缓存才会重新读取显示。
                            if !m.cover.trim().is_empty() {
                                clear_cover_tex.push(m.cover.clone());
                            }
                            clear_cover_tex.push(path.clone());
                            m.cover = path;
                            m.cover_note.clear();
                        }
                        Err(e) => {
                            m.cover_note = if m.cover.trim().is_empty() {
                                format!("{}，可搜索或上传封面", e)
                            } else {
                                format!("{}（保留原封面）", e)
                            };
                        }
                    }
                }
                SaveBgMsg::Search { gen, result } => {
                    if gen != m.gen || !m.search_busy {
                        continue;
                    }
                    m.search_busy = false;
                    match result {
                        Ok(items) if items.is_empty() => {
                            m.cover_note = "没有搜索到相关游戏，请换个关键词或上传封面".into();
                        }
                        Ok(items) => {
                            let chosen: Vec<cover::CoverItem> = items.into_iter().take(3).collect();
                            new_previews = Some(
                                chosen
                                    .iter()
                                    .enumerate()
                                    .map(|(j, it)| (gen, j, it.appid.clone(), it.image_url.clone()))
                                    .collect(),
                            );
                            m.results = chosen;
                            m.results_open = true;
                            m.cover_note.clear();
                        }
                        Err(e) => {
                            m.cover_note = e;
                        }
                    }
                }
                SaveBgMsg::Preview { gen, index, result } => {
                    if gen != m.gen || !m.results_open || index >= m.results.len() {
                        continue;
                    }
                    if let Ok(raw) = result {
                        ready_previews.push((gen, index, raw));
                    }
                }
                SaveBgMsg::Ai { gen, result } => {
                    if gen != m.gen || !m.ai_busy {
                        continue;
                    }
                    m.ai_busy = false;
                    match result {
                        Ok(r) => {
                            if !r.game_name.trim().is_empty() {
                                m.name = r.game_name.clone();
                            }
                            if !r.install_dir.trim().is_empty()
                                && (m.game_dir.trim().is_empty()
                                    || !std::path::Path::new(m.game_dir.trim()).exists())
                            {
                                m.game_dir = sync::normalize_win_path(&r.install_dir);
                                if m.appid.as_deref().unwrap_or("").trim().is_empty()
                                    && !r.appid.trim().is_empty()
                                {
                                    m.appid = Some(r.appid.clone());
                                }
                            }
                            if !r.path.trim().is_empty() {
                                m.path = r.path.clone();
                                m.path_note = if r.path_exists {
                                    if r.direct_db {
                                        "已由社区存档库匹配本机存档文件夹".into()
                                    } else {
                                        "已由 AI 自动配置存档文件夹".into()
                                    }
                                } else if r.direct_db {
                                    "社区存档库推荐位置（保存时自动创建文件夹）".into()
                                } else {
                                    "AI 推荐存档位置（保存时自动创建文件夹）".into()
                                };
                            } else {
                                m.path_note = if m.path.trim().is_empty() {
                                    "AI 未给出存档位置，请手动选择存档文件夹".into()
                                } else {
                                    "AI 未给出新的存档位置，已保留原路径".into()
                                };
                            }
                            m.error = None;
                            if !r.appid.trim().is_empty() {
                                m.appid = Some(r.appid.clone());
                            }
                            if !r.cover.trim().is_empty() {
                                if !m.cover.trim().is_empty() && m.cover != r.cover {
                                    stale_cover = Some(m.cover.clone());
                                }
                                if !m.cover.trim().is_empty() {
                                    clear_cover_tex.push(m.cover.clone());
                                }
                                clear_cover_tex.push(r.cover.clone());
                                m.cover = r.cover.clone();
                                m.cover_busy = false;
                                m.cover_note.clear();
                            } else if m.cover_busy {
                                // 已有封面刮削任务在跑：AI 没拿到封面时仍允许旧任务完成
                            } else if m.cover.trim().is_empty() {
                                m.cover_note = "未找到封面，可搜索或上传封面".into();
                            }
                            // 使用 AI 名称作为封面刮削的完成标记，避免 800ms 后重复刮削
                            m.auto_done_for = title_key(&m.name);
                            m.name_edit_at = None;
                            let has_cover = !r.cover.trim().is_empty();
                            let mut note = if r.direct_db {
                                let mut n = format!("已从社区存档库（Ludusavi）直接匹配「{}」", m.name);
                                if r.path.trim().is_empty() {
                                    n.push_str("；未得到可用存档路径，请手动选择存档文件夹");
                                } else if r.path_exists {
                                    n.push_str("：本机已存在该存档文件夹");
                                } else {
                                    n.push_str("：已填入推荐存档位置（保存时自动创建）");
                                }
                                if !has_cover && m.cover.trim().is_empty() {
                                    n.push_str("；封面待自动刮削");
                                }
                                n
                            } else {
                            let mut n = match (has_cover, r.path.trim().is_empty(), r.path_exists) {
                                (true, true, _) => {
                                    format!("AI 已识别「{}」并填好名称与封面；存档位置请手动选择", m.name)
                                }
                                (true, false, true) => {
                                    format!("AI 已识别「{}」并填好名称、封面与存档位置", m.name)
                                }
                                (true, false, false) => {
                                    format!("AI 已识别「{}」并填好名称、封面与推荐存档位置", m.name)
                                }
                                (false, true, _) => {
                                    format!("AI 已识别「{}」并填好名称；封面未找到，存档位置请手动选择", m.name)
                                }
                                (false, false, true) => {
                                    format!("AI 已识别「{}」并填好名称与存档位置；封面未找到，可点搜索封面或上传", m.name)
                                }
                                (false, false, false) => {
                                    format!("AI 已识别「{}」并填好名称与推荐存档位置；封面未找到，可点搜索封面或上传", m.name)
                                }
                            };
                            if r.search_used && !r.sources.is_empty() {
                                n.push_str(&format!(
                                    "（AI 联网搜索 {}）",
                                    summarize_web_sources(&r.sources)
                                ));
                            } else if !r.search_used && !r.community_used {
                                n.push_str("（未获取到网页搜索）");
                            } else if r.community_used {
                                n.push_str("（已匹配社区存档库）");
                            }
                            n
                            };
                            m.ai_note = note;
                            m.delete_armed = false;
                            // 社区库直接命中时不下载封面：若当前没有封面，触发原有 800ms 自动刮削逻辑补封面
                            if r.cover.trim().is_empty() && m.cover.trim().is_empty() {
                                m.auto_done_for.clear();
                                m.name_edit_at = Some(Instant::now());
                            }
                        }
                        Err(e) => {
                            m.ai_note.clear();
                            m.error = Some(e);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
        for p in clear_cover_tex {
            self.save_cover_tex.remove(&p);
        }
        if let Some(jobs) = new_previews {
            self.save_preview_tex = (0..jobs.len()).map(|_| None).collect();
            for (gen, index, appid, url) in jobs {
                self.spawn_save_job(ctx, move || {
                    let result = if !appid.trim().is_empty() {
                        cover::fetch_preview_by_appid(&appid)
                    } else {
                        cover::fetch_preview_by_url(&url)
                    };
                    SaveBgMsg::Preview { gen, index, result }
                });
            }
        }
        for (gen, index, (w, h, rgba)) in ready_previews {
            let still_valid = self
                .save_game_modal
                .as_ref()
                .map(|m| m.gen == gen && m.results_open && index < m.results.len())
                .unwrap_or(false);
            if !still_valid || w == 0 || h == 0 || rgba.len() != w * h * 4 {
                continue;
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            let tex = ctx.load_texture(
                format!("save_preview:{gen}:{index}"),
                img,
                egui::TextureOptions::LINEAR,
            );
            if self.save_preview_tex.len() <= index {
                self.save_preview_tex.resize(index + 1, None);
            }
            self.save_preview_tex[index] = Some(tex);
            ctx.request_repaint();
        }
        if let Some(old) = stale_cover {
            let modal_uses = self
                .save_game_modal
                .as_ref()
                .map(|m| m.cover == old)
                .unwrap_or(false);
            if !modal_uses {
                let entries = self
                    .save_store
                    .lock()
                    .map(|s| s.entries.clone())
                    .unwrap_or_default();
                self.remove_cover_files(&old, &entries);
            }
        }
    }

    // ============================================================ 存档页后台任务

    fn spawn_save_auto_job<F>(&self, ctx: &Context, name: &str, f: F)
    where
        F: FnOnce() -> SaveAutoMsg + Send + 'static,
    {
        let tx = self.save_auto_tx.clone();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let msg = f();
                let _ = tx.send(msg);
                ctx.request_repaint();
            });
    }

    pub(super) fn refresh_save_page(&mut self, ctx: &Context) {
        // 重新尝试之前刮削失败的封面（不重复已成功的条目）
        self.save_cover_failed.clear();
        self.toast("正在补齐缺失封面…", false);
        ctx.request_repaint();
    }

    fn ensure_save_covers(&mut self, ctx: &Context, entries: &[SaveEntry]) {
        const MAX_INFLIGHT: usize = 2;
        for e in entries {
            let has_valid_cover = !e.cover.trim().is_empty() && cover::is_valid_cover_path(&e.cover);
            if has_valid_cover || e.name.trim().is_empty() {
                continue;
            }
            let key = cover_key(&e.appid, &e.name);
            if self.save_cover_failed.contains(&key) || self.save_cover_inflight.contains(&key) {
                continue;
            }
            if self.save_cover_inflight.len() >= MAX_INFLIGHT {
                break;
            }
            self.save_cover_inflight.insert(key);
            let appid = e.appid.clone();
            let name = e.name.clone();
            self.spawn_save_auto_job(ctx, "gt-save-cover", move || {
                let result = if !appid.trim().is_empty() {
                    match cover::fetch_cover_by_appid(&appid) {
                        Ok(p) => Ok(p),
                        Err(_) => cover::scrape_cover(&name, Some(&appid), None),
                    }
                } else {
                    cover::scrape_cover(&name, None, None)
                };
                SaveAutoMsg::Cover {
                    appid,
                    name,
                    result,
                }
            });
        }
    }

    /// 进入游戏库时后台预取社区存档数据库（Ludusavi Manifest，约 18MB），之后点击识别无需等待下载。
    fn ensure_save_db_prefetch(&mut self, ctx: &Context) {
        if self.save_db_prefetch {
            return;
        }
        self.save_db_prefetch = true;
        let ctx2 = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-save-db".into())
            .spawn(move || {
                crate::ai::prefetch_save_database();
                ctx2.request_repaint();
            });
    }

    /// 旧版本条目（v0.34 及以前）没有保存安装目录 / 平台；进入游戏库时后台扫描本机已安装游戏库并回填，
    /// 按 AppID / 游戏名匹配，写回 saves.json。只补齐缺失信息，不覆盖已有的有效路径。
    fn ensure_save_metadata(&mut self, ctx: &Context, entries: &[SaveEntry]) {
        if self.save_meta_backfill || self.save_meta_backfill_tried || entries.is_empty() {
            return;
        }
        self.save_meta_backfill_tried = true;
        let need = entries.iter().any(|e| {
            e.install_dir.trim().is_empty()
                || !std::path::Path::new(&e.install_dir).exists()
                || e.platform.trim().is_empty()
        });
        if !need {
            return;
        }
        self.save_meta_backfill = true;
        let store = self.save_store.clone();
        let tx = self.save_auto_tx.clone();
        let ctx2 = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-save-meta".into())
            .spawn(move || {
                let lib = crate::gamelib::scan_library();
                let mut changed = false;
                if let Ok(mut st) = store.lock() {
                    for e in st.entries.iter_mut() {
                        if let Some(g) = find_library_match(&lib.games, &e.name, &e.appid) {
                            if apply_install_from_game(e, g) {
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        st.save();
                    }
                }
                let _ = tx.send(SaveAutoMsg::MetaDone { changed });
                ctx2.request_repaint();
            });
    }

    /// 云同步成功后记录该游戏的最近同步时间与类型（仅本地展示元数据，不改动云同步协议）。
    fn mark_save_synced(&mut self, idx: usize, name: &str, kind: &str) {
        let ts = now_unix_ms();
        let mut updated = false;
        if let Ok(mut st) = self.save_store.lock() {
            let pos = if st
                .entries
                .get(idx)
                .map(|e| sync::same_game(&e.appid, &e.name, "", name) || norm_name(&e.name) == norm_name(name))
                .unwrap_or(false)
            {
                Some(idx)
            } else {
                st.entries
                    .iter()
                    .position(|e| e.name == name || norm_name(&e.name) == norm_name(name))
            };
            if let Some(i) = pos {
                st.entries[i].last_sync_at = ts;
                st.entries[i].last_sync_kind = kind.to_string();
                st.save();
                updated = true;
            }
        }
        if updated {
            // 详情页的本地存档统计（文件数量 / 大小）可能已变化，下一帧重新统计
            self.save_ui.detail_info_key.clear();
        }
    }

    pub(super) fn poll_save_auto(&mut self, ctx: &Context) {
        while let Ok(msg) = self.save_auto_rx.try_recv() {
            match msg {
                SaveAutoMsg::MetaDone { changed } => {
                    self.save_meta_backfill = false;
                    if changed {
                        self.save_ui.detail_info_key.clear();
                    }
                    ctx.request_repaint();
                }
                SaveAutoMsg::Cover {
                    appid,
                    name,
                    result,
                } => {
                    let key = cover_key(&appid, &name);
                    self.save_cover_inflight.remove(&key);
                    match result {
                        Err(_) => {
                            if self.save_cover_failed.len() < 512 {
                                self.save_cover_failed.insert(key);
                            }
                        }
                        Ok(path) => {
                            let mut applied = false;
                            if let Ok(mut st) = self.save_store.lock() {
                                let found = st.entries.iter().position(|e| {
                                    (e.cover.trim().is_empty() || !cover::is_valid_cover_path(&e.cover))
                                        && sync::same_game(&e.appid, &e.name, &appid, &name)
                                });
                                if let Some(i) = found {
                                    let old_cover = st.entries[i].cover.clone();
                                    st.entries[i].cover = path.clone();
                                    self.save_cover_tex.remove(&path);
                                    if !old_cover.trim().is_empty() {
                                        self.save_cover_tex.remove(&old_cover);
                                    }
                                    if st.entries[i].appid.trim().is_empty()
                                        && !appid.trim().is_empty()
                                    {
                                        st.entries[i].appid = appid.clone();
                                    }
                                    st.save();
                                    applied = true;
                                }
                            }
                            if !applied && cover::is_valid_cover_path(&path) {
                                let _ = fs::remove_file(&path);
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                SaveAutoMsg::CloudProgress { idx, progress } => {
                    if self.save_cloud_busy
                        && (self.save_cloud_active.is_none() || self.save_cloud_active == Some(idx))
                    {
                        self.save_cloud_stage = progress.stage;
                        self.save_cloud_fraction = (progress.percent / 100.0).clamp(0.0, 1.0);
                        self.save_cloud_detail = progress.detail;
                        ctx.request_repaint();
                    }
                }
                SaveAutoMsg::Cloud { idx, name, result, auth } => {
                    self.save_cloud_busy = false;
                    self.save_cloud_active = None;
                    self.save_cloud_stage.clear();
                    self.save_cloud_fraction = 0.0;
                    self.save_cloud_detail.clear();
                    // 云同步过程中可能自动刷新过令牌：结果无论成败都写回最新凭据
                    let before = crate::cloud::CloudAuth::from_settings(&self.settings);
                    if auth != before {
                        auth.apply_to_settings(&mut self.settings);
                        self.settings.save();
                        self.settings_dirty = false;
                    }
                    match result {
                        Ok(crate::cloud::SingleSyncResult::Uploaded) => {
                            self.mark_save_synced(idx, &name, "上传");
                            self.toast(format!("已上传云端存档：{}", name), false);
                        }
                        Ok(crate::cloud::SingleSyncResult::Downloaded) => {
                            self.mark_save_synced(idx, &name, "拉取");
                            self.toast(format!("已拉取云端存档：{}", name), false);
                        }
                        Ok(crate::cloud::SingleSyncResult::Same) => {
                            self.mark_save_synced(idx, &name, "校验");
                            self.toast(format!("云存档已是最新：{}", name), false);
                        }
                        Ok(crate::cloud::SingleSyncResult::NeedConfirm(compare)) => {
                            self.save_cloud_choice = Some(SaveCloudChoiceModal {
                                idx,
                                name,
                                compare,
                            });
                            self.nav.reset_base();
                            self.nav.focus(ids::SAVE_CLOUD_PULL);
                        }
                        Err(e) => {
                            self.toast(format!("{}：{}", name, e), true);
                        }
                    }
                    ctx.request_repaint();
                }
                SaveAutoMsg::CloudPreview { idx, name, result, auth } => {
                    self.save_cloud_busy = false;
                    self.save_cloud_active = None;
                    self.save_cloud_stage.clear();
                    self.save_cloud_fraction = 0.0;
                    self.save_cloud_detail.clear();
                    let before = crate::cloud::CloudAuth::from_settings(&self.settings);
                    if auth != before {
                        auth.apply_to_settings(&mut self.settings);
                        self.settings.save();
                        self.settings_dirty = false;
                    }
                    match result {
                        Ok(Some(mut compare)) => {
                            if compare.local_empty {
                                // 本机没有存档：直接拉取，不存在覆盖风险
                                self.start_direction_sync(
                                    ctx,
                                    idx,
                                    name,
                                    crate::cloud::SyncDirection::Pull,
                                );
                            } else {
                                compare.local_empty = false;
                                self.save_cloud_choice = Some(SaveCloudChoiceModal {
                                    idx,
                                    name,
                                    compare,
                                });
                                self.nav.reset_base();
                                self.nav.focus(ids::SAVE_CLOUD_PULL);
                            }
                        }
                        Ok(None) => {
                            self.toast(format!("{}：云端暂无存档，可先点「上传存档」", name), false);
                        }
                        Err(e) => {
                            self.toast(format!("{}：{}", name, e), true);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
    }

    // ============================================================ 阿里云盘扫码登录

    pub(super) fn poll_cloud_login(&mut self, ctx: &Context) {
        let mut finished: Option<(Result<crate::cloud::CloudAuth, String>, u64)> = None;
        while let Ok(msg) = self.cloud_login_rx.try_recv() {
            let gen = msg.gen();
            let Some(modal) = self.cloud_login.as_mut() else {
                continue;
            };
            if gen != modal.gen {
                continue;
            }
            match msg {
                CloudLoginMsg::Qr { result, .. } => match result {
                    Ok(info) => {
                        let img = egui::ColorImage::from_rgba_unmultiplied(
                            [info.image_w.max(1), info.image_h.max(1)],
                            &info.image_rgba,
                        );
                        let tex = ctx.load_texture(
                            format!("cloud_login_qr_{}", modal.gen),
                            img,
                            egui::TextureOptions::LINEAR,
                        );
                        modal.busy = false;
                        modal.scanned = false;
                        modal.step = 1;
                        modal.error = None;
                        modal.qr_tex = Some(tex);
                        modal.status = "等待扫码…".into();
                    }
                    Err(e) => {
                        modal.busy = false;
                        modal.scanned = false;
                        modal.step = 0;
                        modal.qr_tex = None;
                        modal.error = Some(e);
                        modal.status = "获取二维码失败".into();
                    }
                },
                CloudLoginMsg::Status { text, .. } => {
                    if text.contains("换取") || text.contains("读取") {
                        modal.step = 3;
                    }
                    modal.status = text;
                }
                CloudLoginMsg::Scanned { .. } => {
                    modal.scanned = true;
                    modal.step = 2;
                    modal.error = None;
                    modal.status = "已扫码，请在手机上确认登录".into();
                }
                CloudLoginMsg::Done { result, .. } => {
                    finished = Some((result, gen));
                    break;
                }
            }
        }
        let Some((result, gen)) = finished else {
            return;
        };
        if self.cloud_login.as_ref().map(|m| m.gen) != Some(gen) {
            return;
        }
        match result {
            Ok(auth) => {
                let pending = self.cloud_pending_sync;
                let pending_action = self.cloud_pending_action;
                auth.apply_to_settings(&mut self.settings);
                self.settings.save();
                self.settings_dirty = false;
                let name = if auth.user_name.is_empty() {
                    "阿里云盘".to_string()
                } else {
                    auth.user_name.clone()
                };
                self.cloud_login = None;
                self.cloud_pending_sync = None;
                self.cloud_pending_action = None;
                self.nav.reset_base();
                if let Some(idx) = pending {
                    self.save_selected = Some(idx);
                    if self.page == Page::SaveSync && self.save_ui.detail_key.is_some() {
                        self.nav.focus(ids::SAVE_ACTION_PUSH);
                    } else {
                        self.nav.focus(ids::save_card_id(idx));
                    }
                } else if self.page == Page::SaveSync {
                    self.nav.focus(ids::SAVE_CLOUD_ACCOUNT);
                } else {
                    self.nav.focus(ids::SET_CLOUD_LOGIN);
                }
                self.toast(format!("已登录阿里云盘：{}", name), false);
                if let Some(idx) = pending {
                    if self.page == Page::SaveSync {
                        match pending_action.unwrap_or(SaveCloudAction::Push) {
                            SaveCloudAction::Push => self.start_cloud_push(ctx, idx),
                            SaveCloudAction::Pull => self.start_cloud_pull_preview(ctx, idx),
                        }
                    }
                }
            }
            Err(e) => {
                if let Some(modal) = self.cloud_login.as_mut() {
                    modal.busy = false;
                    modal.qr_tex = None;
                    modal.scanned = false;
                    modal.error = Some(e);
                    modal.status = "登录失败".into();
                }
                self.nav.reset_base();
                self.nav.focus(ids::CLOUD_LOGIN_RETRY);
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn open_cloud_login(
        &mut self,
        ctx: &Context,
        pending_sync: Option<usize>,
        pending_action: Option<SaveCloudAction>,
    ) {
        self.native_input.blur();
        let gen = self.cloud_login_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.cloud_pending_sync = pending_sync;
        self.cloud_pending_action = pending_action;
        self.cloud_login = Some(CloudLoginModal {
            gen,
            qr_tex: None,
            status: "正在生成二维码…".into(),
            error: None,
            busy: true,
            scanned: false,
            step: 0,
            pending_sync: pending_sync.is_some(),
        });
        self.nav.reset_base();
        self.nav.focus(ids::CLOUD_LOGIN_RETRY);
        let active = self.cloud_login_gen.clone();
        let tx = self.cloud_login_tx.clone();
        let ctx2 = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-aliyun-login".into())
            .spawn(move || cloud_login_worker(gen, active, tx, ctx2));
        ctx.request_repaint();
    }

    pub(super) fn restart_cloud_login(&mut self, ctx: &Context) {
        let pending = self.cloud_pending_sync;
        let pending_action = self.cloud_pending_action;
        self.open_cloud_login(ctx, pending, pending_action);
    }

    pub(super) fn close_cloud_login(&mut self, ctx: &Context) {
        self.cloud_login_gen.fetch_add(1, Ordering::SeqCst);
        self.cloud_login = None;
        self.cloud_pending_sync = None;
        self.cloud_pending_action = None;
        self.nav.reset_base();
        if self.page == Page::SaveSync {
            if self
                .save_store
                .lock()
                .map(|s| s.entries.is_empty())
                .unwrap_or(false)
            {
                self.nav.focus(ids::SAVE_ADD);
            } else {
                self.nav.focus(ids::SAVE_CLOUD_ACCOUNT);
            }
        } else {
            self.nav.focus(ids::SET_CLOUD_LOGIN);
        }
        ctx.request_repaint();
    }

    // ============================================================ 游戏库扫描 / 批量导入

    pub(super) fn open_save_library_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        self.save_preview_tex.clear();
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: None,
            name: String::new(),
            path: String::new(),
            cover: String::new(),
            error: None,
            focus_pending: false,
            game_dir: String::new(),
            name_edit_at: None,
            auto_done_for: String::new(),
            ai_busy: false,
            ai_note: String::new(),
            cover_busy: false,
            search_busy: false,
            path_note: String::new(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: None,
            delete_armed: false,
            library: Some(SaveLibraryState {
                busy: false,
                token: 0,
                note: "正在扫描本机游戏库与自定义来源，并匹配社区存档位置…".into(),
                error: None,
                items: Vec::new(),
                scroll: 0.0,
            }),
        });
        self.nav.reset_base();
        self.nav.focus(ids::LIB_PICK_FOLDER);
        self.spawn_library_scan(ctx);
        ctx.request_repaint();
    }

    fn spawn_library_scan(&mut self, ctx: &Context) {
        let custom_paths = self.settings.save_library_paths.clone();
        let Some(m) = self.save_game_modal.as_mut() else {
            return;
        };
        let Some(lib) = m.library.as_mut() else {
            return;
        };
        lib.token = lib.token.wrapping_add(1);
        lib.busy = true;
        lib.error = None;
        lib.note = "正在扫描本机游戏库与自定义来源，并匹配社区存档位置…".into();
        let gen = m.gen;
        let token = lib.token;
        self.spawn_save_job(ctx, move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scan_library_items(&custom_paths)
            }))
            .unwrap_or_else(|_| Err("游戏库扫描异常中断，请重试".to_string()));
            SaveBgMsg::Library { gen, token, result }
        });
        ctx.request_repaint();
    }

    fn add_custom_library_source(&mut self, raw: String, ctx: &Context) {
        let norm = sync::normalize_win_path(&raw);
        if !crate::gamelib::custom_source_allowed(&norm) {
            if let Some(lib) = self
                .save_game_modal
                .as_mut()
                .and_then(|m| m.library.as_mut())
            {
                lib.error = Some("路径无效：请选择游戏文件夹或游戏文件（不要选磁盘根目录 / 系统目录）".into());
            }
            ctx.request_repaint();
            return;
        }
        let dup = self
            .settings
            .save_library_paths
            .iter()
            .any(|x| sync::normalize_win_path(x).eq_ignore_ascii_case(&norm));
        if !dup {
            if self.settings.save_library_paths.len() >= 24 {
                if let Some(lib) = self
                    .save_game_modal
                    .as_mut()
                    .and_then(|m| m.library.as_mut())
                {
                    lib.error = Some("自定义来源最多保存 24 个，请先清空后再添加".into());
                }
                ctx.request_repaint();
                return;
            }
            self.settings.save_library_paths.push(norm);
            self.settings.save();
        }
        self.spawn_library_scan(ctx);
    }

    fn open_library_manual(&mut self, idx: usize, ctx: &Context) {
        let cand = self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.library.as_ref())
            .and_then(|l| l.items.get(idx))
            .cloned();
        let Some(c) = cand else { return };
        self.native_input.blur();
        if let Some(m) = self.save_game_modal.as_mut() {
            m.library = None;
            m.editing = None;
            m.name = c.name.clone();
            m.game_dir = c.dir.clone();
            m.path = String::new();
            m.cover = String::new();
            m.error = None;
            m.ai_busy = false;
            m.ai_note = "已从游戏库带入安装目录，可点击「自动识别并配置」或手动选择存档文件夹".into();
            m.cover_busy = false;
            m.search_busy = false;
            m.path_note.clear();
            m.cover_note.clear();
            m.results.clear();
            m.results_open = false;
            m.appid = if c.appid.trim().is_empty() {
                None
            } else {
                Some(c.appid.clone())
            };
            m.delete_armed = false;
        }
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_AI);
        ctx.request_repaint();
    }

    fn import_library_selected(&mut self, ctx: &Context) {
        let chosen: Vec<LibraryCandidate> = self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.library.as_ref())
            .map(|l| {
                l.items
                    .iter()
                    .filter(|i| i.checked && !i.already_added && !i.save_path.trim().is_empty())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if chosen.is_empty() {
            if let Some(lib) = self
                .save_game_modal
                .as_mut()
                .and_then(|m| m.library.as_mut())
            {
                lib.note = "请先勾选要导入的游戏（带存档位置的条目）".into();
            }
            ctx.request_repaint();
            return;
        }
        let mut imported = 0usize;
        let mut skipped = 0usize;
        let mut last_err: Option<String> = None;
        if let Ok(mut st) = self.save_store.lock() {
            for c in &chosen {
                if st.entries.len() >= 256 {
                    skipped += 1;
                    last_err = Some("最多添加 256 个游戏".into());
                    break;
                }
                let name = sync::sanitize_save_name(&c.name);
                if name.is_empty() {
                    skipped += 1;
                    continue;
                }
                let appid = sync::sanitize_appid(&c.appid);
                if st
                    .entries
                    .iter()
                    .any(|e| sync::same_game(&e.appid, &e.name, &appid, &name))
                {
                    skipped += 1;
                    continue;
                }
                let path = match sync::ensure_save_folder(&c.save_path) {
                    Ok(p) => p,
                    Err(e) => {
                        skipped += 1;
                        last_err = Some(e);
                        continue;
                    }
                };
                if st
                    .entries
                    .iter()
                    .any(|e| sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&path))
                {
                    skipped += 1;
                    continue;
                }
                st.unignore_game(&name, &appid);
                st.entries.push(SaveEntry {
                    name,
                    path,
                    kind: SaveKind::Folder,
                    sync: true,
                    cover: String::new(),
                    appid,
                    platform: if c.platform.trim().is_empty() {
                        infer_platform(&sync::sanitize_appid(""), &c.dir)
                    } else {
                        c.platform.trim().to_string()
                    },
                    install_dir: sync::normalize_win_path(&c.dir),
                    added_at: now_unix_ms(),
                    last_sync_at: 0,
                    last_sync_kind: String::new(),
                });
                imported += 1;
            }
            if imported > 0 {
                st.save();
            }
        }
        let entries = self
            .save_store
            .lock()
            .map(|s| s.entries.clone())
            .unwrap_or_default();
        if let Some(lib) = self
            .save_game_modal
            .as_mut()
            .and_then(|m| m.library.as_mut())
        {
            for it in lib.items.iter_mut() {
                let added = entries.iter().any(|e| {
                    sync::same_game(&e.appid, &e.name, &it.appid, &it.name)
                        || (!it.save_path.trim().is_empty()
                            && sync::normalize_win_path(&e.path)
                                .eq_ignore_ascii_case(&sync::normalize_win_path(&it.save_path)))
                });
                if added {
                    it.already_added = true;
                    it.checked = false;
                }
            }
            lib.error = None;
            lib.note = if imported > 0 {
                format!(
                    "已导入 {} 个游戏{}；关闭弹窗后列表会自动补齐封面",
                    imported,
                    if skipped > 0 {
                        format!("（跳过 {} 个）", skipped)
                    } else {
                        String::new()
                    }
                )
            } else {
                last_err.unwrap_or_else(|| "所选游戏已存在或缺少存档位置".into())
            };
        }
        if imported > 0 {
            self.toast(format!("已导入 {} 个游戏存档", imported), false);
        }
        ctx.request_repaint();
    }

    fn handle_library_modal_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::LIB_CLOSE => {
                self.native_input.blur();
                self.close_save_game_modal(ctx);
            }
            ids::LIB_PICK_FOLDER => {
                self.native_input.blur();
                if let Some(p) = self.pick_folder_guarded() {
                    self.add_custom_library_source(p, ctx);
                }
                ctx.request_repaint();
            }
            ids::LIB_PICK_FILE => {
                self.native_input.blur();
                if let Some(p) = self.pick_file_guarded() {
                    self.add_custom_library_source(p, ctx);
                }
                ctx.request_repaint();
            }
            ids::LIB_RESCAN => {
                self.spawn_library_scan(ctx);
            }
            ids::LIB_CLEAR_CUSTOM => {
                self.settings.save_library_paths.clear();
                self.settings.save();
                self.spawn_library_scan(ctx);
            }
            ids::LIB_TOGGLE_ALL => {
                if let Some(lib) = self
                    .save_game_modal
                    .as_mut()
                    .and_then(|m| m.library.as_mut())
                {
                    let selectable: Vec<bool> = lib
                        .items
                        .iter()
                        .filter(|i| !i.already_added && !i.save_path.trim().is_empty())
                        .map(|i| i.checked)
                        .collect();
                    let all_checked = !selectable.is_empty() && selectable.iter().all(|x| *x);
                    for it in lib.items.iter_mut() {
                        if !it.already_added && !it.save_path.trim().is_empty() {
                            it.checked = !all_checked;
                        }
                    }
                }
                ctx.request_repaint();
            }
            ids::LIB_IMPORT => {
                self.native_input.blur();
                self.import_library_selected(ctx);
            }
            _ => {
                if let Some(idx) = ids::lib_item_idx(id) {
                    let info = self
                        .save_game_modal
                        .as_ref()
                        .and_then(|m| m.library.as_ref())
                        .and_then(|l| l.items.get(idx))
                        .map(|i| (i.already_added, i.save_path.trim().is_empty()));
                    if let Some((already, no_path)) = info {
                        if already {
                            // 已添加：不可再选
                        } else if no_path {
                            self.open_library_manual(idx, ctx);
                            return;
                        } else if let Some(it) = self
                            .save_game_modal
                            .as_mut()
                            .and_then(|m| m.library.as_mut())
                            .and_then(|l| l.items.get_mut(idx))
                        {
                            it.checked = !it.checked;
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
    }

    pub(super) fn open_add_game_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: None,
            name: String::new(),
            path: String::new(),
            cover: String::new(),
            error: None,
            focus_pending: false,
            game_dir: String::new(),
            name_edit_at: None,
            auto_done_for: String::new(),
            ai_busy: false,
            ai_note: String::new(),
            cover_busy: false,
            search_busy: false,
            path_note: String::new(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: None,
            delete_armed: false,
            library: None,
        });
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_AI);
        ctx.request_repaint();
    }

    pub(super) fn open_edit_game_modal(&mut self, idx: usize, ctx: &Context) {
        let entry = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).cloned());
        let Some(mut e) = entry else { return };
        self.native_input.blur();
        self.save_ui.detail_delete_armed = false;
        // 旧条目可能没有保存游戏目录 / 平台 / AppID：打开编辑时先按 AppID / 游戏名从本机游戏库补全并持久化
        let dir_missing = e.install_dir.trim().is_empty()
            || !std::path::Path::new(&e.install_dir).exists();
        if dir_missing || e.platform.trim().is_empty() {
            if let Some(g) = lookup_installed_game(&e.name, &e.appid) {
                if apply_install_from_game(&mut e, &g) {
                    let key = norm_name(&e.name);
                    let patch = (
                        e.install_dir.clone(),
                        e.platform.clone(),
                        e.appid.clone(),
                    );
                    if let Ok(mut st) = self.save_store.lock() {
                        if let Some(it) = st
                            .entries
                            .iter_mut()
                            .find(|it| norm_name(&it.name) == key)
                        {
                            it.install_dir = patch.0;
                            it.platform = patch.1;
                            it.appid = patch.2;
                            st.save();
                        }
                    }
                }
            }
        }
        // 存档路径为空 / 文件夹不存在 / 文件夹为空（可能是之前预测错的位置）：进入编辑页时自动重新识别一次
        let save_folder_empty = folder_summary(&e.path).1 == 0;
        // 过宽路径（例如通配符被截断成 ...\userdata / steamapps / common）也视为疑似错误，自动重新识别
        let pl = e.path.trim().trim_end_matches(['\\', '/']).to_lowercase();
        let path_broad = pl.ends_with("\\userdata")
            || pl.ends_with("\\steamapps")
            || pl.ends_with("\\common")
            || pl.ends_with("\\documents")
            || pl.ends_with("\\saved games")
            || pl.ends_with("\\appdata\\local")
            || pl.ends_with("\\appdata\\roaming")
            || pl.ends_with("\\appdata\\locallow")
            || pl.ends_with(":\\steam");
        let game_dir_ok = !e.install_dir.trim().is_empty()
            && std::path::Path::new(&e.install_dir).is_dir();
        let ai_ready = !self.settings.ai_base_url.trim().is_empty()
            && !self.settings.ai_model.trim().is_empty()
            && !self.settings.ai_api_key.trim().is_empty();
        let auto_reidentify = (save_folder_empty || path_broad) && game_dir_ok && ai_ready;
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: Some(e.name.clone()),
            name: e.name.clone(),
            path: e.path.clone(),
            cover: if cover::is_valid_cover_path(&e.cover) {
                e.cover.clone()
            } else {
                String::new()
            },
            error: None,
            focus_pending: false,
            game_dir: e.install_dir.clone(),
            name_edit_at: None,
            auto_done_for: title_key(&e.name),
            ai_busy: false,
            ai_note: if auto_reidentify {
                "存档位置为空或不存在，正在自动重新识别…".into()
            } else {
                String::new()
            },
            cover_busy: false,
            search_busy: false,
            path_note: String::new(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: if e.appid.trim().is_empty() {
                None
            } else {
                Some(e.appid.clone())
            },
            delete_armed: false,
            library: None,
        });
        self.nav.reset_base();
        if auto_reidentify {
            self.nav.focus(ids::SAVE_EDIT_AI);
            self.launch_ai_job(ctx);
        } else {
            self.nav.focus(ids::SAVE_EDIT_SAVE);
        }
        ctx.request_repaint();
    }

    /// 编辑已有游戏时，把游戏安装目录 / 平台立即写回 saves.json（即使稍后保存存档路径失败或直接取消，游戏目录也不会丢）。
    fn persist_edit_game_dir(&mut self, dir_text: &str, ctx: &Context) {
        let Some(editing) = self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.editing.clone())
        else {
            return;
        };
        let dir = sync::normalize_win_path(dir_text);
        let appid = self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.appid.clone())
            .unwrap_or_default();
        let plat_fallback = infer_platform(&appid, &dir);
        let mut changed = false;
        if let Ok(mut st) = self.save_store.lock() {
            if let Some(e) = st
                .entries
                .iter_mut()
                .find(|e| norm_name(&e.name) == norm_name(&editing))
            {
                if e.install_dir != dir {
                    e.install_dir = dir;
                    changed = true;
                }
                if !plat_fallback.is_empty()
                    && (e.platform.trim().is_empty() || plat_fallback == "Steam")
                    && e.platform != plat_fallback
                {
                    e.platform = plat_fallback;
                    changed = true;
                }
                if changed {
                    st.save();
                }
            }
        }
        if changed {
            self.save_ui.detail_info_key.clear();
            ctx.request_repaint();
        }
    }

    pub(super) fn close_save_game_modal(&mut self, ctx: &Context) {
        self.save_preview_tex.clear();
        self.native_input.blur();
        if let Some(m) = self.save_game_modal.take() {
            if !m.cover.trim().is_empty() {
                let entries = self
                    .save_store
                    .lock()
                    .map(|s| s.entries.clone())
                    .unwrap_or_default();
                self.remove_cover_files(&m.cover, &entries);
            }
        }
        self.nav.reset_base();
        if self.page == Page::SaveSync && self.save_ui.detail_key.is_some() {
            self.nav.focus(ids::SAVE_DETAIL_EDIT);
        } else {
            self.nav.focus(ids::SAVE_ADD);
        }
        ctx.request_repaint();
    }

    fn remove_cover_files(&mut self, cover_path: &str, remaining: &[SaveEntry]) {
        if cover_path.trim().is_empty() {
            return;
        }
        if remaining.iter().any(|e| e.cover == cover_path) {
            return;
        }
        self.save_cover_tex.remove(cover_path);
        if cover::is_valid_cover_path(cover_path) {
            let _ = fs::remove_file(cover_path);
        }
    }

    pub(super) fn confirm_save_game_modal(&mut self, ctx: &Context) {
        if self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.library.as_ref())
            .is_some()
        {
            self.import_library_selected(ctx);
            return;
        }
        let Some(m) = self.save_game_modal.as_ref() else { return };
        let name = sync::sanitize_save_name(&m.name);
        if name.is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请输入游戏名称".into());
            }
            ctx.request_repaint();
            return;
        }
        if m.path.trim().is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请选择或输入本机存档文件夹".into());
            }
            ctx.request_repaint();
            return;
        }
        // AI 推荐的存档位置可能还没被游戏创建：保存时自动建文件夹（也兼容手动输入的新目录）
        let path = match sync::ensure_save_folder(&m.path) {
            Ok(p) => p,
            Err(e) => {
                // 编辑已有游戏：即使存档文件夹路径无效导致保存失败，也先把游戏安装目录写回，避免连游戏目录一起丢
                let editing_name = m.editing.clone();
                let dir_now = m.game_dir.clone();
                if editing_name.is_some() {
                    self.persist_edit_game_dir(&dir_now, ctx);
                }
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.error = Some(if editing_name.is_some() {
                        format!("存档文件夹无效（{e}）；游戏目录已单独保存")
                    } else {
                        e
                    });
                }
                ctx.request_repaint();
                return;
            }
        };
        let editing = m.editing.clone();
        let cover = m.cover.trim().to_string();
        let new_appid = sync::sanitize_appid(m.appid.as_deref().unwrap_or(""));
        let install_dir = sync::normalize_win_path(&m.game_dir);
        // 游戏目录无论当前是否存在都原样保存（游戏可能暂时未安装 / 移动盘未插入），不再静默丢弃
        let fallback_platform = infer_platform(&new_appid, &install_dir);
        let save_res: Result<(String, Vec<SaveEntry>), String> = (|| {
            let mut st = self.save_store.lock().map_err(|_| "存档数据忙".to_string())?;
            let edit_key = editing.as_deref().map(norm_name);
            for e in st.entries.iter() {
                let is_self = edit_key
                    .as_deref()
                    .map(|k| norm_name(&e.name) == k)
                    .unwrap_or(false);
                if is_self {
                    continue;
                }
                if sync::same_game(&e.appid, &e.name, &new_appid, &name) {
                    return Err("已存在同名游戏".to_string());
                }
                if sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&path) {
                    return Err("这个存档文件夹已经添加过了".to_string());
                }
            }
            let old_cover;
            if let Some(orig) = editing.as_deref() {
                if let Some(e) = st
                    .entries
                    .iter_mut()
                    .find(|e| norm_name(&e.name) == norm_name(orig))
                {
                    old_cover = e.cover.clone();
                    e.name = name.clone();
                    e.path = path.clone();
                    e.kind = SaveKind::Folder;
                    e.cover = cover.clone();
                    e.appid = new_appid.clone();
                    e.install_dir = install_dir.clone();
                    if !fallback_platform.is_empty() && (e.platform.trim().is_empty() || fallback_platform == "Steam") {
                        e.platform = fallback_platform.clone();
                    }
                    if e.added_at == 0 {
                        e.added_at = now_unix_ms();
                    }
                } else {
                    old_cover = String::new();
                    st.entries.push(SaveEntry {
                        name: name.clone(),
                        path: path.clone(),
                        kind: SaveKind::Folder,
                        sync: true,
                        cover: cover.clone(),
                        appid: new_appid.clone(),
                        platform: fallback_platform.clone(),
                        install_dir: install_dir.clone(),
                        added_at: now_unix_ms(),
                        last_sync_at: 0,
                        last_sync_kind: String::new(),
                    });
                }
            } else {
                old_cover = String::new();
                st.entries.push(SaveEntry {
                    name: name.clone(),
                    path: path.clone(),
                    kind: SaveKind::Folder,
                    sync: true,
                    cover: cover.clone(),
                    appid: new_appid.clone(),
                    platform: fallback_platform.clone(),
                    install_dir: install_dir.clone(),
                    added_at: now_unix_ms(),
                    last_sync_at: 0,
                    last_sync_kind: String::new(),
                });
            }
            st.unignore_game(&name, &new_appid);
            st.save();
            let rest = st.entries.clone();
            Ok((old_cover, rest))
        })();
        match save_res {
            Ok((old_cover, rest)) => {
                if !old_cover.is_empty() && old_cover != cover {
                    self.remove_cover_files(&old_cover, &rest);
                }
                // 如果是从详情页进入编辑并改名：详情页跟随到新名称，并刷新本地统计
                if self.save_ui.detail_key.is_some() {
                    let new_key = norm_name(&name);
                    if let Some(key) = self.save_ui.detail_key.as_mut() {
                        *key = new_key;
                    }
                    self.save_ui.detail_delete_armed = false;
                    self.save_ui.detail_info_key.clear();
                    if let Some(i) = rest.iter().position(|e| norm_name(&e.name) == norm_name(&name)) {
                        self.save_selected = Some(i);
                    }
                }
                self.close_save_game_modal(ctx);
                let msg = if install_dir.trim().is_empty() {
                    "存档已保存".to_string()
                } else {
                    "存档已保存，游戏目录已记录".to_string()
                };
                self.toast(msg, false);
            }
            Err(e) => {
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.error = Some(e);
                }
            }
        }
        ctx.request_repaint();
    }

    // ============================================================ 列表操作

    fn delete_save_entry(&mut self, idx: usize, ctx: &Context) {
        let mut removed: Option<(String, String, Vec<SaveEntry>)> = None;
        if let Ok(mut st) = self.save_store.lock() {
            if idx < st.entries.len() {
                let e = st.entries.remove(idx);
                st.ignore_game(&e.name, &e.appid);
                st.save();
                removed = Some((e.name, e.cover, st.entries.clone()));
            }
        }
        if let Some((name, cover_path, rest)) = removed {
            match self.save_selected {
                Some(s) if s == idx => self.save_selected = None,
                Some(s) if s > idx => self.save_selected = Some(s - 1),
                _ => {}
            }
            self.save_ui.detail_key = None;
            self.save_ui.detail_delete_armed = false;
            self.save_ui.detail_scroll = 0.0;
            self.save_ui.detail_info_key.clear();
            self.remove_cover_files(&cover_path, &rest);
            self.toast(format!("已删除：{}", name), false);
            self.nav.reset_base();
            if rest.is_empty() {
                self.nav.focus(ids::SAVE_EMPTY_SCAN);
            } else {
                self.nav.focus(ids::save_card_id(idx.min(rest.len() - 1)));
            }
        }
        ctx.request_repaint();
    }

    // ============================================================ 弹窗动作

    pub(super) fn handle_save_modal_action(&mut self, id: u64, ctx: &Context) {
        if self
            .save_game_modal
            .as_ref()
            .and_then(|m| m.library.as_ref())
            .is_some()
        {
            self.handle_library_modal_action(id, ctx);
            return;
        }
        if id != ids::SAVE_EDIT_DELETE {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.delete_armed = false;
            }
        }
        match id {
            ids::SAVE_EDIT_CANCEL => {
                self.native_input.blur();
                self.close_save_game_modal(ctx);
            }
            ids::SAVE_EDIT_SAVE => {
                self.native_input.blur();
                self.confirm_save_game_modal(ctx);
            }
            ids::SAVE_EDIT_AI => {
                self.native_input.blur();
                self.launch_ai_job(ctx);
            }
            ids::SAVE_EDIT_AI_WEB => {
                self.native_input.blur();
                self.launch_ai_web_job(ctx);
            }
            ids::SAVE_EDIT_PICK_GAME_DIR => {
                self.native_input.blur();
                if let Some(p) = self.pick_folder_guarded() {
                    let norm = sync::normalize_win_path(&p);
                    if let Some(m) = self.save_game_modal.as_mut() {
                        m.game_dir = norm.clone();
                        m.error = None;
                        m.ai_note = if m.editing.is_some() {
                            "已更新游戏安装文件夹并保存，可点击「重新识别存档位置」".into()
                        } else {
                            "已选择游戏安装文件夹，可点击「自动识别并配置」".into()
                        };
                    }
                    self.persist_edit_game_dir(&norm, ctx);
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_PICK_FOLDER => {
                self.native_input.blur();
                if let Some(p) = self.pick_folder_guarded() {
                    let norm = sync::normalize_win_path(&p);
                    if let Some(m) = self.save_game_modal.as_mut() {
                        m.path = norm;
                        m.error = None;
                        m.path_note = "已手动选择存档文件夹".into();
                    }
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_COVER_SCRAPE => {
                self.native_input.blur();
                self.launch_cover_job(ctx, CoverJobMode::Scrape);
            }
            ids::SAVE_EDIT_COVER_SEARCH => {
                self.native_input.blur();
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.results_open = false;
                }
                self.launch_search_job(ctx);
            }
            ids::SAVE_EDIT_COVER_BACK => {
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.results_open = false;
                }
                self.nav.focus(ids::SAVE_EDIT_COVER_SEARCH);
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_COVER_UPLOAD => {
                self.native_input.blur();
                let path = self.pick_image_guarded();
                if let Some(p) = path {
                    self.launch_cover_job(ctx, CoverJobMode::Local(p));
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_DELETE => {
                let armed = self
                    .save_game_modal
                    .as_ref()
                    .map(|m| m.delete_armed && m.editing.is_some())
                    .unwrap_or(false);
                if !armed {
                    if let Some(m) = self.save_game_modal.as_mut() {
                        if m.editing.is_some() {
                            m.delete_armed = true;
                        }
                    }
                } else {
                    let orig = self
                        .save_game_modal
                        .as_ref()
                        .and_then(|m| m.editing.clone());
                    if let Some(orig) = orig {
                        let idx = self.save_store.lock().ok().and_then(|st| {
                            st.entries
                                .iter()
                                .position(|e| norm_name(&e.name) == norm_name(&orig))
                        });
                        if let Some(i) = idx {
                            self.delete_save_entry(i, ctx);
                        }
                        self.close_save_game_modal(ctx);
                    }
                }
                ctx.request_repaint();
            }
            _ => {
                if let Some(j) = ids::save_cover_result_idx(id) {
                    let chosen = self
                        .save_game_modal
                        .as_ref()
                        .and_then(|m| m.results.get(j).cloned());
                    if let Some(item) = chosen {
                        let mode = if !item.appid.trim().is_empty() {
                            if let Some(m) = self.save_game_modal.as_mut() {
                                m.appid = Some(item.appid.clone());
                            }
                            Some(CoverJobMode::AppId(item.appid.clone()))
                        } else if !item.image_url.trim().is_empty() {
                            Some(CoverJobMode::Url(item.image_url.clone()))
                        } else {
                            None
                        };
                        if let Some(m) = self.save_game_modal.as_mut() {
                            m.results_open = false;
                            m.results.clear();
                        }
                        self.save_preview_tex.clear();
                        self.nav.focus(ids::SAVE_EDIT_COVER_SEARCH);
                        if let Some(mode) = mode {
                            self.launch_cover_job(ctx, mode);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
    }

    // ============================================================ 存档页（游戏库）绘制

    pub fn page_save_sync(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();

        let entries = self
            .save_store
            .lock()
            .map(|s| s.entries.clone())
            .unwrap_or_default();
        // 列表内封面缺失时后台自动补齐（并发 2，失败不重试）
        // 添加/编辑弹窗打开时暂停自动刮削，避免和弹窗内的自动刮削 / AI 识别同时写同一张封面缓存。
        if self.save_game_modal.is_none() {
            self.ensure_save_covers(&ctx, &entries);
        }
        self.ensure_save_metadata(&ctx, &entries);
        self.ensure_save_db_prefetch(&ctx);
        // 详情页绑定到真实条目（按规范化名称键），条目被改名/删除时自动返回游戏库列表
        let detail_idx = self
            .save_ui
            .detail_key
            .as_ref()
            .and_then(|k| entries.iter().position(|e| norm_name(&e.name) == *k));
        if self.save_ui.detail_key.is_some() && detail_idx.is_none() {
            self.save_ui.detail_key = None;
            self.save_ui.detail_delete_armed = false;
            self.save_ui.detail_scroll = 0.0;
        }
        if let Some(i) = detail_idx {
            if self.save_selected != Some(i) {
                self.save_selected = Some(i);
            }
        } else if self.save_ui.detail_key.is_none() {
            self.save_selected = None;
        }

        let cover_texs: Vec<Option<egui::TextureId>> = entries
            .iter()
            .map(|e| self.save_cover_texture(&ctx, &e.cover))
            .collect();
        // 纹理缓存清理：删除 / 换封面后旧纹理不再常驻显存（弹窗打开时保留弹窗当前封面）
        if self.save_game_modal.is_none() && self.save_cover_tex.len() > entries.len() + 2 {
            let live: std::collections::HashSet<&str> =
                entries.iter().map(|e| e.cover.as_str()).collect();
            self.save_cover_tex.retain(|k, _| live.contains(k.as_str()));
        }

        let modal_open = self.save_game_modal.is_some()
            || self.cloud_login.is_some()
            || self.save_cloud_choice.is_some();
        let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        let logged_in = auth.is_logged_in();
        let cloud_user = auth.user_name.trim().to_string();
        let busy = self.save_cloud_busy;
        let active_idx = self.save_cloud_active;
        let cloud_stage = self.save_cloud_stage.clone();
        let cloud_fraction = self.save_cloud_fraction.clamp(0.0, 1.0);
        let cloud_detail = self.save_cloud_detail.clone();

        if let Some(idx) = detail_idx {
            self.draw_save_detail(
                ui,
                &ctx,
                &p,
                area,
                idx,
                &entries,
                &cover_texs,
                modal_open,
                logged_in,
                &cloud_user,
                busy,
                active_idx,
                &cloud_stage,
                cloud_fraction,
                &cloud_detail,
            );
        } else {
            self.draw_save_library_home(
                ui,
                &ctx,
                &p,
                area,
                &entries,
                &cover_texs,
                modal_open,
                logged_in,
                &cloud_user,
                busy,
                active_idx,
                &cloud_stage,
                cloud_fraction,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_save_library_home(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Painter,
        area: Rect,
        entries: &[SaveEntry],
        cover_texs: &[Option<egui::TextureId>],
        modal_open: bool,
        logged_in: bool,
        cloud_user: &str,
        busy: bool,
        active_idx: Option<usize>,
        cloud_stage: &str,
        cloud_fraction: f32,
    ) {
        let mut clicks: Vec<u64> = Vec::new();
        let blocked = modal_open || self.list_scroll.click_blocked(SCROLL_SAVES);
        let left = area.left();
        let right = area.right();
        let top = area.top();

        // ---------- 顶部标题行：游戏库 + 数量 + 云盘账号胶囊 + 扫描 / 添加 ----------
        let title_font = bold(16.0);
        p.text(
            Pos2::new(left + 2.0, top + 17.0),
            Align2::LEFT_CENTER,
            "游戏库",
            title_font.clone(),
            TEXT,
        );
        let title_w = p
            .layout_no_wrap("游戏库".to_string(), title_font, TEXT)
            .size()
            .x;
        let count_txt = format!("{} 款", entries.len());
        let count_w = p
            .layout_no_wrap(count_txt.clone(), prop(9.2), TEXT2)
            .size()
            .x
            + 16.0;
        let count_rect = Rect::from_min_size(
            Pos2::new(left + 2.0 + title_w + 8.0, top + 6.0),
            egui::vec2(count_w, 22.0),
        );
        p.rect_filled(count_rect, Rounding::same(11.0), CARD2);
        p.text(
            count_rect.center(),
            Align2::CENTER_CENTER,
            count_txt,
            prop(9.2),
            TEXT2,
        );

        let bar_h = 34.0f32;
        let gap = 6.0f32;
        let add_w = 70.0f32;
        let scan_w = 70.0f32;
        let refresh_w = 34.0f32;
        let cloud_w = 110.0f32;
        let add_rect = Rect::from_min_size(
            Pos2::new(right - add_w, top),
            egui::vec2(add_w, bar_h),
        );
        let scan_rect = Rect::from_min_size(
            Pos2::new(add_rect.left() - gap - scan_w, top),
            egui::vec2(scan_w, bar_h),
        );
        let refresh_rect = Rect::from_min_size(
            Pos2::new(scan_rect.left() - gap - refresh_w, top + 0.0),
            egui::vec2(refresh_w, bar_h),
        );
        let cloud_rect = Rect::from_min_size(
            Pos2::new(refresh_rect.left() - gap - cloud_w, top),
            egui::vec2(cloud_w, bar_h),
        );
        {
            let nav = &mut self.nav;
            if button(
                ui,
                p,
                nav,
                ids::SAVE_ADD,
                add_rect,
                !blocked,
                BtnKind::Primary,
                Some("plus"),
                "添加",
            ) {
                clicks.push(ids::SAVE_ADD);
            }
            if button(
                ui,
                p,
                nav,
                ids::SAVE_LIBRARY,
                scan_rect,
                !blocked,
                BtnKind::Soft,
                Some("library"),
                "扫描",
            ) {
                clicks.push(ids::SAVE_LIBRARY);
            }
            if icon_button(ui, p, nav, ids::SAVE_REFRESH, refresh_rect, "refresh", TEXT2, !blocked) {
                clicks.push(ids::SAVE_REFRESH);
            }
            let id = ids::SAVE_CLOUD_ACCOUNT;
            let resp = ui.interact(cloud_rect, Id::new(id), Sense::click());
            let focused = nav.register(id, cloud_rect);
            let clicked = resp.clicked() && !blocked;
            if clicked {
                nav.focus(id);
                clicks.push(id);
            }
            let hover_t = anim_bool(
                ui.ctx(),
                Id::new(("save_cloud_pill", id)),
                !blocked && resp.hovered(),
                0.10,
            );
            p.rect(
                cloud_rect,
                Rounding::same(RADIUS_CTRL),
                mix(CARD2, CARD_HOVER, hover_t),
                Stroke::new(1.0_f32, mix(BORDER, BORDER_LIGHT, hover_t)),
            );
            draw_icon(
                p,
                "cloud",
                Pos2::new(cloud_rect.left() + 17.0, cloud_rect.center().y),
                6.4,
                if logged_in { BLUE } else { TEXT3 },
                1.8,
            );
            p.circle_filled(
                Pos2::new(cloud_rect.right() - 12.0, cloud_rect.top() + 10.0),
                2.8,
                if logged_in { GREEN } else { alpha(TEXT3, 170) },
            );
            let label = if logged_in && !cloud_user.is_empty() {
                cloud_user.to_string()
            } else if logged_in {
                "已连接".to_string()
            } else {
                "云盘未登录".to_string()
            };
            text_elided(
                p,
                Pos2::new(cloud_rect.left() + 30.0, cloud_rect.center().y),
                Align2::LEFT_CENTER,
                &label,
                prop(9.6),
                if logged_in { TEXT } else { TEXT2 },
                cloud_w - 44.0,
            );
            focus_ring(ui, p, id, cloud_rect, RADIUS_CTRL, focused);
        }

        // 空库：保留顶部入口，居中显示引导卡片
        if entries.is_empty() {
            let body = Rect::from_min_max(
                Pos2::new(left, top + 56.0),
                Pos2::new(right, area.bottom()),
            );
            let cx = body.center().x;
            let cy = body.center().y - 26.0;
            let ic = Rect::from_center_size(Pos2::new(cx, cy - 66.0), egui::vec2(74.0, 74.0));
            p.rect_filled(ic, Rounding::same(20.0), CARD2);
            p.rect_stroke(ic, Rounding::same(20.0), Stroke::new(1.0_f32, BORDER));
            draw_icon(p, "library", ic.center(), 18.0, BLUE, 1.8);
            p.text(
                Pos2::new(cx, cy + 8.0),
                Align2::CENTER_CENTER,
                "游戏库还是空的",
                bold(15.0),
                TEXT,
            );
            p.text(
                Pos2::new(cx, cy + 32.0),
                Align2::CENTER_CENTER,
                "自动扫描本机 Steam / Epic / GOG / Xbox / Ubisoft 游戏，",
                prop(9.8),
                TEXT2,
            );
            p.text(
                Pos2::new(cx, cy + 48.0),
                Align2::CENTER_CENTER,
                "也可以扫描文件夹或手动添加，自动匹配存档位置与封面。",
                prop(9.8),
                TEXT2,
            );
            let btn_w = 166.0f32;
            let btn_h = 42.0f32;
            let btn_gap = 10.0f32;
            let total_w = btn_w * 2.0 + btn_gap;
            let bx = cx - total_w * 0.5;
            let by = cy + 82.0;
            let scan_btn = Rect::from_min_size(Pos2::new(bx, by), egui::vec2(btn_w, btn_h));
            let manual_btn = Rect::from_min_size(
                Pos2::new(bx + btn_w + btn_gap, by),
                egui::vec2(btn_w, btn_h),
            );
            let nav = &mut self.nav;
            if button(
                ui,
                p,
                nav,
                ids::SAVE_EMPTY_SCAN,
                scan_btn,
                !blocked,
                BtnKind::Primary,
                Some("library"),
                "扫描本机游戏库",
            ) {
                clicks.push(ids::SAVE_EMPTY_SCAN);
            }
            if button(
                ui,
                p,
                nav,
                ids::SAVE_EMPTY_MANUAL,
                manual_btn,
                !blocked,
                BtnKind::Soft,
                Some("plus"),
                "手动添加游戏",
            ) {
                clicks.push(ids::SAVE_EMPTY_MANUAL);
            }
            p.text(
                Pos2::new(cx, by + btn_h + 26.0),
                Align2::CENTER_CENTER,
                "添加后可对单个游戏手动上传 / 拉取云存档",
                prop(9.0),
                TEXT3,
            );
            for cid in clicks {
                self.handle_save_page_action(cid, ctx);
            }
            return;
        }

        // ---------- 搜索栏 + 排序 ----------
        let row_y = top + 46.0;
        let row_h = 36.0f32;
        let sort_w = 78.0f32;
        let search_rect = Rect::from_min_max(
            Pos2::new(left, row_y),
            Pos2::new(right - sort_w - 8.0, row_y + row_h),
        );
        let sort_rect = Rect::from_min_max(
            Pos2::new(right - sort_w, row_y),
            Pos2::new(right, row_y + row_h),
        );
        let mut query_buf = self.save_ui.query.clone();
        let active_search = self.native_input.active_id() == Some(FIELD_LIB_SEARCH);
        let has_query_init = !query_buf.is_empty();
        p.rect(
            search_rect,
            Rounding::same(RADIUS_CTRL),
            if active_search {
                mix(CARD2, BLUE_BG, 0.55)
            } else {
                CARD2
            },
            Stroke::new(
                1.0_f32,
                if active_search { BLUE } else { BORDER },
            ),
        );
        draw_icon(
            p,
            "search",
            Pos2::new(search_rect.left() + 17.0, search_rect.center().y),
            6.2,
            if active_search { BLUE } else { TEXT3 },
            1.8,
        );
        let input_right = search_rect.right() - if has_query_init { 32.0 } else { 10.0 };
        let input_rect = Rect::from_min_max(
            Pos2::new(search_rect.left() + 30.0, search_rect.top() + 2.0),
            Pos2::new(input_right, search_rect.bottom() - 2.0),
        );
        if !blocked {
            self.native_input.field(
                ui,
                FIELD_LIB_SEARCH,
                input_rect,
                &mut query_buf,
                "搜索游戏名、AppID 或存档路径",
                native_input::FieldOpts::normal(48, 10.4),
            );
        }
        if !active_search {
            if query_buf.is_empty() {
                p.text(
                    Pos2::new(input_rect.left(), input_rect.center().y),
                    Align2::LEFT_CENTER,
                    "搜索游戏名、AppID 或存档路径",
                    prop(10.2),
                    TEXT3,
                );
            } else {
                text_elided(
                    p,
                    Pos2::new(input_rect.left(), input_rect.center().y),
                    Align2::LEFT_CENTER,
                    &query_buf,
                    prop(10.4),
                    TEXT,
                    input_rect.width() - 2.0,
                );
            }
        }
        let has_query = !query_buf.is_empty();
        if has_query {
            let clear_rect = Rect::from_center_size(
                Pos2::new(search_rect.right() - 17.0, search_rect.center().y),
                egui::vec2(24.0, 24.0),
            );
            let id = ids::SAVE_CLEAR_SEARCH;
            let resp = ui.interact(clear_rect, Id::new(("lib_search_clear", id)), Sense::click());
            let focused = self.nav.register(id, clear_rect);
            let hover_t = anim_bool(
                ui.ctx(),
                Id::new(("lib_search_clear_hover", id)),
                !blocked && resp.hovered(),
                0.10,
            );
            p.circle_filled(
                clear_rect.center(),
                11.0,
                mix(Color32::TRANSPARENT, CARD3, hover_t),
            );
            draw_icon(
                p,
                "close",
                clear_rect.center(),
                5.4,
                mix(TEXT3, TEXT, hover_t),
                1.9,
            );
            if resp.clicked() && !blocked {
                self.nav.focus(id);
                clicks.push(id);
            }
            focus_ring(ui, p, id, clear_rect, 12.0, focused);
        }
        if query_buf != self.save_ui.query {
            self.save_ui.query = query_buf;
            self.save_sync_scroll = 0.0;
        }
        let sort_label = match self.save_ui.sort {
            0 => "名称 ↑",
            1 => "平台 ↑",
            _ => "最近加入",
        };
        if button(
            ui,
            p,
            &mut self.nav,
            ids::SAVE_SORT,
            sort_rect,
            !blocked,
            BtnKind::Ghost,
            None,
            sort_label,
        ) {
            clicks.push(ids::SAVE_SORT);
        }

        // ---------- 筛选 chips + 数量 ----------
        let chips: [(&str, u8); 4] = [
            ("全部", 0),
            ("Steam", 1),
            ("其他平台", 2),
            ("已同步", 3),
        ];
        let chip_y = row_y + row_h + 10.0;
        let chip_h = 28.0f32;
        let mut chip_x = left;
        for (ci, (label, val)) in chips.iter().enumerate() {
            let tw = p
                .layout_no_wrap(label.to_string(), bold(10.2), TEXT)
                .size()
                .x;
            let cw_chip = (tw + 24.0).max(48.0);
            let cr = Rect::from_min_size(
                Pos2::new(chip_x, chip_y),
                egui::vec2(cw_chip, chip_h),
            );
            let id = ids::save_filter_id(ci);
            let active = self.save_ui.filter == *val;
            let resp = ui.interact(cr, Id::new(id), Sense::click());
            let focused = self.nav.register(id, cr);
            let hover_t = anim_bool(
                ui.ctx(),
                Id::new(("lib_chip_hover", id)),
                !blocked && resp.hovered(),
                0.10,
            );
            let fill = if active {
                mix(CARD2, ROG_RED_BG, 0.78)
            } else {
                mix(CARD2, CARD_HOVER, hover_t)
            };
            let stroke = if active {
                alpha(ROG_RED, 190)
            } else {
                mix(BORDER, BORDER_LIGHT, hover_t)
            };
            p.rect(cr, Rounding::same(chip_h * 0.5), fill, Stroke::new(1.0_f32, stroke));
            if active {
                p.circle_filled(
                    Pos2::new(cr.left() + 12.0, cr.center().y),
                    2.6,
                    ROG_RED_BRIGHT,
                );
            }
            p.text(
                Pos2::new(cr.center().x + if active { 4.0 } else { 0.0 }, cr.center().y),
                Align2::CENTER_CENTER,
                *label,
                bold(10.2),
                if active { TEXT } else { TEXT2 },
            );
            if resp.clicked() && !blocked {
                self.nav.focus(id);
                clicks.push(id);
            }
            focus_ring(ui, p, id, cr, chip_h * 0.5, focused);
            chip_x += cw_chip + 6.0;
        }

        // ---------- 过滤 + 排序 ----------
        let query_lower = self.save_ui.query.trim().to_lowercase();
        let filter = self.save_ui.filter;
        let mut view_indices: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let q_ok = query_lower.is_empty()
                    || e.name.to_lowercase().contains(&query_lower)
                    || e.appid.to_lowercase().contains(&query_lower)
                    || e.path.to_lowercase().contains(&query_lower)
                    || e.platform.to_lowercase().contains(&query_lower);
                let is_steam = e.platform.eq_ignore_ascii_case("steam") || !e.appid.trim().is_empty();
                let f_ok = match filter {
                    1 => is_steam,
                    2 => !is_steam,
                    3 => e.last_sync_at > 0,
                    _ => true,
                };
                q_ok && f_ok
            })
            .map(|(i, _)| i)
            .collect();
        match self.save_ui.sort {
            0 => view_indices.sort_by(|&a, &b| {
                entries[a].name.to_lowercase().cmp(&entries[b].name.to_lowercase())
            }),
            1 => view_indices.sort_by(|&a, &b| {
                platform_rank(&entries[a].platform)
                    .cmp(&platform_rank(&entries[b].platform))
                    .then_with(|| entries[a].name.to_lowercase().cmp(&entries[b].name.to_lowercase()))
            }),
            _ => view_indices.sort_by(|&a, &b| {
                entries[b]
                    .added_at
                    .cmp(&entries[a].added_at)
                    .then_with(|| entries[a].name.to_lowercase().cmp(&entries[b].name.to_lowercase()))
            }),
        }
        text_elided(
            p,
            Pos2::new(right, chip_y + chip_h * 0.5),
            Align2::RIGHT_CENTER,
            &format!("显示 {} / 共 {}", view_indices.len(), entries.len()),
            prop(9.0),
            TEXT3,
            (right - chip_x - 8.0).max(60.0),
        );

        // ---------- 封面网格 ----------
        let grid_top = chip_y + chip_h + 12.0;
        let view = Rect::from_min_max(
            Pos2::new(left, grid_top),
            Pos2::new(right - 10.0, area.bottom()),
        );
        let track = Rect::from_min_max(
            Pos2::new(right - 8.0, grid_top),
            Pos2::new(right, area.bottom()),
        );
        let view_h = view.height().max(0.0);
        if view_indices.is_empty() {
            let cx = view.center().x;
            let cy = view.center().y - 20.0;
            let ic = Rect::from_center_size(Pos2::new(cx, cy - 34.0), egui::vec2(56.0, 56.0));
            p.rect_filled(ic, Rounding::same(16.0), CARD2);
            p.rect_stroke(ic, Rounding::same(16.0), Stroke::new(1.0_f32, BORDER));
            draw_icon(p, "search", ic.center(), 13.0, TEXT3, 1.8);
            p.text(
                Pos2::new(cx, cy + 14.0),
                Align2::CENTER_CENTER,
                "没有找到匹配的游戏",
                bold(12.6),
                TEXT,
            );
            p.text(
                Pos2::new(cx, cy + 34.0),
                Align2::CENTER_CENTER,
                "试试更换关键词，或清除搜索与筛选条件",
                prop(9.6),
                TEXT3,
            );
            let btn_rect = Rect::from_center_size(
                Pos2::new(cx, cy + 72.0),
                egui::vec2(160.0, 38.0),
            );
            if button(
                ui,
                p,
                &mut self.nav,
                ids::SAVE_RESET_FILTER,
                btn_rect,
                !blocked,
                BtnKind::Soft,
                Some("close"),
                "清除搜索和筛选",
            ) {
                clicks.push(ids::SAVE_RESET_FILTER);
            }
            for cid in clicks {
                self.handle_save_page_action(cid, ctx);
            }
            return;
        }

        let card_w = ((view.width() - CARD_GAP) * 0.5).max(120.0);
        let stride_x = card_w + CARD_GAP;
        let stride_y = CARD_H + CARD_GAP;
        let rows = view_indices.len().div_ceil(2);
        let total_h = rows as f32 * stride_y - CARD_GAP;
        let max_scroll = (total_h - view_h).max(0.0);
        if self.list_scroll.focus_changed(SCROLL_SAVES, self.nav.current()) {
            if let Some(cur) = self.nav.current() {
                if let Some(ei) = ids::save_card_idx(cur) {
                    if let Some(pos) = view_indices.iter().position(|&x| x == ei) {
                        let row = pos / 2;
                        let top_y = row as f32 * stride_y;
                        if top_y < self.save_sync_scroll {
                            self.save_sync_scroll = top_y;
                        }
                        if top_y + CARD_H > self.save_sync_scroll + view_h {
                            self.save_sync_scroll = top_y + CARD_H - view_h;
                        }
                    }
                }
            }
        }
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_SAVES,
            view,
            track,
            &mut self.save_sync_scroll,
            view_h,
            total_h,
            !blocked,
        );
        self.save_sync_scroll = self.save_sync_scroll.clamp(0.0, max_scroll);
        let pointer_pos = ctx.pointer_hover_pos();
        let prev_clip = ui.clip_rect();
        ui.set_clip_rect(prev_clip.intersect(view));
        let clipped = p.with_clip_rect(view);
        {
            let nav = &mut self.nav;
            for (pos, &ei) in view_indices.iter().enumerate() {
                let col = pos % 2;
                let row = pos / 2;
                let cr_left = view.left() + col as f32 * stride_x;
                let cr_top = view.top() + row as f32 * stride_y - self.save_sync_scroll;
                let cr = Rect::from_min_size(Pos2::new(cr_left, cr_top), egui::vec2(card_w, CARD_H));
                let card_id = ids::save_card_id(ei);
                let onscreen = cr.bottom() >= view.top() - 4.0 && cr.top() <= view.bottom() + 4.0;
                if !onscreen {
                    nav.register(card_id, cr);
                    continue;
                }
                let e = &entries[ei];
                let resp = ui.interact(cr, Id::new(("save_card", card_id)), Sense::click());
                let focused = nav.register(card_id, cr);
                let hovered = pointer_pos
                    .map(|pos| cr.contains(pos) && view.contains(pos))
                    .unwrap_or(false)
                    && !blocked;
                let hover_t = anim_bool(
                    ui.ctx(),
                    Id::new(("save_card_hover", card_id)),
                    hovered,
                    0.10,
                );
                let is_active = busy && active_idx == Some(ei);
                let fill = mix(CARD2, CARD_HOVER, hover_t);
                let stroke = mix(BORDER, BORDER_LIGHT, hover_t);
                clipped.rect(
                    cr,
                    Rounding::same(12.0),
                    fill,
                    Stroke::new(1.0_f32, if is_active { alpha(BLUE, 190) } else { stroke }),
                );
                // 封面：16:9 源图按目标比例裁切填满，不拉伸
                let cover_rect = Rect::from_min_max(
                    Pos2::new(cr.left() + 6.0, cr.top() + 6.0),
                    Pos2::new(cr.right() - 6.0, cr.top() + 6.0 + COVER_H),
                );
                clipped.rect_filled(cover_rect, Rounding::same(8.0), CARD3);
                if let Some(Some(tex)) = cover_texs.get(ei) {
                    clipped.image(
                        *tex,
                        cover_rect,
                        cover_uv_fit(cover_rect),
                        Color32::WHITE,
                    );
                    draw_vertical_gradient(
                        &clipped,
                        Rect::from_min_max(
                            Pos2::new(cover_rect.left(), cover_rect.bottom() - 44.0),
                            Pos2::new(cover_rect.right(), cover_rect.bottom()),
                        ),
                        Color32::TRANSPARENT,
                        alpha(Color32::BLACK, 130),
                    );
                } else {
                    draw_icon(
                        &clipped,
                        "gamepad",
                        Pos2::new(cover_rect.center().x, cover_rect.center().y - 4.0),
                        13.0,
                        alpha(TEXT3, 170),
                        1.6,
                    );
                    clipped.text(
                        Pos2::new(cover_rect.center().x, cover_rect.center().y + 20.0),
                        Align2::CENTER_CENTER,
                        "暂无封面",
                        prop(8.4),
                        alpha(TEXT3, 190),
                    );
                }
                // 平台徽标（左上角）
                if !e.platform.trim().is_empty() {
                    draw_platform_badge(
                        &clipped,
                        cover_rect.left() + 8.0,
                        cover_rect.top() + 15.0,
                        &e.platform,
                        platform_color(&e.platform).0,
                    );
                }
                // 同步中进度覆盖（封面底部）
                if is_active {
                    let track_rect = Rect::from_min_max(
                        Pos2::new(cover_rect.left() + 2.0, cover_rect.bottom() - 9.0),
                        Pos2::new(cover_rect.right() - 2.0, cover_rect.bottom() - 4.0),
                    );
                    clipped.rect_filled(track_rect, Rounding::same(2.5), alpha(Color32::BLACK, 160));
                    let fw = (track_rect.width() * cloud_fraction).max(0.0);
                    if fw > 0.5 {
                        clipped.rect_filled(
                            Rect::from_min_size(track_rect.min, egui::vec2(fw, track_rect.height())),
                            Rounding::same(2.5),
                            BLUE,
                        );
                    }
                    let stage_txt = if cloud_stage.is_empty() {
                        "同步中…".to_string()
                    } else {
                        format!("{} {:.0}%", cloud_stage, cloud_fraction * 100.0)
                    };
                    text_elided(
                        &clipped,
                        Pos2::new(cover_rect.right() - 10.0, cover_rect.bottom() - 20.0),
                        Align2::RIGHT_CENTER,
                        &stage_txt,
                        bold(8.6),
                        Color32::WHITE,
                        cover_rect.width() - 20.0,
                    );
                }
                // 底部信息区：标题 + 平台 / 同步摘要 + 箭头
                let info_top = cover_rect.bottom();
                text_elided(
                    &clipped,
                    Pos2::new(cr.left() + 11.0, info_top + 17.0),
                    Align2::LEFT_CENTER,
                    &e.name,
                    bold(11.8),
                    TEXT,
                    card_w - 34.0,
                );
                let platform_label = if e.platform.trim().is_empty() {
                    "本地游戏"
                } else {
                    e.platform.trim()
                };
                let sub = if e.last_sync_at > 0 {
                    let kind = if e.last_sync_kind.is_empty() {
                        "同步"
                    } else {
                        e.last_sync_kind.as_str()
                    };
                    format!("{} · {} · {}", platform_label, kind, fmt_ago_short(e.last_sync_at))
                } else if !e.platform.trim().is_empty() {
                    format!("{} · 尚未同步", e.platform.trim())
                } else {
                    "本地游戏 · 尚未同步".to_string()
                };
                text_elided(
                    &clipped,
                    Pos2::new(cr.left() + 11.0, info_top + 36.0),
                    Align2::LEFT_CENTER,
                    &sub,
                    prop(8.8),
                    if e.last_sync_at > 0 { TEXT2 } else { TEXT3 },
                    card_w - 36.0,
                );
                draw_icon(
                    &clipped,
                    "chevron_right",
                    Pos2::new(cr.right() - 16.0, info_top + 25.0),
                    5.0,
                    alpha(TEXT3, 190),
                    1.8,
                );
                if resp.clicked() && !blocked {
                    nav.focus(card_id);
                    clicks.push(card_id);
                }
                focus_ring(ui, &clipped, card_id, cr, 12.0, focused);
            }
        }
        ui.set_clip_rect(prev_clip);
        scroll_draw(
            p,
            &self.list_scroll,
            SCROLL_SAVES,
            track,
            self.save_sync_scroll,
            view_h,
            total_h,
        );

        for cid in clicks {
            self.handle_save_page_action(cid, ctx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_save_detail(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Painter,
        area: Rect,
        idx: usize,
        entries: &[SaveEntry],
        cover_texs: &[Option<egui::TextureId>],
        modal_open: bool,
        logged_in: bool,
        cloud_user: &str,
        busy: bool,
        active_idx: Option<usize>,
        cloud_stage: &str,
        cloud_fraction: f32,
        cloud_detail: &str,
    ) {
        let e = &entries[idx];
        let mut clicks: Vec<u64> = Vec::new();
        let blocked = modal_open || self.list_scroll.click_blocked(SCROLL_SAVE_DETAIL);
        let left = area.left();
        let right = area.right();
        let top = area.top();

        // 本机存档统计缓存：进入详情 / 同步完成 / 路径变化后重新统计一次，避免每帧扫盘
        let info_key = format!("{}|{}", norm_name(&e.name), e.path);
        if self.save_ui.detail_info_key != info_key {
            let (exists, files, bytes) = folder_summary(&e.path);
            self.save_ui.detail_exists = exists;
            self.save_ui.detail_files = files;
            self.save_ui.detail_bytes = bytes;
            self.save_ui.detail_info_key = info_key;
        }

        // 顶栏：返回游戏库 + 编辑
        let bar_h = 36.0f32;
        let back_rect = Rect::from_min_size(Pos2::new(left, top), egui::vec2(96.0, bar_h));
        let edit_rect = Rect::from_min_size(
            Pos2::new(right - 74.0, top),
            egui::vec2(74.0, bar_h),
        );
        {
            let nav = &mut self.nav;
            if button(
                ui,
                p,
                nav,
                ids::SAVE_DETAIL_BACK,
                back_rect,
                !blocked,
                BtnKind::Ghost,
                Some("chevron_left"),
                "游戏库",
            ) {
                clicks.push(ids::SAVE_DETAIL_BACK);
            }
            if button(
                ui,
                p,
                nav,
                ids::SAVE_DETAIL_EDIT,
                edit_rect,
                !blocked,
                BtnKind::Soft,
                Some("edit"),
                "编辑",
            ) {
                clicks.push(ids::SAVE_DETAIL_EDIT);
            }
        }

        let view = Rect::from_min_max(
            Pos2::new(left, top + bar_h + 10.0),
            Pos2::new(right - 10.0, area.bottom()),
        );
        let track = Rect::from_min_max(
            Pos2::new(right - 8.0, view.top()),
            Pos2::new(right, area.bottom()),
        );
        const TOTAL_H: f32 = 660.0;
        let view_h = view.height().max(0.0);
        let max_scroll_pre = (TOTAL_H - view_h).max(0.0);
        if self.list_scroll.focus_changed(SCROLL_SAVE_DETAIL, self.nav.current()) {
            if let Some(cur) = self.nav.current() {
                let bottom_ctrl = matches!(
                    cur,
                    ids::SAVE_DETAIL_OPEN_DIR
                        | ids::SAVE_CLOUD_ACCOUNT
                        | ids::SAVE_DETAIL_EDIT_INFO
                        | ids::SAVE_DETAIL_DELETE
                        | ids::SAVE_DETAIL_OPEN_INSTALL
                );
                if bottom_ctrl {
                    self.save_ui.detail_scroll = max_scroll_pre;
                } else if matches!(cur, ids::SAVE_DETAIL_BACK | ids::SAVE_DETAIL_EDIT) {
                    self.save_ui.detail_scroll = 0.0;
                }
            }
        }
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_SAVE_DETAIL,
            view,
            track,
            &mut self.save_ui.detail_scroll,
            view_h,
            TOTAL_H,
            !modal_open,
        );
        let max_scroll = (TOTAL_H - view_h).max(0.0);
        self.save_ui.detail_scroll = self.save_ui.detail_scroll.clamp(0.0, max_scroll);
        let prev_clip = ui.clip_rect();
        ui.set_clip_rect(prev_clip.intersect(view));
        let clipped = p.with_clip_rect(view);
        let x = view.left();
        let w = view.width();
        let mut cy = view.top() - self.save_ui.detail_scroll;

        // 1) 大封面 Hero（16:9 源图裁切填满）
        let hero = Rect::from_min_size(Pos2::new(x, cy), egui::vec2(w, 232.0));
        clipped.rect(hero, Rounding::same(14.0), CARD2, Stroke::new(1.0_f32, BORDER));
        if let Some(Some(tex)) = cover_texs.get(idx) {
            clipped.image(*tex, hero, cover_uv_fit(hero), Color32::WHITE);
            draw_vertical_gradient(
                &clipped,
                Rect::from_min_max(
                    Pos2::new(hero.left(), hero.bottom() - 86.0),
                    Pos2::new(hero.right(), hero.bottom()),
                ),
                Color32::TRANSPARENT,
                alpha(Color32::BLACK, 190),
            );
        } else {
            draw_icon(
                &clipped,
                "gamepad",
                Pos2::new(hero.center().x, hero.center().y - 12.0),
                24.0,
                alpha(TEXT3, 150),
                1.6,
            );
            clipped.text(
                Pos2::new(hero.center().x, hero.center().y + 30.0),
                Align2::CENTER_CENTER,
                "暂无封面 · 点右上角「编辑」搜索 / 上传或自动刮削",
                prop(9.6),
                TEXT3,
            );
        }
        clipped.rect(hero, Rounding::same(14.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER_LIGHT));
        if !e.platform.trim().is_empty() {
            draw_platform_badge(
                &clipped,
                hero.left() + 12.0,
                hero.bottom() - 18.0,
                &e.platform,
                platform_color(&e.platform).0,
            );
        }
        if busy && active_idx == Some(idx) {
            let st_txt = if cloud_stage.is_empty() {
                "正在同步…".to_string()
            } else {
                format!("{} {:.0}%", cloud_stage, cloud_fraction * 100.0)
            };
            let pill = Rect::from_min_size(
                Pos2::new(hero.right() - 134.0, hero.bottom() - 30.0),
                egui::vec2(122.0, 22.0),
            );
            clipped.rect_filled(pill, Rounding::same(11.0), alpha(CARD, 230));
            clipped.circle_filled(
                Pos2::new(pill.left() + 11.0, pill.center().y),
                3.0,
                BLUE,
            );
            text_elided(
                &clipped,
                Pos2::new(pill.left() + 19.0, pill.center().y),
                Align2::LEFT_CENTER,
                &st_txt,
                bold(8.8),
                TEXT,
                96.0,
            );
        }
        cy += 232.0 + 12.0;

        // 2) 标题 + 元信息
        text_elided(
            &clipped,
            Pos2::new(x + 2.0, cy + 13.0),
            Align2::LEFT_CENTER,
            &e.name,
            bold(16.5),
            TEXT,
            w - 4.0,
        );
        let mut meta: Vec<String> = Vec::new();
        if !e.appid.trim().is_empty() {
            meta.push(format!("AppID {}", e.appid.trim()));
        }
        if !e.platform.trim().is_empty() {
            meta.push(e.platform.trim().to_string());
        }
        if e.added_at > 0 {
            meta.push(format!("加入于 {}", fmt_ago_short(e.added_at)));
        }
        if meta.is_empty() {
            meta.push("本地游戏".to_string());
        }
        text_elided(
            &clipped,
            Pos2::new(x + 2.0, cy + 35.0),
            Align2::LEFT_CENTER,
            &meta.join("  ·  "),
            prop(9.4),
            TEXT3,
            w - 4.0,
        );
        cy += 46.0 + 10.0;

        // 3) 云同步主操作：上传 / 拉取 + 进度
        let action_rect = Rect::from_min_size(Pos2::new(x, cy), egui::vec2(w, 58.0));
        if busy && active_idx == Some(idx) {
            clipped.rect(
                action_rect,
                Rounding::same(12.0),
                CARD2,
                Stroke::new(1.0_f32, alpha(BLUE, 150)),
            );
            draw_icon(
                &clipped,
                "sync",
                Pos2::new(action_rect.left() + 20.0, action_rect.top() + 19.0),
                6.4,
                BLUE,
                1.8,
            );
            let stage_txt = if cloud_stage.is_empty() {
                "正在同步…".to_string()
            } else if cloud_detail.is_empty() {
                cloud_stage.to_string()
            } else {
                format!("{} · {}", cloud_stage, cloud_detail)
            };
            text_elided(
                &clipped,
                Pos2::new(action_rect.left() + 34.0, action_rect.top() + 19.0),
                Align2::LEFT_CENTER,
                &stage_txt,
                prop(10.0),
                BLUE,
                w - 96.0,
            );
            clipped.text(
                Pos2::new(action_rect.right() - 14.0, action_rect.top() + 19.0),
                Align2::RIGHT_CENTER,
                format!("{:.0}%", cloud_fraction * 100.0),
                bold(10.6),
                TEXT,
            );
            let bar_track = Rect::from_min_max(
                Pos2::new(action_rect.left() + 14.0, action_rect.top() + 38.0),
                Pos2::new(action_rect.right() - 14.0, action_rect.top() + 46.0),
            );
            clipped.rect_filled(bar_track, Rounding::same(4.0), CARD3);
            let fw = (bar_track.width() * cloud_fraction).max(0.0);
            if fw > 0.6 {
                clipped.rect_filled(
                    Rect::from_min_size(bar_track.min, egui::vec2(fw, bar_track.height())),
                    Rounding::same(4.0),
                    BLUE,
                );
            }
        } else if busy {
            clipped.rect(
                action_rect,
                Rounding::same(12.0),
                CARD2,
                Stroke::new(1.0_f32, BORDER),
            );
            draw_icon(
                &clipped,
                "sync",
                Pos2::new(action_rect.left() + 20.0, action_rect.center().y),
                6.2,
                TEXT3,
                1.8,
            );
            clipped.text(
                Pos2::new(action_rect.left() + 34.0, action_rect.center().y),
                Align2::LEFT_CENTER,
                "正在同步其他游戏，请稍候…",
                prop(10.0),
                TEXT2,
            );
        } else {
            let btn_gap = 8.0f32;
            let btn_w = ((w - btn_gap) * 0.5).max(100.0);
            let btn_h = 44.0f32;
            let btn_top = cy + 7.0;
            let push_rect = Rect::from_min_size(Pos2::new(x, btn_top), egui::vec2(btn_w, btn_h));
            let pull_rect = Rect::from_min_size(
                Pos2::new(x + btn_w + btn_gap, btn_top),
                egui::vec2(btn_w, btn_h),
            );
            let nav = &mut self.nav;
            if button(
                ui,
                p,
                nav,
                ids::SAVE_ACTION_PUSH,
                push_rect,
                !blocked,
                BtnKind::Primary,
                Some("cloud"),
                "上传存档",
            ) {
                clicks.push(ids::SAVE_ACTION_PUSH);
            }
            if button(
                ui,
                p,
                nav,
                ids::SAVE_ACTION_PULL,
                pull_rect,
                !blocked,
                BtnKind::Soft,
                Some("download"),
                "拉取存档",
            ) {
                clicks.push(ids::SAVE_ACTION_PULL);
            }
        }
        cy += 58.0 + 12.0;

        // 4) 本机存档卡片
        let local_card = Rect::from_min_size(Pos2::new(x, cy), egui::vec2(w, 110.0));
        clipped.rect(local_card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, BORDER));
        draw_icon(
            &clipped,
            "folder",
            Pos2::new(local_card.left() + 20.0, local_card.top() + 22.0),
            6.8,
            BLUE,
            1.8,
        );
        clipped.text(
            Pos2::new(local_card.left() + 34.0, local_card.top() + 22.0),
            Align2::LEFT_CENTER,
            "本机存档",
            bold(11.4),
            TEXT,
        );
        let open_rect = Rect::from_min_size(
            Pos2::new(local_card.right() - 98.0, local_card.top() + 8.0),
            egui::vec2(86.0, 28.0),
        );
        if button(
            ui,
            p,
            &mut self.nav,
            ids::SAVE_DETAIL_OPEN_DIR,
            open_rect,
            !blocked,
            BtnKind::Ghost,
            Some("folder"),
            "打开",
        ) {
            clicks.push(ids::SAVE_DETAIL_OPEN_DIR);
        }
        let path_txt = if e.path.trim().is_empty() {
            "未设置存档文件夹".to_string()
        } else {
            e.path.clone()
        };
        text_elided(
            &clipped,
            Pos2::new(local_card.left() + 14.0, local_card.top() + 52.0),
            Align2::LEFT_CENTER,
            &path_txt,
            prop(9.4),
            TEXT2,
            w - 28.0,
        );
        let (status_txt, status_col) = if !self.save_ui.detail_exists {
            (
                "存档文件夹还不存在：先运行游戏生成存档，或拉取云端存档".to_string(),
                TEXT3,
            )
        } else if self.save_ui.detail_files == 0 {
            ("文件夹为空 · 可拉取云端存档或先运行游戏生成存档".to_string(), TEXT3)
        } else {
            (
                format!(
                    "{} 个文件 · {} · 已就绪",
                    self.save_ui.detail_files,
                    fmt_bytes_short(self.save_ui.detail_bytes)
                ),
                GREEN,
            )
        };
        clipped.circle_filled(
            Pos2::new(local_card.left() + 18.0, local_card.top() + 76.0),
            3.0,
            if status_col == GREEN { GREEN } else { alpha(TEXT3, 190) },
        );
        text_elided(
            &clipped,
            Pos2::new(local_card.left() + 28.0, local_card.top() + 76.0),
            Align2::LEFT_CENTER,
            &status_txt,
            prop(9.2),
            status_col,
            w - 42.0,
        );
        let hint_line = if e.install_dir.trim().is_empty() {
            "尚未保存游戏目录 · 点右上角「编辑」可自动重新识别存档位置".to_string()
        } else {
            format!("游戏目录：{}", e.install_dir.trim())
        };
        text_elided(
            &clipped,
            Pos2::new(local_card.left() + 14.0, local_card.top() + 95.0),
            Align2::LEFT_CENTER,
            &hint_line,
            prop(8.6),
            TEXT3,
            w - 28.0,
        );
        cy += 110.0 + 10.0;

        // 5) 阿里云盘同步状态卡片
        let cloud_card = Rect::from_min_size(Pos2::new(x, cy), egui::vec2(w, 100.0));
        clipped.rect(cloud_card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, BORDER));
        draw_icon(
            &clipped,
            "cloud",
            Pos2::new(cloud_card.left() + 20.0, cloud_card.top() + 22.0),
            6.8,
            if logged_in { BLUE } else { TEXT3 },
            1.8,
        );
        clipped.text(
            Pos2::new(cloud_card.left() + 34.0, cloud_card.top() + 22.0),
            Align2::LEFT_CENTER,
            "阿里云盘同步",
            bold(11.4),
            TEXT,
        );
        if logged_in {
            let who = if cloud_user.is_empty() { "已连接" } else { cloud_user };
            let font = prop(9.2);
            let who_el = elide(&clipped, who, font.clone(), 120.0);
            let who_w = clipped
                .layout_no_wrap(who_el.clone(), font.clone(), GREEN)
                .size()
                .x;
            let name_x = cloud_card.right() - 14.0;
            clipped.text(
                Pos2::new(name_x, cloud_card.top() + 22.0),
                Align2::RIGHT_CENTER,
                who_el,
                font,
                GREEN,
            );
            clipped.circle_filled(
                Pos2::new(name_x - who_w - 9.0, cloud_card.top() + 22.0),
                3.0,
                GREEN,
            );
        } else {
            let login_rect = Rect::from_min_size(
                Pos2::new(cloud_card.right() - 74.0, cloud_card.top() + 8.0),
                egui::vec2(62.0, 28.0),
            );
            if button(
                ui,
                p,
                &mut self.nav,
                ids::SAVE_CLOUD_ACCOUNT,
                login_rect,
                !blocked,
                BtnKind::Ghost,
                None,
                "去登录",
            ) {
                clicks.push(ids::SAVE_CLOUD_ACCOUNT);
            }
        }
        let sync_txt = if e.last_sync_at > 0 {
            let kind = if e.last_sync_kind.is_empty() {
                "同步"
            } else {
                e.last_sync_kind.as_str()
            };
            format!("上次{} · {}", kind, fmt_ago_short(e.last_sync_at))
        } else {
            "尚未通过本工具同步过".to_string()
        };
        text_elided(
            &clipped,
            Pos2::new(cloud_card.left() + 14.0, cloud_card.top() + 51.0),
            Align2::LEFT_CENTER,
            &sync_txt,
            prop(9.6),
            if e.last_sync_at > 0 { TEXT2 } else { TEXT3 },
            w - 28.0,
        );
        text_elided(
            &clipped,
            Pos2::new(cloud_card.left() + 14.0, cloud_card.top() + 73.0),
            Align2::LEFT_CENTER,
            "上传：本机打包 ZIP 覆盖云端最新；拉取：对比时间后确认覆盖本机",
            prop(8.8),
            TEXT3,
            w - 28.0,
        );
        cy += 100.0 + 12.0;

        // 6) 底部管理操作：编辑 / 打开安装目录 / 删除（两步确认）
        let bottom_h = 38.0f32;
        let edit2_rect = Rect::from_min_size(Pos2::new(x, cy), egui::vec2(146.0, bottom_h));
        if button(
            ui,
            p,
            &mut self.nav,
            ids::SAVE_DETAIL_EDIT_INFO,
            edit2_rect,
            !blocked,
            BtnKind::Soft,
            Some("edit"),
            "编辑游戏信息",
        ) {
            clicks.push(ids::SAVE_DETAIL_EDIT_INFO);
        }
        let del_w = 126.0f32;
        let del_rect = Rect::from_min_size(
            Pos2::new(x + w - del_w, cy),
            egui::vec2(del_w, bottom_h),
        );
        if button(
            ui,
            p,
            &mut self.nav,
            ids::SAVE_DETAIL_DELETE,
            del_rect,
            !blocked,
            BtnKind::Danger,
            Some("trash"),
            if self.save_ui.detail_delete_armed {
                "确认删除"
            } else {
                "删除游戏"
            },
        ) {
            clicks.push(ids::SAVE_DETAIL_DELETE);
        }
        if !e.install_dir.trim().is_empty() {
            let inst_w = 138.0f32;
            let inst_rect = Rect::from_min_size(
                Pos2::new(del_rect.left() - 8.0 - inst_w, cy),
                egui::vec2(inst_w, bottom_h),
            );
            if button(
                ui,
                p,
                &mut self.nav,
                ids::SAVE_DETAIL_OPEN_INSTALL,
                inst_rect,
                !blocked,
                BtnKind::Ghost,
                Some("folder"),
                "安装目录",
            ) {
                clicks.push(ids::SAVE_DETAIL_OPEN_INSTALL);
            }
        }

        ui.set_clip_rect(prev_clip);
        scroll_draw(
            p,
            &self.list_scroll,
            SCROLL_SAVE_DETAIL,
            track,
            self.save_ui.detail_scroll,
            view_h,
            TOTAL_H,
        );

        for cid in clicks {
            self.handle_save_page_action(cid, ctx);
        }
    }

    pub(super) fn open_save_detail(&mut self, idx: usize, ctx: &Context) {
        let key = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).map(|e| norm_name(&e.name)));
        let Some(key) = key else { return };
        self.native_input.blur();
        self.save_ui.detail_key = Some(key);
        self.save_ui.detail_scroll = 0.0;
        self.save_ui.detail_delete_armed = false;
        self.save_ui.detail_info_key.clear();
        self.save_selected = Some(idx);
        self.list_scroll.cancel_for(widgets::SCROLL_SAVE_DETAIL);
        self.list_scroll.cancel_for(widgets::SCROLL_SAVES);
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_DETAIL_BACK);
        ctx.request_repaint();
    }

    pub(super) fn close_save_detail(&mut self) {
        self.save_ui.detail_key = None;
        self.save_ui.detail_delete_armed = false;
        self.save_ui.detail_scroll = 0.0;
        self.save_ui.detail_info_key.clear();
        self.native_input.blur();
        let idx = self.save_selected;
        self.list_scroll.cancel_for(widgets::SCROLL_SAVE_DETAIL);
        self.nav.reset_base();
        if let Some(i) = idx {
            self.nav.focus(ids::save_card_id(i));
        } else {
            self.nav.focus(ids::SAVE_LIBRARY);
        }
    }

    fn device_info(&self) -> (String, String) {
        let ok = self.save_store.lock().ok();
        let id = ok
            .as_ref()
            .map(|s| s.device_id.clone())
            .unwrap_or_default();
        (id, sync::device_name())
    }

    /// 点击卡片后底部操作栏的「上传存档 / 拉取存档」入口：只有用户主动按按钮才会开始同步。
    fn handle_cloud_action(&mut self, ctx: &Context, idx: usize, action: SaveCloudAction) {
        if self.save_cloud_busy {
            self.toast("正在同步中，请稍候", false);
            return;
        }
        let exists = self
            .save_store
            .lock()
            .ok()
            .map(|s| idx < s.entries.len())
            .unwrap_or(false);
        if !exists {
            self.save_selected = None;
            self.toast("游戏不存在", true);
            ctx.request_repaint();
            return;
        }
        let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        if !auth.is_logged_in() {
            // 未登录：先扫码，登录成功后按刚才按下的动作继续
            self.open_cloud_login(ctx, Some(idx), Some(action));
            return;
        }
        match action {
            SaveCloudAction::Push => self.start_cloud_push(ctx, idx),
            SaveCloudAction::Pull => self.start_cloud_pull_preview(ctx, idx),
        }
    }

    /// 上传存档：把本机当前存档直接上传为新快照覆盖云端最新版本；本机为空则报错。
    fn start_cloud_push(&mut self, ctx: &Context, idx: usize) {
        if self.save_cloud_busy {
            return;
        }
        let entry = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).cloned());
        let Some(entry) = entry else {
            self.toast("游戏不存在", true);
            ctx.request_repaint();
            return;
        };
        let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        if !auth.is_logged_in() {
            self.open_cloud_login(ctx, Some(idx), Some(SaveCloudAction::Push));
            return;
        }
        self.save_cloud_busy = true;
        self.save_cloud_active = Some(idx);
        self.save_cloud_stage = "准备中".to_string();
        self.save_cloud_fraction = 0.0;
        self.save_cloud_detail.clear();
        self.toast(format!("正在上传本机存档：{}…", entry.name), false);
        let (device_id, device_name) = self.device_info();
        let progress_tx = self.save_auto_tx.clone();
        let progress_ctx = ctx.clone();
        self.spawn_save_auto_job(ctx, "gt-save-cloud", move || {
            let fallback = auth.clone();
            let name = entry.name.clone();
            let (result, new_auth) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cloud::sync_entry_direction_with_progress(
                    &entry,
                    &device_id,
                    &device_name,
                    &auth,
                    crate::cloud::SyncDirection::Push,
                    |progress| {
                        let _ = progress_tx.send(SaveAutoMsg::CloudProgress { idx, progress });
                        progress_ctx.request_repaint();
                    },
                )
            }))
            .unwrap_or_else(|_| (Err("云同步过程异常中断".to_string()), fallback));
            SaveAutoMsg::Cloud {
                idx,
                name,
                result,
                auth: new_auth,
            }
        });
        ctx.request_repaint();
    }

    /// 拉取存档：先只读检查云端是否存在、本机是否为空；
    /// 云端没有 → 提示先上传；本机为空 → 直接拉取；两边都有 → 弹时间对比确认框，确认后覆盖本机。
    fn start_cloud_pull_preview(&mut self, ctx: &Context, idx: usize) {
        if self.save_cloud_busy {
            return;
        }
        let entry = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).cloned());
        let Some(entry) = entry else {
            self.toast("游戏不存在", true);
            ctx.request_repaint();
            return;
        };
        let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        if !auth.is_logged_in() {
            self.open_cloud_login(ctx, Some(idx), Some(SaveCloudAction::Pull));
            return;
        }
        self.save_cloud_busy = true;
        self.save_cloud_active = Some(idx);
        self.save_cloud_stage = "检查云端".to_string();
        self.save_cloud_fraction = 0.0;
        self.save_cloud_detail.clear();
        self.toast(format!("正在检查云端存档：{}…", entry.name), false);
        let name = entry.name.clone();
        self.spawn_save_auto_job(ctx, "gt-save-cloud", move || {
            let fallback = auth.clone();
            let (result, new_auth) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cloud::preview_cloud_entry(&entry, &auth)
            }))
            .unwrap_or_else(|_| (Err("检查云端存档异常中断".to_string()), fallback));
            SaveAutoMsg::CloudPreview {
                idx,
                name,
                result,
                auth: new_auth,
            }
        });
        ctx.request_repaint();
    }

    pub(super) fn handle_save_cloud_choice_action(&mut self, id: u64, ctx: &Context) {
        let Some(m) = self.save_cloud_choice.as_ref() else {
            return;
        };
        let idx = m.idx;
        let name = m.name.clone();
        let local_empty = m.compare.local_empty;
        match id {
            ids::SAVE_CLOUD_CANCEL => self.close_save_cloud_choice(),
            ids::SAVE_CLOUD_PULL => {
                self.close_save_cloud_choice();
                self.start_direction_sync(ctx, idx, name, crate::cloud::SyncDirection::Pull);
            }
            ids::SAVE_CLOUD_PUSH if !local_empty => {
                self.close_save_cloud_choice();
                self.start_direction_sync(ctx, idx, name, crate::cloud::SyncDirection::Push);
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    pub(super) fn close_save_cloud_choice(&mut self) {
        let idx = self.save_cloud_choice.take().map(|m| m.idx);
        self.nav.reset_base();
        if self.page == Page::SaveSync && self.save_ui.detail_key.is_some() {
            self.nav.focus(ids::SAVE_ACTION_PULL);
        } else if let Some(i) = idx {
            self.nav.focus(ids::save_card_id(i));
        }
    }

    fn start_direction_sync(
        &mut self,
        ctx: &Context,
        idx: usize,
        name: String,
        dir: crate::cloud::SyncDirection,
    ) {
        let entry = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).cloned());
        let Some(entry) = entry else {
            self.toast("游戏不存在", true);
            return;
        };
        let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        if !auth.is_logged_in() {
            self.toast("请先扫码登录阿里云盘", true);
            return;
        }
        self.save_cloud_busy = true;
        self.save_cloud_active = Some(idx);
        self.save_cloud_stage = "准备中".to_string();
        self.save_cloud_fraction = 0.0;
        self.save_cloud_detail.clear();
        let verb = match dir {
            crate::cloud::SyncDirection::Pull => "正在拉取云端存档",
            crate::cloud::SyncDirection::Push => "正在上传本机存档",
        };
        self.toast(format!("{}：{}…", verb, name), false);
        let (device_id, device_name) = self.device_info();
        let progress_tx = self.save_auto_tx.clone();
        let progress_ctx = ctx.clone();
        self.spawn_save_auto_job(ctx, "gt-save-cloud", move || {
            let fallback = auth.clone();
            let (result, new_auth) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cloud::sync_entry_direction_with_progress(
                    &entry,
                    &device_id,
                    &device_name,
                    &auth,
                    dir,
                    |progress| {
                        let _ = progress_tx.send(SaveAutoMsg::CloudProgress { idx, progress });
                        progress_ctx.request_repaint();
                    },
                )
            }))
            .unwrap_or_else(|_| (Err("云同步过程异常中断".to_string()), fallback));
            SaveAutoMsg::Cloud {
                idx,
                name,
                result,
                auth: new_auth,
            }
        });
        ctx.request_repaint();
    }

    pub(super) fn draw_save_cloud_choice_modal(
        &mut self,
        _ui: &mut Ui,
        ctx: &Context,
        area: Rect,
    ) {
        let Some(m) = self.save_cloud_choice.as_ref() else {
            return;
        };
        let name = m.name.clone();
        let cmp = m.compare.clone();
        let t = if animations_enabled() && self.modal_kind == 13 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card_w = (area.width() - 24.0).clamp(276.0, 332.0);
        let card_h = (area.height() - 20.0).clamp(300.0, 340.0);
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(card_w, card_h),
        );
        let btn_w = card_w - 32.0;
        let btn_h = 42.0f32;
        let cancel_rect = Rect::from_min_size(
            Pos2::new(card.left() + 16.0, card.bottom() - 52.0),
            egui::vec2(btn_w, btn_h),
        );
        let pull_rect = Rect::from_min_size(
            Pos2::new(card.left() + 16.0, card.bottom() - 152.0),
            egui::vec2(btn_w, btn_h),
        );
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;

        egui::Area::new(Id::new("save_cloud_choice_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x3AFF_FFF8u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 24.0),
                    Align2::LEFT_CENTER,
                    "拉取云端存档？",
                    bold(15.5),
                    TEXT,
                );
                text_elided(
                    &p,
                    Pos2::new(card.left() + 18.0, card.top() + 46.0),
                    Align2::LEFT_CENTER,
                    &name,
                    prop(10.4),
                    TEXT3,
                    card_w - 36.0,
                );

                let box_w = card_w - 32.0;
                let local_box = Rect::from_min_size(
                    Pos2::new(card.left() + 16.0, card.top() + 62.0),
                    egui::vec2(box_w, 46.0),
                );
                let cloud_box = Rect::from_min_size(
                    Pos2::new(card.left() + 16.0, card.top() + 114.0),
                    egui::vec2(box_w, 46.0),
                );
                let rows = [
                    (
                        local_box,
                        "本机存档时间",
                        if cmp.local_empty {
                            "本机没有存档".to_string()
                        } else {
                            crate::cloud::format_local_time_ms(cmp.local_mtime_ms)
                        },
                        if cmp.local_empty { AMBER } else { TEXT },
                    ),
                    (
                        cloud_box,
                        "云端存档时间",
                        crate::cloud::format_local_time_ms(if cmp.cloud_mtime_ms > 0 {
                            cmp.cloud_mtime_ms
                        } else {
                            cmp.cloud_updated_at_ms
                        }),
                        BLUE,
                    ),
                ];
                for (r, label, value, col) in rows {
                    p.rect(r, Rounding::same(8.0), CARD2, Stroke::new(1.0_f32, BORDER));
                    p.text(
                        Pos2::new(r.left() + 12.0, r.top() + 13.0),
                        Align2::LEFT_CENTER,
                        label,
                        prop(9.2),
                        TEXT3,
                    );
                    text_elided(
                        &p,
                        Pos2::new(r.left() + 12.0, r.top() + 31.0),
                        Align2::LEFT_CENTER,
                        &value,
                        bold(12.2),
                        col,
                        box_w - 24.0,
                    );
                }
                let cloud_note = if cmp.cloud_device.is_empty() {
                    "将用云端存档覆盖本机（覆盖后不可撤销）".to_string()
                } else {
                    format!("云端来自 {} · 将覆盖本机（不可撤销）", cmp.cloud_device)
                };
                text_elided(
                    &p,
                    Pos2::new(card.left() + 16.0, card.top() + 177.0),
                    Align2::LEFT_CENTER,
                    &cloud_note,
                    prop(9.2),
                    TEXT3,
                    box_w,
                );

                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_CLOUD_PULL,
                    pull_rect,
                    true,
                    BtnKind::Primary,
                    Some("download"),
                    "拉取云端覆盖本机",
                ) {
                    clicks.push(ids::SAVE_CLOUD_PULL);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_CLOUD_CANCEL,
                    cancel_rect,
                    true,
                    BtnKind::Ghost,
                    None,
                    "取消",
                ) {
                    clicks.push(ids::SAVE_CLOUD_CANCEL);
                }
            });

        for cid in clicks {
            self.pending_actions.push(cid);
        }
    }

    /// 面板失焦收起前，把原生 EDIT 中尚未回写到界面缓存的最后文本同步进添加 / 编辑游戏弹窗。
    pub(super) fn commit_save_native_field(&mut self, id: u64, text: &str) {
        if id == FIELD_LIB_SEARCH {
            if self.save_ui.query != text {
                self.save_ui.query = text.to_string();
                self.save_sync_scroll = 0.0;
            }
            return;
        }
        let Some(m) = self.save_game_modal.as_mut() else {
            return;
        };
        match id {
            FIELD_NAME if m.name != text => {
                m.name = text.to_string();
                m.name_edit_at = Some(Instant::now());
                m.auto_done_for.clear();
                m.appid = None;
                m.error = None;
                m.ai_note.clear();
                m.delete_armed = false;
                if m.cover_busy || m.search_busy || m.ai_busy || m.results_open {
                    self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
                    m.gen = self.save_bg_seq;
                    m.cover_busy = false;
                    m.search_busy = false;
                    m.ai_busy = false;
                    m.results_open = false;
                    m.results.clear();
                    m.path_note.clear();
                    m.cover_note.clear();
                }
            }
            FIELD_GAME_DIR if m.game_dir != text => {
                m.game_dir = text.to_string();
                m.error = None;
                if m.ai_busy {
                    self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
                    m.gen = self.save_bg_seq;
                    m.ai_busy = false;
                }
                if !m.ai_note.starts_with("AI 已识别") {
                    m.ai_note.clear();
                }
            }
            FIELD_PATH if m.path != text => {
                m.path = text.to_string();
                m.error = None;
                m.path_note = "已手动修改存档文件夹".into();
            }
            _ => {}
        }
    }

    pub(super) fn handle_save_page_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::SAVE_ADD | ids::SAVE_EMPTY_MANUAL => self.open_add_game_modal(ctx),
            ids::SAVE_LIBRARY | ids::SAVE_EMPTY_SCAN => self.open_save_library_modal(ctx),
            ids::SAVE_CLOUD_ACCOUNT => self.open_cloud_login(ctx, None, None),
            ids::SAVE_REFRESH => self.refresh_save_page(ctx),
            ids::SAVE_SORT => {
                self.save_ui.sort = (self.save_ui.sort + 1) % 3;
                self.save_sync_scroll = 0.0;
                ctx.request_repaint();
            }
            ids::SAVE_CLEAR_SEARCH => {
                self.save_ui.query.clear();
                self.save_sync_scroll = 0.0;
                self.native_input.set_text("");
                self.native_input.blur();
                ctx.request_repaint();
            }
            ids::SAVE_RESET_FILTER => {
                self.save_ui.query.clear();
                self.save_ui.filter = 0;
                self.save_sync_scroll = 0.0;
                self.native_input.set_text("");
                self.native_input.blur();
                ctx.request_repaint();
            }
            ids::SAVE_ACTION_PUSH => {
                if let Some(idx) = self.save_selected {
                    self.handle_cloud_action(ctx, idx, SaveCloudAction::Push);
                }
            }
            ids::SAVE_ACTION_PULL => {
                if let Some(idx) = self.save_selected {
                    self.handle_cloud_action(ctx, idx, SaveCloudAction::Pull);
                }
            }
            ids::SAVE_DETAIL_BACK => {
                self.close_save_detail();
                ctx.request_repaint();
            }
            ids::SAVE_DETAIL_EDIT | ids::SAVE_DETAIL_EDIT_INFO => {
                if let Some(idx) = self.save_selected {
                    self.open_edit_game_modal(idx, ctx);
                }
            }
            ids::SAVE_DETAIL_DELETE => {
                if let Some(idx) = self.save_selected {
                    if self.save_ui.detail_delete_armed {
                        self.delete_save_entry(idx, ctx);
                    } else {
                        self.save_ui.detail_delete_armed = true;
                        self.nav.reset_base();
                        self.nav.focus(ids::SAVE_DETAIL_DELETE);
                        ctx.request_repaint();
                    }
                }
            }
            ids::SAVE_DETAIL_OPEN_DIR => {
                if let Some(idx) = self.save_selected {
                    let path = self
                        .save_store
                        .lock()
                        .ok()
                        .and_then(|s| s.entries.get(idx).map(|e| e.path.clone()))
                        .unwrap_or_default();
                    if path.trim().is_empty() || !std::path::Path::new(&path).exists() {
                        self.toast("存档文件夹还不存在", true);
                    } else {
                        let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
                    }
                    ctx.request_repaint();
                }
            }
            ids::SAVE_DETAIL_OPEN_INSTALL => {
                if let Some(idx) = self.save_selected {
                    let path = self
                        .save_store
                        .lock()
                        .ok()
                        .and_then(|s| s.entries.get(idx).map(|e| e.install_dir.clone()))
                        .unwrap_or_default();
                    if path.trim().is_empty() || !std::path::Path::new(&path).exists() {
                        self.toast("安装目录不存在或尚未设置", true);
                    } else {
                        let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
                    }
                    ctx.request_repaint();
                }
            }
            _ => {
                if let Some(f) = ids::save_filter_idx(id) {
                    self.save_ui.filter = f.min(3) as u8;
                    self.save_sync_scroll = 0.0;
                    self.nav.focus(id);
                    ctx.request_repaint();
                } else if let Some(idx) = ids::save_card_idx(id) {
                    // 点击封面卡片进入游戏详情页；上传 / 拉取存档只由用户主动按按钮触发
                    self.open_save_detail(idx, ctx);
                }
            }
        }
    }

    pub(super) fn handle_cloud_login_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::CLOUD_LOGIN_CLOSE => self.close_cloud_login(ctx),
            ids::CLOUD_LOGIN_RETRY => self.restart_cloud_login(ctx),
            _ => {}
        }
    }

    pub(super) fn draw_cloud_login_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some(m) = self.cloud_login.as_ref() else { return };
        let status = m.status.clone();
        let error = m.error.clone();
        let busy = m.busy;
        let scanned = m.scanned;
        let step = m.step;
        let pending = m.pending_sync;
        let qr_tex = m.qr_tex.as_ref().map(|t| t.id());
        let t = if animations_enabled() && self.modal_kind == 12 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card_w = (area.width() - 24.0).clamp(280.0, 332.0);
        let card_h = (area.height() - 20.0).clamp(330.0, 388.0);
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(card_w, card_h),
        );
        let qr_box = (card_w - 92.0).min(170.0).min(card_h - 196.0).max(96.0);
        let qr_top = card.top() + 60.0;
        let qr_center_x = card.center().x;
        let status_y = qr_top + qr_box + 17.0;
        let hint_y = status_y + 17.0;
        let btn_h = 40.0f32;
        let btn_y = card.bottom() - 64.0;
        let btn_gap = 8.0f32;
        let btn_w = (card_w - 32.0 - btn_gap) * 0.5;
        let close_rect = Rect::from_min_size(
            Pos2::new(card.left() + 16.0, btn_y),
            egui::vec2(btn_w, btn_h),
        );
        let retry_rect = Rect::from_min_size(
            Pos2::new(close_rect.right() + btn_gap, btn_y),
            egui::vec2(btn_w, btn_h),
        );
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;

        egui::Area::new(Id::new("cloud_login_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x3AFF_FFF7u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                // 标题 + 右上角关闭
                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 24.0),
                    Align2::LEFT_CENTER,
                    "阿里云盘登录",
                    bold(15.5),
                    TEXT,
                );
                let x_rect = Rect::from_center_size(
                    Pos2::new(card.right() - 26.0, card.top() + 24.0),
                    egui::vec2(30.0, 30.0),
                );
                if icon_button(ui, &p, nav, ids::CLOUD_LOGIN_CLOSE, x_rect, "close", TEXT2, true) {
                    clicks.push(ids::CLOUD_LOGIN_CLOSE);
                }

                // 二维码 / 占位
                let qr_rect = Rect::from_center_size(
                    Pos2::new(qr_center_x, qr_top + qr_box * 0.5),
                    egui::vec2(qr_box, qr_box),
                );
                match qr_tex {
                    Some(tex) => {
                        p.rect_filled(qr_rect, Rounding::same(10.0), Color32::WHITE);
                        let img_rect = qr_rect.shrink(4.0);
                        p.image(
                            tex,
                            img_rect,
                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    None => {
                        p.rect_filled(qr_rect, Rounding::same(10.0), CARD3);
                        p.rect_stroke(qr_rect, Rounding::same(10.0), Stroke::new(1.0_f32, BORDER));
                        if let Some(err) = &error {
                            let g = p.layout(
                                err.clone(),
                                prop(9.6),
                                AMBER,
                                (qr_box - 22.0).max(60.0),
                            );
                            let gh = g.size().y;
                            p.galley(
                                Pos2::new(qr_center_x - g.size().x * 0.5, qr_rect.center().y - gh * 0.5),
                                g,
                                AMBER,
                            );
                        } else {
                            draw_icon(
                                &p,
                                if busy { "clock" } else { "refresh" },
                                Pos2::new(qr_center_x, qr_rect.center().y - 12.0),
                                10.0,
                                TEXT3,
                                1.8,
                            );
                            p.text(
                                Pos2::new(qr_center_x, qr_rect.center().y + 14.0),
                                Align2::CENTER_CENTER,
                                if busy { "正在生成二维码…" } else { "点击「刷新二维码」重试" },
                                prop(10.0),
                                TEXT3,
                            );
                        }
                    }
                }

                // 状态 / 提示
                let (status_col, status_text) = if error.is_some() {
                    (AMBER, status.clone())
                } else if scanned {
                    (GREEN, status.clone())
                } else {
                    (TEXT2, status.clone())
                };
                text_elided(
                    &p,
                    Pos2::new(qr_center_x, status_y),
                    Align2::CENTER_CENTER,
                    &status_text,
                    bold(11.0),
                    status_col,
                    card_w - 32.0,
                );
                let hint = if pending {
                    "登录成功后自动开始云同步"
                } else {
                    "打开阿里云盘 App，在首页右上角「扫一扫」"
                };
                text_elided(
                    &p,
                    Pos2::new(qr_center_x, hint_y),
                    Align2::CENTER_CENTER,
                    hint,
                    prop(9.4),
                    TEXT3,
                    card_w - 32.0,
                );

                // 登录进度条：扫码 -> 手机确认 -> 登录
                if error.is_none() && step > 0 {
                    let bar = Rect::from_center_size(
                        Pos2::new(qr_center_x, hint_y + 18.0),
                        egui::vec2(124.0, 4.0),
                    );
                    p.rect_filled(bar, Rounding::same(2.0), alpha(BORDER_LIGHT, 130));
                    let frac = (step as f32 / 3.0).clamp(0.0, 1.0);
                    let fill_col = if scanned { GREEN } else { BLUE };
                    let fw = (bar.width() * frac).max(4.0);
                    p.rect_filled(
                        Rect::from_min_size(bar.min, egui::vec2(fw, bar.height())),
                        Rounding::same(2.0),
                        fill_col,
                    );
                }

                // 底部按钮
                if button(
                    ui,
                    &p,
                    nav,
                    ids::CLOUD_LOGIN_CLOSE,
                    close_rect,
                    true,
                    BtnKind::Ghost,
                    None,
                    "关闭",
                ) {
                    clicks.push(ids::CLOUD_LOGIN_CLOSE);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::CLOUD_LOGIN_RETRY,
                    retry_rect,
                    !busy,
                    if qr_tex.is_none() { BtnKind::Primary } else { BtnKind::Soft },
                    Some("refresh"),
                    if busy { "生成中…" } else { "刷新二维码" },
                ) {
                    clicks.push(ids::CLOUD_LOGIN_RETRY);
                }

                // 底部说明
                text_elided(
                    &p,
                    Pos2::new(qr_center_x, card.bottom() - 17.0),
                    Align2::CENTER_CENTER,
                    "扫码授权由阿里云盘开放平台提供 · 令牌经 OpenList 公共服务换取 · 存档直传阿里云盘",
                    prop(8.4),
                    TEXT3,
                    card_w - 24.0,
                );
            });

        for cid in clicks {
            self.handle_cloud_login_action(cid, &ctx);
        }
    }

    pub(super) fn draw_save_game_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        if self.save_game_modal.is_none() {
            if !self.save_preview_tex.is_empty() {
                self.save_preview_tex.clear();
            }
            return;
        }
        if let Some(m) = self.save_game_modal.as_ref() {
            if !m.results_open && !self.save_preview_tex.is_empty() {
                self.save_preview_tex.clear();
            }
        }
        let Some(m) = self.save_game_modal.as_ref() else { return };
        if m.library.is_some() {
            self.draw_save_library_modal(ctx, area);
            return;
        }
        let preview_texs: Vec<Option<egui::TextureId>> = self
            .save_preview_tex
            .iter()
            .map(|t| t.as_ref().map(|x| x.id()))
            .collect();
        let gen = m.gen;
        let orig_name = m.name.clone();
        let orig_dir = m.game_dir.clone();
        let orig_path = m.path.clone();
        let mut name_buf = m.name.clone();
        let mut dir_buf = m.game_dir.clone();
        let mut path_buf = m.path.clone();
        let is_edit = m.editing.is_some();
        let error = m.error.clone();
        let ai_busy = m.ai_busy;
        let ai_note = m.ai_note.clone();
        let cover_busy = m.cover_busy;
        let search_busy = m.search_busy;
        let path_note = m.path_note.clone();
        let cover_note = m.cover_note.clone();
        let results_open = m.results_open;
        let results = m.results.clone();
        let modal_cover = m.cover.clone();
        let delete_armed = m.delete_armed;

        let cover_tex = self.save_cover_texture(ctx, &modal_cover);
        let cover_load_err: Option<String> = if cover_tex.is_none() && !modal_cover.trim().is_empty() {
            cover::load_cover_raw(&modal_cover).err()
        } else {
            None
        };
        let ai_ready = !self.settings.ai_base_url.trim().is_empty()
            && !self.settings.ai_model.trim().is_empty()
            && !self.settings.ai_api_key.trim().is_empty();

        let cw = (area.width() - 24.0).max(280.0);
        let base_h = 434.0f32;
        let extra_h = if results_open { MODAL_RESULTS_EXTRA_H } else { 0.0 };
        let card_h = base_h + extra_h;
        let t = if animations_enabled() && self.modal_kind == 11 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let inner_x = card.left() + 16.0;
        let inner_w = cw - 32.0;
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let native = &mut self.native_input;

        egui::Area::new(Id::new("save_game_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x3AFF_FFF6u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));
                p.text(
                    Pos2::new(inner_x, card.top() + 24.0),
                    Align2::LEFT_CENTER,
                    if is_edit { "编辑游戏" } else { "添加游戏" },
                    bold(15.5),
                    TEXT,
                );

                // ---------- 游戏名称（原生输入框） ----------
                let name_rect = Rect::from_min_size(
                    Pos2::new(inner_x, card.top() + 42.0),
                    egui::vec2(inner_w, 42.0),
                );
                draw_modal_native_field(
                    ui,
                    native,
                    &p,
                    FIELD_NAME,
                    name_rect,
                    &mut name_buf,
                    "游戏名称（可选，AI 会自动识别）",
                    32,
                    12.6,
                    true,
                );

                // ---------- 游戏安装文件夹（交给 AI 分析 + 联网搜索） ----------
                let dir_rect = Rect::from_min_size(
                    Pos2::new(inner_x, card.top() + 92.0),
                    egui::vec2((inner_w - 74.0).max(100.0), 40.0),
                );
                draw_modal_native_field(
                    ui,
                    native,
                    &p,
                    FIELD_GAME_DIR,
                    dir_rect,
                    &mut dir_buf,
                    "游戏安装文件夹（例如 ...\\steamapps\\common\\游戏名）",
                    400,
                    10.6,
                    false,
                );
                let dir_b = Rect::from_min_size(
                    Pos2::new(dir_rect.right() + 6.0, dir_rect.top()),
                    egui::vec2(68.0, 40.0),
                );
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_PICK_GAME_DIR,
                    dir_b,
                    !ai_busy,
                    BtnKind::Soft,
                    Some("folder"),
                    "选择",
                ) {
                    clicks.push(ids::SAVE_EDIT_PICK_GAME_DIR);
                }

                // ---------- AI 识别并配置 / 手动选择存档文件夹 ----------
                let btn_y = card.top() + 142.0;
                let gap = 6.0f32;
                let third_w = ((inner_w - gap * 2.0) / 3.0).max(92.0);
                let ai_b = Rect::from_min_size(Pos2::new(inner_x, btn_y), egui::vec2(third_w, 38.0));
                let web_b = Rect::from_min_size(
                    Pos2::new(ai_b.right() + gap, btn_y),
                    egui::vec2(third_w, 38.0),
                );
                let pick_b = Rect::from_min_size(
                    Pos2::new(web_b.right() + gap, btn_y),
                    egui::vec2((inner_w - third_w * 2.0 - gap * 2.0).max(92.0), 38.0),
                );
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_AI,
                    ai_b,
                    !ai_busy,
                    BtnKind::Primary,
                    Some("library"),
                    if ai_busy {
                        "识别中…"
                    } else if is_edit {
                        "识别存档位置"
                    } else {
                        "自动识别并配置"
                    },
                ) {
                    clicks.push(ids::SAVE_EDIT_AI);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_AI_WEB,
                    web_b,
                    !ai_busy,
                    if ai_ready { BtnKind::Soft } else { BtnKind::Ghost },
                    Some("search"),
                    if ai_busy { "搜索中…" } else { "AI 联网搜索" },
                ) {
                    clicks.push(ids::SAVE_EDIT_AI_WEB);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_PICK_FOLDER,
                    pick_b,
                    !ai_busy,
                    BtnKind::Soft,
                    Some("folder"),
                    "选择存档文件夹",
                ) {
                    clicks.push(ids::SAVE_EDIT_PICK_FOLDER);
                }

                // 状态 / 错误 / AI 结果说明
                let note_y = card.top() + 197.0;
                if let Some(err) = &error {
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, err, prop(10.2), RED, inner_w);
                } else if !ai_note.is_empty() {
                    let col = if ai_busy {
                        BLUE
                    } else if ai_note.starts_with("AI 已识别")
                        || ai_note.starts_with("已选择游戏")
                        || ai_note.starts_with("已从社区存档库")
                    {
                        GREEN
                    } else {
                        TEXT2
                    };
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, &ai_note, prop(10.0), col, inner_w);
                } else if !path_note.is_empty() {
                    let col = if path_note.starts_with("已由") || path_note.starts_with("已手动") || path_note.starts_with("已选择") || path_note.starts_with("AI 推荐") {
                        GREEN
                    } else {
                        TEXT3
                    };
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, &path_note, prop(10.0), col, inner_w);
                }

                // ---------- 本机存档文件夹（AI 自动填写 / 手动输入） ----------
                let path_rect = Rect::from_min_size(
                    Pos2::new(inner_x, card.top() + 212.0),
                    egui::vec2(inner_w, 40.0),
                );
                draw_modal_native_field(
                    ui,
                    native,
                    &p,
                    FIELD_PATH,
                    path_rect,
                    &mut path_buf,
                    "本机存档文件夹（AI 自动填写，可手动修改）",
                    400,
                    10.6,
                    false,
                );

                // ---------- 封面：预览 + 自动刮削 / 搜索 / 上传 ----------
                let cover_y = card.top() + 260.0;
                let preview = Rect::from_min_size(Pos2::new(inner_x, cover_y), egui::vec2(112.0, 63.0));
                p.rect(preview, Rounding::same(8.0), CARD3, Stroke::new(1.0_f32, BORDER));
                if let Some(tex) = cover_tex {
                    p.image(
                        tex,
                        preview,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    draw_icon(&p, "image", preview.center(), 11.0, alpha(TEXT3, 190), 1.6);
                }
                let right_x = preview.right() + 10.0;
                let right_w = (inner_x + inner_w - right_x).max(80.0);
                let rw = (right_w - 6.0) * 0.5;
                let scrape_b = Rect::from_min_size(Pos2::new(right_x, cover_y), egui::vec2(rw, 31.0));
                let search_b = Rect::from_min_size(Pos2::new(scrape_b.right() + 6.0, cover_y), egui::vec2(rw, 31.0));
                let upload_b = Rect::from_min_size(Pos2::new(right_x, cover_y + 37.0), egui::vec2(right_w, 31.0));
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_COVER_SCRAPE,
                    scrape_b,
                    !cover_busy && !search_busy && !ai_busy,
                    BtnKind::Soft,
                    Some("refresh"),
                    if cover_busy { "处理中" } else { "自动刮削" },
                ) {
                    clicks.push(ids::SAVE_EDIT_COVER_SCRAPE);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_COVER_SEARCH,
                    search_b,
                    !cover_busy && !search_busy && !ai_busy,
                    BtnKind::Soft,
                    Some("search"),
                    if search_busy { "搜索中" } else { "搜索封面" },
                ) {
                    clicks.push(ids::SAVE_EDIT_COVER_SEARCH);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_COVER_UPLOAD,
                    upload_b,
                    !cover_busy && !ai_busy,
                    BtnKind::Ghost,
                    Some("image"),
                    "上传封面",
                ) {
                    clicks.push(ids::SAVE_EDIT_COVER_UPLOAD);
                }

                // 封面状态行
                let cover_note_y = card.top() + 334.0;
                if !cover_note.is_empty() {
                    let col = if cover_note.starts_with("正在") { BLUE } else { TEXT3 };
                    text_elided(&p, Pos2::new(inner_x, cover_note_y), Align2::LEFT_CENTER, &cover_note, prop(10.2), col, inner_w);
                } else if let Some(err) = &cover_load_err {
                    text_elided(
                        &p,
                        Pos2::new(inner_x, cover_note_y),
                        Align2::LEFT_CENTER,
                        &format!("封面显示失败：{err}"),
                        prop(10.2),
                        AMBER,
                        inner_w,
                    );
                } else if !modal_cover.is_empty() && !cover_busy {
                    text_elided(
                        &p,
                        Pos2::new(inner_x, cover_note_y),
                        Align2::LEFT_CENTER,
                        "已设置封面",
                        prop(10.2),
                        TEXT3,
                        inner_w,
                    );
                }

                // ---------- 封面搜索结果（最多 3 条） ----------
                if results_open {
                    let res_y = card.top() + 356.0;
                    p.text(
                        Pos2::new(inner_x, res_y + 9.0),
                        Align2::LEFT_CENTER,
                        "选择封面",
                        bold(11.5),
                        TEXT2,
                    );
                    let close_r = Rect::from_min_size(
                        Pos2::new(inner_x + inner_w - 48.0, res_y - 3.0),
                        egui::vec2(48.0, 24.0),
                    );
                    if button(ui, &p, nav, ids::SAVE_EDIT_COVER_BACK, close_r, true, BtnKind::Ghost, None, "收起") {
                        clicks.push(ids::SAVE_EDIT_COVER_BACK);
                    }
                    const RES_ROW_H: f32 = 56.0;
                    const RES_GAP: f32 = 6.0;
                    for (j, item) in results.iter().enumerate() {
                        let rr = Rect::from_min_size(
                            Pos2::new(inner_x, res_y + 24.0 + j as f32 * (RES_ROW_H + RES_GAP)),
                            egui::vec2(inner_w, RES_ROW_H),
                        );
                        let rid = ids::save_cover_result_id(j);
                        let resp = ui.interact(rr, Id::new(rid), Sense::click());
                        let focused = nav.register(rid, rr);
                        let hovered = resp.hovered();
                        let hover_t = anim_bool(ui.ctx(), Id::new(("save_cover_res_hover", rid)), hovered, 0.10);
                        let sel_t = anim_bool(ui.ctx(), Id::new(("save_cover_res_focus", rid)), focused, 0.12);
                        let border = mix(mix(BORDER, BORDER_LIGHT, hover_t), BLUE, 0.8 * sel_t);
                        p.rect(
                            rr,
                            Rounding::same(10.0),
                            mix(CARD2, CARD_HOVER, hover_t),
                            Stroke::new(1.0_f32, border),
                        );
                        // 16:9 封面预览缩略图（80×45）
                        let th = Rect::from_min_size(
                            Pos2::new(rr.left() + 6.0, rr.center().y - 22.5),
                            egui::vec2(80.0, 45.0),
                        );
                        p.rect_filled(th, Rounding::same(6.0), CARD3);
                        if let Some(Some(tid)) = preview_texs.get(j) {
                            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                            let clipped_p = p.with_clip_rect(th.intersect(rr));
                            clipped_p.image(*tid, th, uv, Color32::WHITE);
                        } else {
                            draw_icon(&p, "image", th.center(), 8.0, alpha(TEXT3, 170), 1.5);
                        }
                        p.rect_stroke(th, Rounding::same(6.0), Stroke::new(1.0_f32, alpha(BORDER, 220)));
                        let tx = th.right() + 10.0;
                        let max_w = (rr.right() - 24.0 - tx).max(40.0);
                        text_elided(
                            &p,
                            Pos2::new(tx, rr.center().y - 9.0),
                            Align2::LEFT_CENTER,
                            &item.name,
                            bold(11.2),
                            TEXT,
                            max_w,
                        );
                        let src = if item.source.trim().is_empty() {
                            "网络"
                        } else {
                            item.source.as_str()
                        };
                        text_elided(
                            &p,
                            Pos2::new(tx, rr.center().y + 10.0),
                            Align2::LEFT_CENTER,
                            src,
                            prop(9.2),
                            TEXT3,
                            max_w,
                        );
                        draw_icon(
                            &p,
                            "chevron_right",
                            Pos2::new(rr.right() - 13.0, rr.center().y),
                            4.4,
                            alpha(TEXT3, 200),
                            1.5,
                        );
                        if resp.clicked() {
                            nav.focus(rid);
                            clicks.push(rid);
                        }
                        focus_ring(ui, &p, rid, rr, 10.0, focused);
                    }
                }

                // ---------- 底部按钮 ----------
                let act_y = card.top() + card_h - 52.0;
                let (cancel_b, save_b) = if is_edit {
                    let del_w = 96.0f32;
                    let del_b = Rect::from_min_size(
                        Pos2::new(inner_x, act_y),
                        egui::vec2(del_w, 40.0),
                    );
                    if button(
                        ui,
                        &p,
                        nav,
                        ids::SAVE_EDIT_DELETE,
                        del_b,
                        true,
                        if delete_armed { BtnKind::Danger } else { BtnKind::Ghost },
                        Some("trash"),
                        if delete_armed { "确认删除" } else { "删除" },
                    ) {
                        clicks.push(ids::SAVE_EDIT_DELETE);
                    }
                    let gap2 = 8.0f32;
                    let aw = ((inner_w - del_w - gap2 * 2.0) * 0.5).max(40.0);
                    let cb = Rect::from_min_size(
                        Pos2::new(del_b.right() + gap2, act_y),
                        egui::vec2(aw, 40.0),
                    );
                    let sb = Rect::from_min_size(
                        Pos2::new(cb.right() + gap2, act_y),
                        egui::vec2(aw, 40.0),
                    );
                    (cb, sb)
                } else {
                    let aw = (inner_w - 8.0) * 0.5;
                    let cb = Rect::from_min_size(Pos2::new(inner_x, act_y), egui::vec2(aw, 40.0));
                    let sb = Rect::from_min_size(Pos2::new(cb.right() + 8.0, act_y), egui::vec2(aw, 40.0));
                    (cb, sb)
                };
                if button(ui, &p, nav, ids::SAVE_EDIT_CANCEL, cancel_b, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::SAVE_EDIT_CANCEL);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_SAVE,
                    save_b,
                    !ai_busy,
                    BtnKind::Primary,
                    Some("check"),
                    "保存",
                ) {
                    clicks.push(ids::SAVE_EDIT_SAVE);
                }
            });

        // 写回输入框并检测名称 / 安装文件夹 / 路径修改
        let now = Instant::now();
        let mut auto_cover: Option<(String, Option<String>)> = None;
        let mut bump_gen = false;
        if let Some(m) = self.save_game_modal.as_mut() {
            if gen != m.gen {
                return;
            }
            let name_changed = name_buf != orig_name;
            let dir_changed = dir_buf != orig_dir;
            if name_changed || dir_changed {
                if name_changed {
                    let had_async = m.cover_busy || m.search_busy || m.ai_busy || m.results_open;
                    m.name = name_buf;
                    m.name_edit_at = Some(now);
                    m.auto_done_for.clear();
                    m.appid = None;
                    m.error = None;
                    m.ai_note.clear();
                    m.delete_armed = false;
                    if had_async {
                        // 名称变了：用新的会话代号作废旧的后台结果，避免把上一个游戏的封面 / AI 结果填进来
                        bump_gen = true;
                        m.cover_busy = false;
                        m.search_busy = false;
                        m.ai_busy = false;
                        m.results_open = false;
                        m.results.clear();
                        m.path_note.clear();
                        m.cover_note.clear();
                    }
                }
                if dir_changed {
                    m.game_dir = dir_buf;
                    m.error = None;
                    if m.ai_busy {
                        bump_gen = true;
                        m.ai_busy = false;
                        m.ai_note.clear();
                    } else if !m.ai_note.starts_with("AI 已识别") {
                        m.ai_note.clear();
                    }
                }
            }
            if path_buf != orig_path {
                m.path = path_buf;
                m.error = None;
                m.path_note = "已手动修改存档文件夹".into();
            }
            m.focus_pending = false;
            let key = title_key(&m.name);
            if !key.is_empty()
                && key != m.auto_done_for
                && m.cover.trim().is_empty()
                && !m.cover_busy
                && !m.search_busy
                && !m.ai_busy
            {
                if let Some(at) = m.name_edit_at {
                    if at.elapsed() >= Duration::from_millis(800) {
                        m.auto_done_for = key;
                        auto_cover = Some((m.name.trim().to_string(), m.appid.clone()));
                    }
                }
            }
        }
        if bump_gen {
            self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
            if let Some(m) = self.save_game_modal.as_mut() {
                m.gen = self.save_bg_seq;
            }
            if self
                .nav
                .current()
                .map(|c| ids::save_cover_result_idx(c).is_some() || c == ids::SAVE_EDIT_COVER_BACK)
                .unwrap_or(false)
            {
                self.nav.focus(ids::SAVE_EDIT_SAVE);
            }
        }
        // 名称停顿 800ms 且没有封面时后台自动刮削（不覆盖已有封面 / 不触发任何存档扫描）
        if let Some((name, appid)) = auto_cover {
            if !name.is_empty() {
                if let Some(m) = self.save_game_modal.as_mut() {
                    if m.cover.trim().is_empty() && !m.cover_busy && !m.ai_busy {
                        m.cover_busy = true;
                        m.cover_note = "正在刮削封面…".into();
                    }
                }
                let gen2 = self.save_game_modal.as_ref().map(|m| m.gen).unwrap_or(0);
                let busy = self.save_game_modal.as_ref().map(|m| m.cover_busy).unwrap_or(false);
                if busy {
                    self.spawn_save_job(ctx, move || {
                        let result = cover::scrape_cover(&name, appid.as_deref(), None);
                        SaveBgMsg::Cover { gen: gen2, result }
                    });
                }
            }
        }
        for cid in clicks {
            self.handle_save_modal_action(cid, ctx);
        }
    }    /// 「游戏库」弹窗：自动扫描本机平台游戏库 + 自定义文件夹 / 文件，多选后批量导入。
    pub(super) fn draw_save_library_modal(&mut self, ctx: &Context, area: Rect) {
        let (busy, note, error, items, mut scroll) = {
            let Some(m) = self.save_game_modal.as_ref() else {
                return;
            };
            let Some(lib) = m.library.as_ref() else {
                return;
            };
            (
                lib.busy,
                lib.note.clone(),
                lib.error.clone(),
                lib.items.clone(),
                lib.scroll,
            )
        };
        let custom_paths = self.settings.save_library_paths.clone();
        let anim = animations_enabled();
        let cw = (area.width() - 24.0).max(300.0);
        let card_h = (area.height() - 64.0).clamp(360.0, 700.0);
        let t = if anim && self.modal_kind == 11 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let inner_x = card.left() + 14.0;
        let inner_w = cw - 28.0;
        let close_r = Rect::from_min_size(
            Pos2::new(card.right() - 44.0, card.top() + 10.0),
            egui::vec2(32.0, 32.0),
        );
        let btn_y = card.top() + 64.0;
        let btn_h = 38.0f32;
        let gap = 6.0f32;
        let rescan_w = 42.0f32;
        let bw = ((inner_w - gap * 2.0 - rescan_w) * 0.5).max(86.0);
        let folder_r = Rect::from_min_size(Pos2::new(inner_x, btn_y), egui::vec2(bw, btn_h));
        let file_r = Rect::from_min_size(Pos2::new(folder_r.right() + gap, btn_y), egui::vec2(bw, btn_h));
        let rescan_r = Rect::from_min_size(
            Pos2::new(file_r.right() + gap, btn_y),
            egui::vec2(rescan_w, btn_h),
        );
        let src_y = card.top() + 113.0;
        let list_head_y = card.top() + 148.0;
        let list_top = card.top() + 174.0;
        let list_bottom = card.bottom() - 58.0;
        let act_y = card.bottom() - 50.0;
        let view = Rect::from_min_max(
            Pos2::new(inner_x, list_top),
            Pos2::new(inner_x + inner_w - 10.0, list_bottom.max(list_top + 40.0)),
        );
        let track = Rect::from_min_max(
            Pos2::new(inner_x + inner_w - 8.0, list_top),
            Pos2::new(inner_x + inner_w, list_bottom.max(list_top + 40.0)),
        );
        let sel_count = items
            .iter()
            .filter(|i| i.checked && !i.already_added && !i.save_path.trim().is_empty())
            .count();
        let selectable: Vec<bool> = items
            .iter()
            .filter(|i| !i.already_added && !i.save_path.trim().is_empty())
            .map(|i| i.checked)
            .collect();
        let all_checked = !selectable.is_empty() && selectable.iter().all(|x| *x);

        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let list_scroll = &mut self.list_scroll;
        egui::Area::new(Id::new("save_library_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x3AFF_FFF7u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));
                p.text(
                    Pos2::new(inner_x, card.top() + 25.0),
                    Align2::LEFT_CENTER,
                    "游戏库",
                    bold(15.2),
                    TEXT,
                );
                text_elided(
                    &p,
                    Pos2::new(inner_x, card.top() + 45.0),
                    Align2::LEFT_CENTER,
                    &note,
                    prop(9.3),
                    TEXT2,
                    inner_w - 42.0,
                );
                // 关闭
                {
                    let resp = ui.interact(close_r, Id::new(ids::LIB_CLOSE), Sense::click());
                    let focused = nav.register(ids::LIB_CLOSE, close_r);
                    let hover_t = anim_bool(ui.ctx(), Id::new("lib_close_hover"), resp.hovered(), 0.08);
                    if hover_t > 0.01 {
                        p.rect_filled(close_r, Rounding::same(9.0), mix(Color32::TRANSPARENT, CARD_HOVER, hover_t));
                        p.rect(
                            close_r,
                            Rounding::same(9.0),
                            Color32::TRANSPARENT,
                            Stroke::new(1.0_f32, alpha(BORDER_LIGHT, (170.0 * hover_t) as u8)),
                        );
                    }
                    draw_icon(&p, "close", close_r.center(), 6.4, mix(TEXT2, TEXT, hover_t), 1.9);
                    if resp.clicked() {
                        nav.focus(ids::LIB_CLOSE);
                        clicks.push(ids::LIB_CLOSE);
                    }
                    focus_ring(ui, &p, ids::LIB_CLOSE, close_r, 9.0, focused);
                }
                // 操作按钮
                if button(ui, &p, nav, ids::LIB_PICK_FOLDER, folder_r, true, BtnKind::Soft, Some("folder"), "添加文件夹") {
                    clicks.push(ids::LIB_PICK_FOLDER);
                }
                if button(ui, &p, nav, ids::LIB_PICK_FILE, file_r, true, BtnKind::Soft, Some("plus"), "添加游戏文件") {
                    clicks.push(ids::LIB_PICK_FILE);
                }
                if button(ui, &p, nav, ids::LIB_RESCAN, rescan_r, !busy, BtnKind::Ghost, Some("refresh"), "") {
                    clicks.push(ids::LIB_RESCAN);
                }
                // 自定义来源 / 错误提示
                if !custom_paths.is_empty() {
                    let clear_r = Rect::from_min_size(
                        Pos2::new(inner_x + inner_w - 52.0, src_y - 12.0),
                        egui::vec2(52.0, 24.0),
                    );
                    let resp = ui.interact(clear_r, Id::new(ids::LIB_CLEAR_CUSTOM), Sense::click());
                    let focused = nav.register(ids::LIB_CLEAR_CUSTOM, clear_r);
                    let hover_t = anim_bool(ui.ctx(), Id::new("lib_clear_hover"), resp.hovered(), 0.08);
                    p.rect_filled(clear_r, Rounding::same(7.0), mix(CARD2, CARD_HOVER, hover_t));
                    p.text(
                        clear_r.center(),
                        Align2::CENTER_CENTER,
                        "清空",
                        prop(9.2),
                        mix(TEXT3, TEXT, hover_t),
                    );
                    if resp.clicked() {
                        nav.focus(ids::LIB_CLEAR_CUSTOM);
                        clicks.push(ids::LIB_CLEAR_CUSTOM);
                    }
                    focus_ring(ui, &p, ids::LIB_CLEAR_CUSTOM, clear_r, 7.0, focused);
                    let first = custom_paths.first().cloned().unwrap_or_default();
                    let label = if custom_paths.len() == 1 {
                        format!("自定义来源：{}", first)
                    } else {
                        format!("自定义来源 {} 个：{} …", custom_paths.len(), first)
                    };
                    text_elided(
                        &p,
                        Pos2::new(inner_x, src_y),
                        Align2::LEFT_CENTER,
                        &label,
                        prop(9.2),
                        TEXT2,
                        inner_w - 58.0,
                    );
                } else {
                    text_elided(
                        &p,
                        Pos2::new(inner_x, src_y),
                        Align2::LEFT_CENTER,
                        "自动扫描 Steam / Epic / GOG / Xbox / Ubisoft · 可手动添加文件夹或 .exe / .acf 文件",
                        prop(9.2),
                        TEXT3,
                        inner_w,
                    );
                }
                if let Some(err) = error.as_ref() {
                    text_elided(
                        &p,
                        Pos2::new(inner_x, card.top() + 131.0),
                        Align2::LEFT_CENTER,
                        err,
                        prop(9.2),
                        AMBER,
                        inner_w,
                    );
                }
                // 列表标题 + 全选
                p.text(
                    Pos2::new(inner_x, list_head_y),
                    Align2::LEFT_CENTER,
                    "选择要导入的游戏",
                    bold(11.4),
                    TEXT,
                );
                {
                    let toggle_r = Rect::from_min_size(
                        Pos2::new(inner_x + inner_w - 66.0, list_head_y - 12.0),
                        egui::vec2(66.0, 24.0),
                    );
                    let can_toggle = !selectable.is_empty();
                    let resp = ui.interact(
                        toggle_r,
                        Id::new(ids::LIB_TOGGLE_ALL),
                        if can_toggle { Sense::click() } else { Sense::hover() },
                    );
                    let focused = nav.register(ids::LIB_TOGGLE_ALL, toggle_r);
                    let hover_t = anim_bool(ui.ctx(), Id::new("lib_all_hover"), can_toggle && resp.hovered(), 0.08);
                    p.rect_filled(toggle_r, Rounding::same(7.0), mix(CARD2, CARD_HOVER, hover_t));
                    p.rect(
                        toggle_r,
                        Rounding::same(7.0),
                        Color32::TRANSPARENT,
                        Stroke::new(1.0_f32, alpha(BORDER, 200)),
                    );
                    p.text(
                        toggle_r.center(),
                        Align2::CENTER_CENTER,
                        if all_checked { "取消全选" } else { "全选" },
                        prop(9.0),
                        if can_toggle { mix(TEXT2, TEXT, hover_t) } else { alpha(TEXT3, 140) },
                    );
                    if can_toggle && resp.clicked() {
                        nav.focus(ids::LIB_TOGGLE_ALL);
                        clicks.push(ids::LIB_TOGGLE_ALL);
                    }
                    focus_ring(ui, &p, ids::LIB_TOGGLE_ALL, toggle_r, 7.0, focused);
                    text_elided(
                        &p,
                        Pos2::new(toggle_r.left() - 8.0, list_head_y),
                        Align2::RIGHT_CENTER,
                        &format!("已选 {} / 共 {}", sel_count, items.len()),
                        prop(9.2),
                        TEXT3,
                        (toggle_r.left() - 8.0 - inner_x - 120.0).max(40.0),
                    );
                }

                // 列表
                const ROW_H: f32 = 60.0;
                const ROW_GAP: f32 = 6.0;
                let stride = ROW_H + ROW_GAP;
                let view_h = view.height();
                let total_h = (items.len() as f32 * stride - ROW_GAP).max(0.0);
                let max_scroll = (total_h - view_h).max(0.0);
                if list_scroll.focus_changed(SCROLL_LIBRARY, nav.current()) {
                    if let Some(idx) = nav.current().and_then(ids::lib_item_idx) {
                        let top = idx as f32 * stride;
                        if top < scroll {
                            scroll = top;
                        } else if top + ROW_H > scroll + view_h {
                            scroll = top + ROW_H - view_h;
                        }
                    }
                }
                scroll_begin(
                    ui,
                    list_scroll,
                    SCROLL_LIBRARY,
                    view,
                    track,
                    &mut scroll,
                    view_h,
                    total_h,
                    !items.is_empty(),
                );
                scroll = scroll.clamp(0.0, max_scroll);
                let blocked_scroll = list_scroll.click_blocked(SCROLL_LIBRARY);
                if items.is_empty() {
                    let cx = view.center().x;
                    let cy = view.center().y - 6.0;
                    let ic = Rect::from_center_size(Pos2::new(cx, cy - 26.0), egui::vec2(52.0, 52.0));
                    p.rect_filled(ic, Rounding::same(14.0), BLUE_BG);
                    draw_icon(&p, "library", ic.center(), 11.0, BLUE, 1.8);
                    p.text(
                        Pos2::new(cx, cy + 20.0),
                        Align2::CENTER_CENTER,
                        if busy { "正在扫描游戏库…" } else { "还没有发现游戏" },
                        bold(12.0),
                        TEXT2,
                    );
                    p.text(
                        Pos2::new(cx, cy + 40.0),
                        Align2::CENTER_CENTER,
                        if busy {
                            "首次扫描会匹配社区存档位置，请稍候"
                        } else {
                            "可添加游戏文件夹或游戏文件（如 .exe / appmanifest.acf）"
                        },
                        prop(9.2),
                        TEXT3,
                    );
                } else {
                    let clip = ui.clip_rect().intersect(view);
                    let cp = p.with_clip_rect(clip);
                    for (idx, it) in items.iter().enumerate() {
                        let row = Rect::from_min_size(
                            Pos2::new(view.left(), view.top() + idx as f32 * stride - scroll),
                            egui::vec2(view.width(), ROW_H),
                        );
                        if row.bottom() < view.top() - 2.0 || row.top() > view.bottom() + 2.0 {
                            continue;
                        }
                        let rid = ids::lib_item_id(idx);
                        let resp = ui.interact(row, Id::new(rid), Sense::click());
                        let focused = nav.register(rid, row);
                        let hovered = resp.hovered() && !blocked_scroll;
                        let hover_t = anim_bool(ui.ctx(), Id::new(("lib_row_h", rid)), hovered, 0.08);
                        let has_path = !it.save_path.trim().is_empty();
                        let selectable = !it.already_added && has_path;
                        let fill = if it.already_added {
                            mix(CARD, CARD2, 0.4)
                        } else if it.checked {
                            mix(CARD2, ROG_RED_BG, 0.42 + 0.12 * hover_t)
                        } else {
                            mix(CARD2, CARD_HOVER, hover_t)
                        };
                        let border = if it.already_added {
                            alpha(BORDER, 150)
                        } else if it.checked {
                            alpha(ROG_RED_BRIGHT, 190)
                        } else if !has_path {
                            alpha(AMBER, 120 + (60.0 * hover_t) as u8)
                        } else {
                            mix(BORDER, BORDER_LIGHT, hover_t)
                        };
                        cp.rect(row, Rounding::same(10.0), fill, Stroke::new(1.0_f32, border));
                        // 勾选框 / 手动配置提示
                        let cb = Rect::from_min_size(
                            Pos2::new(row.left() + 11.0, row.center().y - 10.0),
                            egui::vec2(20.0, 20.0),
                        );
                        if it.already_added {
                            cp.rect(cb, Rounding::same(6.0), GREEN_BG, Stroke::new(1.0_f32, alpha(GREEN, 170)));
                            draw_icon(&cp, "check", cb.center(), 4.6, GREEN, 1.8);
                        } else if !has_path {
                            cp.rect(cb, Rounding::same(6.0), AMBER_BG, Stroke::new(1.0_f32, alpha(AMBER, 190)));
                            draw_icon(&cp, "edit", cb.center(), 5.0, AMBER, 1.6);
                        } else if it.checked {
                            cp.rect(cb, Rounding::same(6.0), ROG_RED, Stroke::new(1.0_f32, ROG_RED_BRIGHT));
                            draw_icon(&cp, "check", cb.center(), 4.8, Color32::WHITE, 1.9);
                        } else {
                            cp.rect(cb, Rounding::same(6.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                        }
                        let tx = cb.right() + 9.0;
                        // 已添加标记
                        let mut right_limit = row.right() - 10.0;
                        if it.already_added {
                            text_elided(
                                &cp,
                                Pos2::new(row.right() - 10.0, row.top() + 19.0),
                                Align2::RIGHT_CENTER,
                                "已添加",
                                bold(8.6),
                                GREEN,
                                48.0,
                            );
                            right_limit -= 46.0;
                        } else if it.community_used {
                            text_elided(
                                &cp,
                                Pos2::new(row.right() - 10.0, row.top() + 19.0),
                                Align2::RIGHT_CENTER,
                                "社区库",
                                bold(8.4),
                                BLUE,
                                44.0,
                            );
                            right_limit -= 42.0;
                        }
                        // 平台标签
                        let (pcol, pbg) = platform_color(&it.platform);
                        let plat_label = it.platform.as_str();
                        let pgal = cp.layout_no_wrap(plat_label.to_string(), bold(8.2), pcol);
                        let pw = (pgal.size().x + 12.0).min(62.0);
                        let badge = Rect::from_min_size(
                            Pos2::new(tx, row.top() + 10.0),
                            egui::vec2(pw, 17.0),
                        );
                        cp.rect(badge, Rounding::same(5.0), pbg, Stroke::new(1.0_f32, alpha(pcol, 90)));
                        cp.text(badge.center() + egui::vec2(0.0, 0.3), Align2::CENTER_CENTER, plat_label, bold(8.2), pcol);
                        let name_x = badge.right() + 6.0;
                        text_elided(
                            &cp,
                            Pos2::new(name_x, row.top() + 19.0),
                            Align2::LEFT_CENTER,
                            &it.name,
                            bold(11.0),
                            if it.already_added { TEXT2 } else { TEXT },
                            (right_limit - name_x).max(40.0),
                        );
                        // 第二行：存档位置 / 手动配置提示
                        if !has_path {
                            text_elided(
                                &cp,
                                Pos2::new(tx, row.top() + 41.0),
                                Align2::LEFT_CENTER,
                                "未找到存档位置 · 点击手动配置（AI 识别 / 选择文件夹）",
                                prop(9.0),
                                AMBER,
                                (row.right() - 10.0 - tx).max(40.0),
                            );
                        } else {
                            let status = if it.path_exists { "本机已有" } else { "将创建" };
                            let scol = if it.path_exists { GREEN } else { BLUE };
                            let status_w = 46.0;
                            text_elided(
                                &cp,
                                Pos2::new(row.right() - 10.0, row.top() + 41.0),
                                Align2::RIGHT_CENTER,
                                status,
                                bold(8.4),
                                scol,
                                status_w,
                            );
                            cp.circle_filled(
                                Pos2::new(row.right() - 10.0 - status_w - 5.0, row.top() + 41.0),
                                2.2,
                                scol,
                            );
                            let path_label = format!("存档：{}", it.save_path);
                            text_elided(
                                &cp,
                                Pos2::new(tx, row.top() + 41.0),
                                Align2::LEFT_CENTER,
                                &path_label,
                                prop(8.9),
                                TEXT3,
                                (row.right() - 10.0 - status_w - 18.0 - tx).max(40.0),
                            );
                        }
                        if resp.clicked() && !blocked_scroll {
                            let _ = selectable;
                            nav.focus(rid);
                            clicks.push(rid);
                        }
                        focus_ring(ui, &cp, rid, row, 10.0, focused);
                    }
                    scroll_draw(&p, list_scroll, SCROLL_LIBRARY, track, scroll, view_h, total_h);
                }

                // 底部按钮
                let cancel_w = (inner_w * 0.34).max(72.0);
                let cancel_r = Rect::from_min_size(Pos2::new(inner_x, act_y), egui::vec2(cancel_w, 40.0));
                let import_r = Rect::from_min_size(
                    Pos2::new(cancel_r.right() + 8.0, act_y),
                    egui::vec2((inner_w - cancel_w - 8.0).max(80.0), 40.0),
                );
                if button(ui, &p, nav, ids::LIB_CLOSE, cancel_r, true, BtnKind::Ghost, None, "关闭") {
                    clicks.push(ids::LIB_CLOSE);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::LIB_IMPORT,
                    import_r,
                    !busy && sel_count > 0,
                    BtnKind::Primary,
                    Some("download"),
                    &format!("导入所选 ({})", sel_count),
                ) {
                    clicks.push(ids::LIB_IMPORT);
                }
            });

        if let Some(lib) = self
            .save_game_modal
            .as_mut()
            .and_then(|m| m.library.as_mut())
        {
            lib.scroll = scroll;
        }
        for cid in clicks {
            self.handle_save_modal_action(cid, ctx);
        }
    }
}

/// 弹窗内的自绘原生输入框：非编辑态用 egui 画统一深色外观；点击后由原生 Win32 EDIT 接管输入。
#[allow(clippy::too_many_arguments)]
fn draw_modal_native_field(
    ui: &mut Ui,
    native: &mut native_input::NativeInput,
    p: &Painter,
    id: u64,
    rect: Rect,
    value: &mut String,
    hint: &str,
    max_chars: usize,
    font_size: f32,
    name_style: bool,
) {
    p.rect(
        rect,
        Rounding::same(10.0),
        CARD3,
        Stroke::new(1.0_f32, BORDER_LIGHT),
    );
    let editing = native.field(
        ui,
        id,
        rect,
        value,
        hint,
        native_input::FieldOpts::normal(max_chars, font_size),
    );
    if editing {
        p.rect(
            rect,
            Rounding::same(10.0),
            Color32::TRANSPARENT,
            Stroke::new(1.4_f32, BLUE),
        );
    } else {
        let inner = Rect::from_min_max(
            Pos2::new(rect.left() + 12.0, rect.top() + 1.0),
            Pos2::new(rect.right() - 12.0, rect.bottom() - 1.0),
        );
        native_input::paint_field_text(
            p,
            inner,
            value,
            hint,
            false,
            if name_style { prop(font_size) } else { prop(font_size) },
            TEXT,
            TEXT3,
        );
    }
}
