//! 「存档」独立标签页：游戏存档列表（封面 / 名称 / 路径 / 勾选记忆）+ 局域网一键手动同步。
//! 添加 / 编辑游戏弹窗：可选游戏安装文件夹交给 AI（OpenAI 兼容接口 + 联网搜索）自动识别存档位置、
//! 下载封面并协调局域网其它电脑完成配置；同时保留手动填写名称、手动选择存档文件夹、搜索/上传封面。
//! 输入框使用原生 Win32 EDIT 浮层（见 native_input.rs），掌机触摸 / 输入法 / 物理键盘均可正常输入。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::cover;
use crate::sync::{self, SaveEntry, SaveKind};
use egui::{Align2, Color32, Id, Order, Painter, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::fs;
use std::time::{Duration, Instant};

const TOP_BAR_H: f32 = 46.0;
const SYNC_BTN_H: f32 = 50.0;
const CARD_H: f32 = 152.0;
const CARD_GAP: f32 = 8.0;
const COVER_H: f32 = 96.0;
const MODAL_RESULTS_EXTRA_H: f32 = 144.0;

// 原生输入框 ID（全局唯一）：名称 / 游戏安装文件夹 / 本机存档文件夹
const FIELD_NAME: u64 = 0x5F00_0001;
const FIELD_GAME_DIR: u64 = 0x5F00_0002;
const FIELD_PATH: u64 = 0x5F00_0003;

fn cover_key(appid: &str, name: &str) -> String {
    let a = sync::sanitize_appid(appid);
    if a.is_empty() {
        format!("n:{}", norm_name(name))
    } else {
        format!("a:{}", a)
    }
}

/// 存档页后台任务（对端清单 / 列表封面 / 加入对方游戏）。
pub(crate) enum SaveAutoMsg {
    Remote {
        gen: u64,
        peer_id: String,
        result: Result<Vec<sync::RemoteSaveInfo>, String>,
    },
    Cover {
        appid: String,
        name: String,
        result: Result<String, String>,
    },
    Join {
        remote: sync::RemoteSaveInfo,
        result: Option<String>,
    },
    Cloud {
        result: Result<crate::cloud::CloudSyncSummary, String>,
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
    Ai {
        gen: u64,
        result: Result<crate::ai::AiSaveResult, String>,
        lan: Vec<sync::ConfigPushResult>,
    },
}

enum CoverJobMode {
    Scrape,
    AppId(String),
    Local(String),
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
}

/// 添加 / 编辑游戏弹窗内可被手柄方向键选中的控件（屏蔽背后的页面控件）。
pub(crate) fn is_save_modal_item(id: u64) -> bool {
    matches!(
        id,
        ids::SAVE_EDIT_CANCEL
            | ids::SAVE_EDIT_SAVE
            | ids::SAVE_EDIT_AI
            | ids::SAVE_EDIT_PICK_GAME_DIR
            | ids::SAVE_EDIT_PICK_FOLDER
            | ids::SAVE_EDIT_COVER_SCRAPE
            | ids::SAVE_EDIT_COVER_SEARCH
            | ids::SAVE_EDIT_COVER_UPLOAD
            | ids::SAVE_EDIT_COVER_BACK
            | ids::SAVE_EDIT_DELETE
    ) || ids::save_cover_result_idx(id).is_some()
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

fn local_sync_status(
    e: &SaveEntry,
    remotes: &[sync::RemoteSaveInfo],
    has_peer: bool,
    remote_ok: bool,
) -> (&'static str, Color32) {
    if has_peer && remote_ok {
        if let Some(r) = remotes
            .iter()
            .find(|r| sync::same_game(&e.appid, &e.name, &r.appid, &r.name))
        {
            if !e.sync {
                return if r.sync {
                    ("已配对 · 未勾选", TEXT3)
                } else {
                    ("双方未勾选", TEXT3)
                };
            }
            if !r.sync {
                return ("对方未勾选", AMBER);
            }
            return ("可同步", GREEN);
        }
        if !e.sync {
            return ("未勾选", TEXT3);
        }
        return if r_token_ok(e) {
            ("对方将自动添加", BLUE)
        } else {
            ("对方未添加", AMBER)
        };
    }
    if e.sync {
        ("已勾选", BLUE)
    } else {
        ("未勾选", TEXT3)
    }
}

fn r_token_ok(e: &SaveEntry) -> bool {
    sync::to_token_path(&e.path).is_some()
}

fn save_card_index_for_focus(
    id: u64,
    local_len: usize,
    remote_only: &[(usize, &sync::RemoteSaveInfo)],
) -> Option<usize> {
    if let Some(i) = ids::save_toggle_idx(id).or_else(|| ids::save_row_edit_idx(id)) {
        return Some(i);
    }
    if let Some(ridx) = ids::save_remote_join_idx(id) {
        if let Some(pos) = remote_only.iter().position(|(ri, _)| *ri == ridx) {
            return Some(local_len + pos);
        }
    }
    None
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
                self.save_cover_tex.insert(path.to_string(), None);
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

    /// AI 自动配置：后台线程分析游戏安装文件夹 → 联网搜索文档 → 调模型 → 本机展开校验 → 刮削封面 →
    /// 通过局域网把标准路径令牌推送给正在运行的其它电脑（对方自动映射本机目录并加入列表）。
    fn launch_ai_job(&mut self, ctx: &Context) {
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.ai_busy {
            return;
        }
        let game_dir = sync::normalize_win_path(m.game_dir.trim());
        if game_dir.is_empty() {
            m.error = Some("请先选择游戏安装文件夹".into());
            m.ai_note.clear();
            ctx.request_repaint();
            return;
        }
        if !std::path::Path::new(&game_dir).is_dir() {
            m.error = Some("游戏安装文件夹不存在，请重新选择".into());
            m.ai_note.clear();
            ctx.request_repaint();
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
        let name_hint = m.name.trim().to_string();
        let gen = m.gen;
        m.ai_busy = true;
        m.error = None;
        m.ai_note = "正在分析游戏文件夹并联网搜索存档位置…".into();
        m.delete_armed = false;
        let peers = self.sync.peers();
        let own_id = self
            .save_store
            .lock()
            .map(|s| s.device_id.clone())
            .unwrap_or_default();
        self.spawn_save_job(ctx, move || {
            let (result, lan) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let result = crate::ai::recognize_and_configure(&cfg, &game_dir, &name_hint);
                let lan = match &result {
                    Ok(r) if !r.tokens.is_empty() && !peers.is_empty() => {
                        sync::push_config_to_peers(peers, &own_id, &r.game_name, &r.appid, &r.tokens)
                    }
                    _ => Vec::new(),
                };
                (result, lan)
            }))
            .unwrap_or_else(|_| (Err("AI 识别过程异常中断，请重试或手动填写".to_string()), Vec::new()));
            SaveBgMsg::Ai { gen, result, lan }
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
            CoverJobMode::Scrape => "正在刮削封面…".into(),
            CoverJobMode::AppId(_) => "正在下载封面…".into(),
            CoverJobMode::Local(_) => "正在处理图片…".into(),
        };
        let gen = m.gen;
        let appid = m.appid.clone();
        self.spawn_save_job(ctx, move || {
            let result = match mode {
                CoverJobMode::Scrape => cover::scrape_cover(&name, appid.as_deref()),
                CoverJobMode::AppId(id) => cover::fetch_cover_by_appid(&id),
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
        m.cover_note = "正在搜索封面…".into();
        m.results_open = false;
        m.results.clear();
        let gen = m.gen;
        self.spawn_save_job(ctx, move || {
            let result = cover::search_covers(&name);
            SaveBgMsg::Search { gen, result }
        });
    }

    pub(super) fn poll_save_bg(&mut self, ctx: &Context) {
        let mut stale_cover: Option<String> = None;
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
            let Some(m) = self.save_game_modal.as_mut() else {
                continue;
            };
            match msg {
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
                            m.results = items.into_iter().take(3).collect();
                            m.results_open = true;
                            m.cover_note.clear();
                        }
                        Err(e) => {
                            m.cover_note = e;
                        }
                    }
                }
                SaveBgMsg::Ai { gen, result, lan } => {
                    if gen != m.gen || !m.ai_busy {
                        continue;
                    }
                    m.ai_busy = false;
                    match result {
                        Ok(r) => {
                            if !r.game_name.trim().is_empty() {
                                m.name = r.game_name.clone();
                            }
                            m.path = r.path.clone();
                            m.path_note = "已由 AI 自动配置存档文件夹".into();
                            m.error = None;
                            if !r.appid.trim().is_empty() {
                                m.appid = Some(r.appid.clone());
                            }
                            if !r.cover.trim().is_empty() {
                                if !m.cover.trim().is_empty() && m.cover != r.cover {
                                    stale_cover = Some(m.cover.clone());
                                }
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
                            let mut note = format!("AI 已识别「{}」并配置存档位置", m.name);
                            if !r.search_used {
                                note.push_str("（未获取到网页结果）");
                            }
                            if !lan.is_empty() {
                                let ok = lan.iter().filter(|x| x.ok).count();
                                note.push_str(&format!("；局域网 {} 台已配置 {}", ok, lan.len()));
                                let fails: Vec<String> = lan
                                    .iter()
                                    .filter(|x| !x.ok)
                                    .take(2)
                                    .map(|x| format!("{}：{}", x.peer_name, x.message))
                                    .collect();
                                if !fails.is_empty() {
                                    note.push_str(&format!("（{}）", fails.join("；")));
                                }
                            }
                            m.ai_note = note;
                            m.delete_armed = false;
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

    fn selected_save_peer(&self) -> Option<sync::PeerView> {
        let peers = self.sync.peers();
        peers
            .iter()
            .find(|p| p.id == self.settings.save_sync_peer)
            .cloned()
            .or_else(|| peers.first().cloned())
    }

    pub(super) fn invalidate_save_remote(&mut self) {
        self.save_remote_seq = self.save_remote_seq.wrapping_add(1);
        self.save_remote_busy = false;
        self.save_remote_peer.clear();
        self.save_remote.clear();
        self.save_remote_err.clear();
    }

    fn start_remote_fetch(&mut self, ctx: &Context, peer: sync::PeerView) {
        self.save_remote_seq = self.save_remote_seq.wrapping_add(1);
        let gen = self.save_remote_seq;
        let peer_id = peer.id.clone();
        self.save_remote_busy = true;
        self.save_remote_peer = peer_id.clone();
        self.save_remote_err.clear();
        let own_id = self
            .save_store
            .lock()
            .map(|s| s.device_id.clone())
            .unwrap_or_default();
        self.spawn_save_auto_job(ctx, "gt-save-remote", move || {
            let result = sync::fetch_peer_saves(&peer, &own_id);
            SaveAutoMsg::Remote {
                gen,
                peer_id,
                result,
            }
        });
    }

    pub(super) fn refresh_save_page(&mut self, ctx: &Context) {
        self.save_cover_failed.clear();
        if let Some(peer) = self.selected_save_peer() {
            self.save_remote.clear();
            self.save_remote_err.clear();
            self.start_remote_fetch(ctx, peer);
        } else {
            self.invalidate_save_remote();
            self.toast("未发现局域网设备", true);
        }
        ctx.request_repaint();
    }

    pub(super) fn start_join_remote(&mut self, idx: usize, ctx: &Context) {
        let Some(remote) = self.save_remote.get(idx).cloned() else {
            return;
        };
        if self.save_join_busy.is_some() {
            self.toast("正在匹配对方存档路径…", false);
            return;
        }
        self.save_join_busy = Some(remote.name.clone());
        self.spawn_save_auto_job(ctx, "gt-save-join", move || {
            let path = sync::local_path_for_remote(&remote);
            SaveAutoMsg::Join {
                remote,
                result: path,
            }
        });
    }

    fn ensure_save_covers(&mut self, ctx: &Context, entries: &[SaveEntry]) {
        const MAX_INFLIGHT: usize = 2;
        for e in entries {
            if !e.cover.trim().is_empty() || e.name.trim().is_empty() {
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
                        Err(_) => cover::scrape_cover(&name, Some(&appid)),
                    }
                } else {
                    cover::scrape_cover(&name, None)
                };
                SaveAutoMsg::Cover {
                    appid,
                    name,
                    result,
                }
            });
        }
    }

    pub(super) fn poll_save_auto(&mut self, ctx: &Context) {
        while let Ok(msg) = self.save_auto_rx.try_recv() {
            match msg {
                SaveAutoMsg::Remote {
                    gen,
                    peer_id,
                    result,
                } => {
                    if gen != self.save_remote_seq {
                        continue;
                    }
                    self.save_remote_busy = false;
                    self.save_remote_peer = peer_id;
                    match result {
                        Ok(list) => {
                            self.save_remote = list;
                            self.save_remote_err.clear();
                        }
                        Err(e) => {
                            self.save_remote.clear();
                            self.save_remote_err = e;
                        }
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
                                    e.cover.trim().is_empty()
                                        && sync::same_game(&e.appid, &e.name, &appid, &name)
                                });
                                if let Some(i) = found {
                                    st.entries[i].cover = path.clone();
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
                SaveAutoMsg::Join { remote, result } => {
                    self.save_join_busy = None;
                    match result {
                        Some(path) => {
                            let norm = sync::normalize_win_path(&path);
                            let name = sync::sanitize_save_name(&remote.name);
                            let appid = sync::sanitize_appid(&remote.appid);
                            let mut changed = false;
                            let mut dup = false;
                            let mut target: Option<usize> = None;
                            if let Ok(mut st) = self.save_store.lock() {
                                if let Some(i) = st.entries.iter().position(|e| {
                                    sync::same_game(&e.appid, &e.name, &appid, &name)
                                        || sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&norm)
                                }) {
                                    let e = &mut st.entries[i];
                                    if !e.sync {
                                        e.sync = true;
                                        changed = true;
                                    }
                                    if e.appid.trim().is_empty() && !appid.is_empty() {
                                        e.appid = appid.clone();
                                        changed = true;
                                    }
                                    dup = true;
                                    target = Some(i);
                                } else if !name.is_empty() && st.entries.len() < 256 {
                                    st.entries.push(SaveEntry {
                                        name: name.clone(),
                                        path: norm.clone(),
                                        kind: SaveKind::Folder,
                                        sync: true,
                                        cover: String::new(),
                                        appid: appid.clone(),
                                    });
                                    target = Some(st.entries.len() - 1);
                                    changed = true;
                                }
                                if changed {
                                    st.unignore_game(&name, &appid);
                                    st.save();
                                }
                            }
                            if changed {
                                self.toast(format!("已加入并勾选：{}", remote.name), false);
                            } else if dup {
                                self.toast(format!("已在列表中：{}", remote.name), false);
                            } else {
                                self.toast("存档列表已满", true);
                            }
                            if let Some(i) = target {
                                self.nav.focus(ids::save_toggle_id(i));
                            }
                            ctx.request_repaint();
                        }
                        None => {
                            self.open_join_game_modal(&remote, ctx);
                        }
                    }
                }
                SaveAutoMsg::Cloud { result } => {
                    self.save_cloud_busy = false;
                    let (msg, err) = crate::cloud::format_summary(result);
                    self.toast(msg, err);
                    ctx.request_repaint();
                }
            }
        }
    }

    fn open_join_game_modal(&mut self, remote: &sync::RemoteSaveInfo, ctx: &Context) {
        self.native_input.blur();
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        let has_appid = !remote.appid.trim().is_empty();
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: None,
            name: remote.name.clone(),
            path: String::new(),
            cover: String::new(),
            error: None,
            focus_pending: false,
            game_dir: String::new(),
            name_edit_at: None,
            auto_done_for: title_key(&remote.name),
            ai_busy: false,
            ai_note: String::new(),
            cover_busy: false,
            search_busy: false,
            path_note: "未自动匹配路径：可填写游戏安装文件夹让 AI 识别，或手动选择文件夹".into(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: if has_appid {
                Some(remote.appid.clone())
            } else {
                None
            },
            delete_armed: false,
        });
        // 立即后台刮削封面，添加后列表里就能看到
        if !remote.name.trim().is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.cover_busy = true;
                m.cover_note = "正在刮削封面…".into();
            }
            let name = remote.name.clone();
            let appid = if has_appid {
                Some(remote.appid.clone())
            } else {
                None
            };
            self.spawn_save_job(ctx, move || {
                let result = cover::scrape_cover(&name, appid.as_deref());
                SaveBgMsg::Cover { gen, result }
            });
        }
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_AI);
        ctx.request_repaint();
    }

    // ============================================================ 打开 / 关闭弹窗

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
        let Some(e) = entry else { return };
        self.native_input.blur();
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: Some(e.name.clone()),
            name: e.name.clone(),
            path: e.path.clone(),
            cover: e.cover.clone(),
            error: None,
            focus_pending: false,
            game_dir: String::new(),
            name_edit_at: None,
            auto_done_for: title_key(&e.name),
            ai_busy: false,
            ai_note: String::new(),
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
        });
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_SAVE);
        ctx.request_repaint();
    }

    pub(super) fn close_save_game_modal(&mut self, ctx: &Context) {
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
        self.nav.focus(ids::SAVE_ADD);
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
        let Some(m) = self.save_game_modal.as_ref() else { return };
        let name = sync::sanitize_save_name(&m.name);
        if name.is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请输入游戏名称".into());
            }
            ctx.request_repaint();
            return;
        }
        let path = sync::normalize_win_path(&m.path);
        if path.is_empty() {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some("请选择或输入本机存档文件夹".into());
            }
            ctx.request_repaint();
            return;
        }
        if let Err(e) = sync::validate_save_folder(&path) {
            if let Some(m) = self.save_game_modal.as_mut() {
                m.error = Some(e);
            }
            ctx.request_repaint();
            return;
        }
        let editing = m.editing.clone();
        let cover = m.cover.trim().to_string();
        let new_appid = sync::sanitize_appid(m.appid.as_deref().unwrap_or(""));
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
                } else {
                    old_cover = String::new();
                    st.entries.push(SaveEntry {
                        name: name.clone(),
                        path: path.clone(),
                        kind: SaveKind::Folder,
                        sync: true,
                        cover: cover.clone(),
                        appid: new_appid.clone(),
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
                self.close_save_game_modal(ctx);
                self.toast("存档已保存", false);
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

    fn toggle_save_sync(&mut self, idx: usize, ctx: &Context) {
        if let Ok(mut st) = self.save_store.lock() {
            if let Some(e) = st.entries.get_mut(idx) {
                e.sync = !e.sync;
                st.save();
            }
        }
        ctx.request_repaint();
    }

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
            self.remove_cover_files(&cover_path, &rest);
            self.toast(format!("已删除：{}", name), false);
            self.nav.focus(ids::SAVE_ADD);
        }
        ctx.request_repaint();
    }

    fn select_next_save_peer(&mut self, ctx: &Context) {
        let peers = self.sync.peers();
        if peers.is_empty() {
            self.toast("未发现局域网设备", true);
            ctx.request_repaint();
            return;
        }
        let cur = peers
            .iter()
            .position(|p| p.id == self.settings.save_sync_peer)
            .unwrap_or(0);
        let next = if peers.len() <= 1 { cur } else { (cur + 1) % peers.len() };
        if let Some(p) = peers.get(next) {
            if self.settings.save_sync_peer != p.id {
                self.settings.save_sync_peer = p.id.clone();
                self.settings.save();
                self.invalidate_save_remote();
            }
            self.toast(format!("同步设备：{}", p.name), false);
        }
        ctx.request_repaint();
    }

    pub(super) fn start_save_sync(&mut self, ctx: &Context) {
        if self.sync.is_busy() || self.save_cloud_busy {
            self.toast("正在同步中", false);
            return;
        }
        let peers = self.sync.peers();
        if peers.is_empty() {
            self.toast("未发现局域网设备，请确认另一台电脑已打开工具箱", true);
            return;
        }
        let selected = self
            .save_store
            .lock()
            .map(|s| s.entries.iter().filter(|e| e.sync).count())
            .unwrap_or(0);
        if selected == 0 {
            self.toast("请先勾选要同步的游戏", true);
            return;
        }
        let chosen = peers
            .iter()
            .find(|p| p.id == self.settings.save_sync_peer)
            .cloned()
            .unwrap_or_else(|| peers[0].clone());
        match self.sync.start_sync(ctx, chosen.clone()) {
            Ok(()) => self.toast(format!("开始同步：{}（{} 个游戏）", chosen.name, selected), false),
            Err(e) => self.toast(e, true),
        }
        ctx.request_repaint();
    }

    // ============================================================ 弹窗动作

    pub(super) fn handle_save_modal_action(&mut self, id: u64, ctx: &Context) {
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
            ids::SAVE_EDIT_PICK_GAME_DIR => {
                self.native_input.blur();
                if let Some(p) = self.pick_folder_guarded() {
                    let norm = sync::normalize_win_path(&p);
                    if let Some(m) = self.save_game_modal.as_mut() {
                        m.game_dir = norm;
                        m.error = None;
                        m.ai_note = "已选择游戏安装文件夹，可点击「AI 识别并配置」".into();
                    }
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
                        if let Some(m) = self.save_game_modal.as_mut() {
                            m.results_open = false;
                            m.results.clear();
                            m.appid = Some(item.appid.clone());
                        }
                        self.nav.focus(ids::SAVE_EDIT_COVER_SEARCH);
                        self.launch_cover_job(ctx, CoverJobMode::AppId(item.appid));
                    }
                    ctx.request_repaint();
                }
            }
        }
    }

    // ============================================================ 存档页绘制

    pub fn page_save_sync(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let body = area;
        let cw = body.width();
        let p = ui.painter().clone();

        let entries = self
            .save_store
            .lock()
            .map(|s| s.entries.clone())
            .unwrap_or_default();
        let peers = self.sync.peers();
        self.save_peer_ids = peers.iter().map(|p| p.id.clone()).collect();
        let selected_peer = peers
            .iter()
            .find(|p| p.id == self.settings.save_sync_peer)
            .cloned()
            .or_else(|| peers.first().cloned());

        // 对方设备：只读拉取一次清单；切换设备 / 刷新 / 同步完成后重新拉取
        match &selected_peer {
            Some(peer) => {
                if !self.save_remote_busy && self.save_remote_peer != peer.id {
                    self.start_remote_fetch(&ctx, peer.clone());
                }
            }
            None => {
                if !self.save_remote.is_empty()
                    || !self.save_remote_peer.is_empty()
                    || !self.save_remote_err.is_empty()
                    || self.save_remote_busy
                {
                    self.invalidate_save_remote();
                }
            }
        }
        // 列表内封面缺失时后台自动补齐（并发 2，失败不重试）
        self.ensure_save_covers(&ctx, &entries);

        let busy = self.sync.is_busy();
        let remote_busy = self.save_remote_busy;
        let remote_err = self.save_remote_err.clone();
        let remotes = std::mem::take(&mut self.save_remote);
        let join_busy = self.save_join_busy.clone();
        let selected_count = entries.iter().filter(|e| e.sync).count();
        let has_peer = selected_peer.is_some();
        let remote_ok = has_peer && !remote_busy && remote_err.is_empty();
        let cover_texs: Vec<Option<egui::TextureId>> = entries
            .iter()
            .map(|e| self.save_cover_texture(&ctx, &e.cover))
            .collect();
        let local_len = entries.len();
        let remote_selected = remotes.iter().filter(|r| r.sync).count();
        // 对方已勾选、本机还没有的游戏：作为「对方游戏」卡片，一键加入本机并自动勾选
        let remote_only: Vec<(usize, &sync::RemoteSaveInfo)> = remotes
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.sync
                    && !entries
                        .iter()
                        .any(|e| sync::same_game(&e.appid, &e.name, &r.appid, &r.name))
            })
            .collect();
        let total_cards = local_len + remote_only.len();

        let modal_open = self.save_game_modal.is_some();
        let blocked = modal_open || self.list_scroll.click_blocked(SCROLL_SAVES);
        let mut clicks: Vec<u64> = Vec::new();

        // ---------- 顶部：设备选择 + 刷新 / 重扫 + 添加 ----------
        let top_rect = Rect::from_min_size(body.min, egui::vec2(cw, TOP_BAR_H));
        let add_w = 68.0f32;
        let refresh_w = 42.0f32;
        let gap = 6.0f32;
        let add_rect = Rect::from_min_size(
            Pos2::new(top_rect.right() - add_w, top_rect.top()),
            egui::vec2(add_w, TOP_BAR_H),
        );
        let refresh_rect = Rect::from_min_size(
            Pos2::new(add_rect.left() - gap - refresh_w, top_rect.top()),
            egui::vec2(refresh_w, TOP_BAR_H),
        );
        let peer_rect = Rect::from_min_max(
            top_rect.min,
            Pos2::new(refresh_rect.left() - gap, top_rect.bottom()),
        );
        {
            let id = ids::SAVE_PEER_SELECT;
            let resp = ui.interact(peer_rect, Id::new(id), Sense::click());
            let focused = self.nav.register(id, peer_rect);
            if resp.clicked() && !blocked && !busy {
                self.nav.focus(id);
                clicks.push(id);
            }
            let hover_t = anim_bool(
                ui.ctx(),
                Id::new(("save_peer_hover", id)),
                !blocked && !busy && resp.hovered(),
                0.10,
            );
            let fill = mix(CARD2, CARD_HOVER, hover_t);
            let stroke = mix(BORDER, BORDER_LIGHT, hover_t);
            p.rect(peer_rect, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));
            let online = selected_peer.is_some();
            let dot = Pos2::new(peer_rect.left() + 16.0, peer_rect.center().y - 9.0);
            p.circle_filled(dot, 4.0, if online { GREEN } else { alpha(TEXT3, 150) });
            let text_x = peer_rect.left() + 28.0;
            let right_reserve = if peers.len() > 1 { 24.0 } else { 10.0 };
            let max_w = (peer_rect.right() - right_reserve - text_x).max(40.0);
            match &selected_peer {
                Some(peer) => {
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        &peer.name,
                        bold(11.8),
                        TEXT,
                        max_w,
                    );
                    let (sub, sub_col) = if remote_busy {
                        ("正在读取对方存档…".to_string(), BLUE)
                    } else if !remote_err.is_empty() {
                        ("连接失败，点刷新重试".to_string(), AMBER)
                    } else {
                        (format!("{} 个已选 · {}", remote_selected, peer.ip), TEXT3)
                    };
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        &sub,
                        prop(9.4),
                        sub_col,
                        max_w,
                    );
                }
                None => {
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        "未发现局域网设备",
                        bold(11.6),
                        TEXT2,
                        max_w,
                    );
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        "两台电脑打开工具箱自动发现",
                        prop(9.2),
                        TEXT3,
                        max_w,
                    );
                }
            }
            if peers.len() > 1 {
                draw_icon(
                    &p,
                    "chevron_right",
                    Pos2::new(peer_rect.right() - 15.0, peer_rect.center().y),
                    4.6,
                    TEXT3,
                    1.6,
                );
            }
            focus_ring(ui, &p, id, peer_rect, 10.0, focused);
        }
        {
            let id = ids::SAVE_REFRESH;
            let resp = ui.interact(refresh_rect, Id::new(id), Sense::click());
            let focused = self.nav.register(id, refresh_rect);
            if resp.clicked() && !blocked {
                self.nav.focus(id);
                clicks.push(id);
            }
            let hover_t = anim_bool(
                ui.ctx(),
                Id::new(("save_refresh_hover", id)),
                !blocked && resp.hovered(),
                0.10,
            );
            let fill = mix(CARD2, CARD_HOVER, hover_t);
            let stroke = mix(BORDER, BORDER_LIGHT, hover_t);
            p.rect(refresh_rect, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));
            let col = if remote_busy { BLUE } else { TEXT2 };
            draw_icon(&p, "refresh", refresh_rect.center(), 6.6, col, 1.8);
            focus_ring(ui, &p, id, refresh_rect, 10.0, focused);
        }
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SAVE_ADD,
            add_rect,
            !modal_open,
            BtnKind::Soft,
            Some("plus"),
            "添加",
        ) {
            self.pending_actions.push(ids::SAVE_ADD);
        }

        // ---------- 状态行 ----------
        let info_y = top_rect.bottom() + 11.0;
        p.text(
            Pos2::new(body.left() + 2.0, info_y),
            Align2::LEFT_CENTER,
            format!("本机 {} · 已选 {}", entries.len(), selected_count),
            prop(10.2),
            TEXT3,
        );
        if has_peer {
            let (right, col) = if remote_busy {
                ("正在读取对方…".to_string(), BLUE)
            } else if !remote_err.is_empty() {
                ("对方连接失败".to_string(), AMBER)
            } else if !remote_only.is_empty() {
                (
                    format!("对方已选 {} · 可添加 {}", remote_selected, remote_only.len()),
                    BLUE,
                )
            } else {
                (format!("对方已选 {}", remote_selected), TEXT3)
            };
            p.text(
                Pos2::new(body.right() - 2.0, info_y),
                Align2::RIGHT_CENTER,
                right,
                prop(10.2),
                col,
            );
        }

        // ---------- 底部：局域网一键同步 + WebDAV 云同步 ----------
        let cloud_gap = 8.0f32;
        let cloud_w = (cw * 0.34).clamp(104.0, 136.0);
        let lan_w = (cw - cloud_w - cloud_gap).max(120.0);
        let sync_btn = Rect::from_min_size(
            Pos2::new(body.left(), body.bottom() - SYNC_BTN_H),
            egui::vec2(lan_w, SYNC_BTN_H),
        );
        let cloud_btn = Rect::from_min_size(
            Pos2::new(sync_btn.right() + cloud_gap, body.bottom() - SYNC_BTN_H),
            egui::vec2(cloud_w, SYNC_BTN_H),
        );
        let cloud_busy = self.save_cloud_busy;
        let cloud_ready = !self.settings.cloud_webdav_url.trim().is_empty();
        let can_sync = selected_count > 0 && !peers.is_empty() && !entries.is_empty() && !cloud_busy;
        let sync_label = if busy {
            "同步中…".to_string()
        } else if entries.is_empty() {
            "选择要同步的游戏".to_string()
        } else if selected_count == 0 {
            "勾选要同步的游戏".to_string()
        } else if peers.is_empty() {
            "未发现设备".to_string()
        } else {
            format!("同步 {} 个游戏", selected_count)
        };
        let sync_kind = if can_sync && !busy {
            BtnKind::Primary
        } else {
            BtnKind::Soft
        };
        let sync_icon = if busy { "clock" } else { "sync" };
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SAVE_SYNC_NOW,
            sync_btn,
            !busy && !cloud_busy && !modal_open,
            sync_kind,
            Some(sync_icon),
            &sync_label,
        ) {
            self.pending_actions.push(ids::SAVE_SYNC_NOW);
        }
        let cloud_label = if cloud_busy {
            "同步中…".to_string()
        } else {
            "云同步".to_string()
        };
        let can_cloud = selected_count > 0 && cloud_ready && !cloud_busy;
        let cloud_kind = if can_cloud && !can_sync {
            BtnKind::Primary
        } else {
            BtnKind::Soft
        };
        let cloud_icon = if cloud_busy { "clock" } else { "cloud" };
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SAVE_CLOUD_SYNC,
            cloud_btn,
            !busy && !cloud_busy && !modal_open,
            cloud_kind,
            Some(cloud_icon),
            &cloud_label,
        ) {
            self.pending_actions.push(ids::SAVE_CLOUD_SYNC);
        }

        // ---------- 2 列游戏卡片网格 ----------
        let grid_top = top_rect.bottom() + 24.0;
        let grid_bottom = (sync_btn.top() - 8.0).max(grid_top + 80.0);
        let view = Rect::from_min_max(
            Pos2::new(body.left(), grid_top),
            Pos2::new(body.right() - 10.0, grid_bottom),
        );
        let track = Rect::from_min_max(
            Pos2::new(body.right() - 8.0, grid_top),
            Pos2::new(body.right(), grid_bottom),
        );
        let view_h = view.height();

        if total_cards == 0 {
            let cx = view.center().x;
            let cy = view.center().y - 8.0;
            let ic = Rect::from_center_size(Pos2::new(cx, cy - 30.0), egui::vec2(56.0, 56.0));
            p.rect_filled(ic, Rounding::same(16.0), BLUE_BG);
            draw_icon(&p, "folder", ic.center(), 12.0, BLUE, 1.9);
            p.text(
                Pos2::new(cx, cy + 22.0),
                Align2::CENTER_CENTER,
                "还没有可同步的游戏",
                bold(12.6),
                TEXT2,
            );
            p.text(
                Pos2::new(cx, cy + 43.0),
                Align2::CENTER_CENTER,
                "点右上角「添加」，选择游戏文件夹让 AI 自动识别",
                prop(10.2),
                TEXT3,
            );
        } else {
            let card_w = ((view.width() - CARD_GAP) * 0.5).max(120.0);
            let stride_x = card_w + CARD_GAP;
            let stride_y = CARD_H + CARD_GAP;
            let rows = total_cards.div_ceil(2);
            let total_h = rows as f32 * stride_y - CARD_GAP;
            let max_scroll = (total_h - view_h).max(0.0);
            if self.list_scroll.focus_changed(SCROLL_SAVES, self.nav.current()) {
                if let Some(cur) = self.nav.current() {
                    if let Some(idx) =
                        save_card_index_for_focus(cur, local_len, &remote_only)
                    {
                        let row = idx / 2;
                        let top = row as f32 * stride_y;
                        if top < self.save_sync_scroll {
                            self.save_sync_scroll = top;
                        }
                        if top + CARD_H > self.save_sync_scroll + view_h {
                            self.save_sync_scroll = top + CARD_H - view_h;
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
                !modal_open,
            );
            self.save_sync_scroll = self.save_sync_scroll.clamp(0.0, max_scroll);
            let pointer_pos = ctx.pointer_hover_pos();
            let prev_clip = ui.clip_rect();
            ui.set_clip_rect(prev_clip.intersect(view));
            let clipped = p.with_clip_rect(view);
            let nav = &mut self.nav;
            for di in 0..total_cards {
                let col = di % 2;
                let row = di / 2;
                let left = view.left() + col as f32 * stride_x;
                let top = view.top() + row as f32 * stride_y - self.save_sync_scroll;
                let cr = Rect::from_min_size(Pos2::new(left, top), egui::vec2(card_w, CARD_H));
                let onscreen = cr.bottom() >= view.top() - 4.0 && cr.top() <= view.bottom() + 4.0;
                if di < local_len {
                    let e = &entries[di];
                    let toggle_id = ids::save_toggle_id(di);
                    let edit_id = ids::save_row_edit_id(di);
                    let edit_rect = Rect::from_center_size(
                        Pos2::new(cr.right() - 20.0, cr.bottom() - 19.0),
                        egui::vec2(28.0, 28.0),
                    );
                    if !onscreen {
                        nav.register(toggle_id, cr);
                        nav.register(edit_id, edit_rect);
                        continue;
                    }
                    let resp = ui.interact(cr, Id::new(toggle_id), Sense::click());
                    let focused_toggle = nav.register(toggle_id, cr);
                    let hovered = pointer_pos
                        .map(|pos| cr.contains(pos) && view.contains(pos))
                        .unwrap_or(false);
                    let hover_t = anim_bool(
                        ui.ctx(),
                        Id::new(("save_card_hover", toggle_id)),
                        hovered,
                        0.10,
                    );
                    let sel_t = anim_bool(ui.ctx(), Id::new(("save_card_sel", toggle_id)), e.sync, 0.14);
                    let fill = mix(mix(CARD2, CARD_HOVER, hover_t), BLUE_BG, 0.60 * sel_t);
                    let stroke = mix(
                        mix(BORDER, BORDER_LIGHT, hover_t),
                        BLUE,
                        0.60 * sel_t,
                    );
                    clipped.rect(cr, Rounding::same(12.0), fill, Stroke::new(1.0_f32, stroke));

                    // 封面 16:9
                    let cover_rect = Rect::from_min_max(
                        Pos2::new(cr.left() + 6.0, cr.top() + 6.0),
                        Pos2::new(cr.right() - 6.0, cr.top() + 6.0 + COVER_H),
                    );
                    clipped.rect_filled(cover_rect, Rounding::same(8.0), CARD3);
                    if let Some(Some(tex)) = cover_texs.get(di) {
                        clipped.image(
                            *tex,
                            cover_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        draw_icon(
                            &clipped,
                            "gamepad",
                            cover_rect.center(),
                            11.0,
                            alpha(TEXT3, 180),
                            1.6,
                        );
                    }
                    // 大号勾选徽标
                    let badge = Pos2::new(cover_rect.right() - 16.0, cover_rect.top() + 16.0);
                    if e.sync {
                        clipped.circle_filled(badge, 13.0, BLUE);
                        draw_icon(&clipped, "check", badge, 5.6, Color32::WHITE, 2.0);
                    } else {
                        clipped.circle_filled(badge, 13.0, alpha(CARD, 225));
                        clipped.circle_stroke(badge, 12.0, Stroke::new(1.5_f32, Color32::from_rgb(0xD5, 0xDB, 0xE5)));
                    }

                    // 名称 + 同步状态
                    text_elided(
                        &clipped,
                        Pos2::new(cr.left() + 10.0, cr.top() + 6.0 + COVER_H + 16.0),
                        Align2::LEFT_CENTER,
                        &e.name,
                        bold(12.0),
                        mix(TEXT2, TEXT, sel_t),
                        card_w - 46.0,
                    );
                    let (status, st_col) = local_sync_status(e, &remotes, has_peer, remote_ok);
                    text_elided(
                        &clipped,
                        Pos2::new(cr.left() + 10.0, cr.top() + 6.0 + COVER_H + 35.0),
                        Align2::LEFT_CENTER,
                        status,
                        prop(9.8),
                        st_col,
                        card_w - 54.0,
                    );

                    // 小编辑按钮
                    let edit_clicked = icon_button(
                        ui,
                        &clipped,
                        nav,
                        edit_id,
                        edit_rect,
                        "edit",
                        TEXT2,
                        !modal_open,
                    );
                    if edit_clicked {
                        clicks.push(edit_id);
                    } else if resp.clicked() && !blocked {
                        nav.focus(toggle_id);
                        clicks.push(toggle_id);
                    }
                    focus_ring(ui, &clipped, toggle_id, cr, 12.0, focused_toggle);
                } else {
                    let (ridx, r) = remote_only[di - local_len];
                    let join_id = ids::save_remote_join_id(ridx);
                    if !onscreen {
                        nav.register(join_id, cr);
                        continue;
                    }
                    let resp = ui.interact(cr, Id::new(join_id), Sense::click());
                    let focused = nav.register(join_id, cr);
                    let hovered = pointer_pos
                        .map(|pos| cr.contains(pos) && view.contains(pos))
                        .unwrap_or(false);
                    let hover_t = anim_bool(ui.ctx(), Id::new(("save_join_hover", join_id)), hovered, 0.10);
                    let fill = mix(CARD2, CARD_HOVER, hover_t);
                    let stroke = mix(BORDER, if hovered { BLUE } else { BORDER_LIGHT }, 0.55 * hover_t);
                    clipped.rect(cr, Rounding::same(12.0), fill, Stroke::new(1.0_f32, stroke));
                    let cover_rect = Rect::from_min_max(
                        Pos2::new(cr.left() + 6.0, cr.top() + 6.0),
                        Pos2::new(cr.right() - 6.0, cr.top() + 6.0 + COVER_H),
                    );
                    clipped.rect_filled(cover_rect, Rounding::same(8.0), CARD3);
                    let initial: String = r
                        .name
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().collect())
                        .unwrap_or_default();
                    clipped.text(
                        cover_rect.center(),
                        Align2::CENTER_CENTER,
                        initial,
                        bold(30.0),
                        alpha(BLUE, 135),
                    );
                    let badge = Pos2::new(cover_rect.right() - 16.0, cover_rect.top() + 16.0);
                    clipped.circle_filled(badge, 13.0, BLUE);
                    draw_icon(&clipped, "plus", badge, 5.6, Color32::WHITE, 2.0);
                    text_elided(
                        &clipped,
                        Pos2::new(cr.left() + 10.0, cr.top() + 6.0 + COVER_H + 16.0),
                        Align2::LEFT_CENTER,
                        &r.name,
                        bold(12.0),
                        TEXT,
                        card_w - 20.0,
                    );
                    let joining = join_busy
                        .as_deref()
                        .map(|n| norm_name(n) == norm_name(&r.name))
                        .unwrap_or(false);
                    let (status, st_col) = if joining {
                        ("正在匹配存档路径…", BLUE)
                    } else {
                        ("对方游戏 · 点击添加", BLUE)
                    };
                    text_elided(
                        &clipped,
                        Pos2::new(cr.left() + 10.0, cr.top() + 6.0 + COVER_H + 35.0),
                        Align2::LEFT_CENTER,
                        status,
                        prop(9.8),
                        st_col,
                        card_w - 20.0,
                    );
                    if resp.clicked() && !blocked {
                        nav.focus(join_id);
                        clicks.push(join_id);
                    }
                    focus_ring(ui, &clipped, join_id, cr, 12.0, focused);
                }
            }
            ui.set_clip_rect(prev_clip);
            scroll_draw(
                &p,
                &self.list_scroll,
                SCROLL_SAVES,
                track,
                self.save_sync_scroll,
                view_h,
                total_h,
            );
        }

        self.save_remote = remotes;
        for cid in clicks {
            self.handle_save_page_action(cid, &ctx);
        }
    }

    pub(super) fn start_cloud_sync(&mut self, ctx: &Context) {
        if self.save_cloud_busy || self.sync.is_busy() {
            self.toast("正在同步中", false);
            return;
        }
        let cfg = crate::cloud::WebDavConfig::from_settings(&self.settings);
        if let Err(e) = cfg.validate() {
            self.toast(format!("请先在 设置 → 云存档 配置 WebDAV：{}", e), true);
            ctx.request_repaint();
            return;
        }
        let selected = self
            .save_store
            .lock()
            .map(|s| s.entries.iter().filter(|e| e.sync).count())
            .unwrap_or(0);
        if selected == 0 {
            self.toast("请先勾选要同步的游戏", true);
            ctx.request_repaint();
            return;
        }
        self.save_cloud_busy = true;
        self.toast(format!("开始云同步（{} 个游戏）…", selected), false);
        let store = self.save_store.clone();
        self.spawn_save_auto_job(ctx, "gt-save-cloud", move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cloud::run_cloud_sync(&store, &cfg)
            }))
            .unwrap_or_else(|_| Err("云同步过程异常中断".to_string()));
            SaveAutoMsg::Cloud { result }
        });
        ctx.request_repaint();
    }

    pub(super) fn handle_save_page_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::SAVE_ADD => self.open_add_game_modal(ctx),
            ids::SAVE_SYNC_NOW => self.start_save_sync(ctx),
            ids::SAVE_CLOUD_SYNC => self.start_cloud_sync(ctx),
            ids::SAVE_PEER_SELECT => self.select_next_save_peer(ctx),
            ids::SAVE_REFRESH => self.refresh_save_page(ctx),
            _ => {
                if let Some(idx) = ids::save_toggle_idx(id) {
                    self.toggle_save_sync(idx, ctx);
                } else if let Some(idx) = ids::save_row_edit_idx(id) {
                    self.open_edit_game_modal(idx, ctx);
                } else if let Some(idx) = ids::save_row_del_idx(id) {
                    self.delete_save_entry(idx, ctx);
                } else if let Some(idx) = ids::save_remote_join_idx(id) {
                    self.start_join_remote(idx, ctx);
                }
            }
        }
    }

    // ============================================================ 添加 / 编辑游戏弹窗

    pub(super) fn draw_save_game_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some(m) = self.save_game_modal.as_ref() else { return };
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
                let ai_w = ((inner_w - gap) * 0.56).max(100.0);
                let ai_b = Rect::from_min_size(Pos2::new(inner_x, btn_y), egui::vec2(ai_w, 38.0));
                let pick_b = Rect::from_min_size(
                    Pos2::new(ai_b.right() + gap, btn_y),
                    egui::vec2(inner_w - ai_w - gap, 38.0),
                );
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_AI,
                    ai_b,
                    !ai_busy,
                    if ai_ready { BtnKind::Primary } else { BtnKind::Soft },
                    Some("cpu"),
                    if ai_busy { "AI 识别中…" } else { "AI 识别并配置" },
                ) {
                    clicks.push(ids::SAVE_EDIT_AI);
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
                    } else if ai_note.starts_with("AI 已识别") || ai_note.starts_with("已选择游戏") {
                        GREEN
                    } else {
                        TEXT2
                    };
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, &ai_note, prop(10.0), col, inner_w);
                } else if !path_note.is_empty() {
                    let col = if path_note.starts_with("已由") || path_note.starts_with("已手动") || path_note.starts_with("已选择") {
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
                    for (j, item) in results.iter().enumerate() {
                        let rr = Rect::from_min_size(
                            Pos2::new(inner_x, res_y + 24.0 + j as f32 * 36.0),
                            egui::vec2(inner_w, 32.0),
                        );
                        let rid = ids::save_cover_result_id(j);
                        let resp = ui.interact(rr, Id::new(rid), Sense::click());
                        let focused = nav.register(rid, rr);
                        let hovered = resp.hovered();
                        let hover_t = anim_bool(ui.ctx(), Id::new(("save_cover_res_hover", rid)), hovered, 0.10);
                        p.rect(rr, Rounding::same(8.0), mix(CARD2, CARD_HOVER, hover_t), Stroke::new(1.0_f32, BORDER));
                        text_elided(
                            &p,
                            Pos2::new(rr.left() + 10.0, rr.center().y),
                            Align2::LEFT_CENTER,
                            &item.name,
                            prop(11.5),
                            TEXT,
                            rr.width() - 20.0,
                        );
                        if resp.clicked() {
                            nav.focus(rid);
                            clicks.push(rid);
                        }
                        focus_ring(ui, &p, rid, rr, 8.0, focused);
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
                        let result = cover::scrape_cover(&name, appid.as_deref());
                        SaveBgMsg::Cover { gen: gen2, result }
                    });
                }
            }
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
