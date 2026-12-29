//! 「存档」独立标签页：游戏存档列表（封面 / 名称 / 路径 / 勾选记忆）+ 局域网一键手动同步。
//! 添加 / 编辑游戏弹窗支持：输入名称后自动识别存档文件夹、自动刮削 Steam 封面；失败时可手动选择
//! 文件夹、输入名称搜索封面或上传本地图片作为封面。
use super::pages::choice_tile;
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
const KB_ROWS: &[&str] = &["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm._"];
const MODAL_KB_EXTRA_H: f32 = 174.0;

fn kb_count() -> usize {
    KB_ROWS.iter().map(|r| r.chars().count()).sum()
}

fn kb_char(idx: usize) -> Option<char> {
    let mut base = 0usize;
    for row in KB_ROWS {
        let n = row.chars().count();
        if idx < base + n {
            return row.chars().nth(idx - base);
        }
        base += n;
    }
    None
}

fn kb_label(ch: char) -> String {
    ch.to_ascii_uppercase().to_string()
}

fn cover_key(appid: &str, name: &str) -> String {
    let a = sync::sanitize_appid(appid);
    if a.is_empty() {
        format!("n:{}", norm_name(name))
    } else {
        format!("a:{}", a)
    }
}

/// 存档页后台任务（自动识别 / 对端清单 / 列表封面 / 加入对方游戏）。
pub(crate) enum SaveAutoMsg {
    Scan {
        gen: u64,
        manual: bool,
        result: crate::savedetect::DetectOutcome,
    },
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
    Path {
        gen: u64,
        result: Option<String>,
        manual: bool,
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
    /// 名称最近一次被修改的时刻（用于停顿 600ms 后自动识别）
    pub name_edit_at: Option<Instant>,
    /// 已经为哪个规范化名称自动识别过（避免同一名称反复请求网络 / 扫描）
    pub auto_done_for: String,
    pub path_busy: bool,
    pub cover_busy: bool,
    pub search_busy: bool,
    pub path_note: String,
    pub cover_note: String,
    pub results: Vec<cover::CoverItem>,
    pub results_open: bool,
    pub appid: Option<String>,
    /// 内置屏幕键盘（掌机无实体键盘时输入游戏名）
    pub kb_open: bool,
    pub kb_shift: bool,
    /// 弹窗内删除按钮已点过一次（再点一次才真正删除）
    pub delete_armed: bool,
}

/// 添加 / 编辑游戏弹窗内可被手柄方向键选中的控件（屏蔽背后的页面控件）。
pub(crate) fn is_save_modal_item(id: u64) -> bool {
    matches!(
        id,
        ids::SAVE_EDIT_CANCEL
            | ids::SAVE_EDIT_SAVE
            | ids::SAVE_EDIT_DETECT
            | ids::SAVE_EDIT_PICK_FOLDER
            | ids::SAVE_EDIT_COVER_SCRAPE
            | ids::SAVE_EDIT_COVER_SEARCH
            | ids::SAVE_EDIT_COVER_UPLOAD
            | ids::SAVE_EDIT_COVER_BACK
            | ids::SAVE_EDIT_KB
            | ids::SAVE_EDIT_KB_SHIFT
            | ids::SAVE_EDIT_KB_SPACE
            | ids::SAVE_EDIT_KB_DEL
            | ids::SAVE_EDIT_KB_CLEAR
            | ids::SAVE_EDIT_KB_CLOSE
            | ids::SAVE_EDIT_DELETE
    ) || ids::save_cover_result_idx(id).is_some()
        || ids::save_kb_idx(id).is_some()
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

    fn launch_path_job(&mut self, ctx: &Context, manual: bool) {
        let name = match self.save_game_modal.as_ref() {
            Some(m) => m.name.trim().to_string(),
            None => return,
        };
        if name.is_empty() {
            if manual {
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.error = Some("请先输入游戏名称".into());
                }
            }
            return;
        }
        let Some(m) = self.save_game_modal.as_mut() else { return };
        if m.path_busy {
            return;
        }
        m.path_busy = true;
        m.error = None;
        m.path_note = "正在识别存档位置…".into();
        let gen = m.gen;
        let appid = m.appid.clone();
        self.spawn_save_job(ctx, move || {
            let result = crate::savedetect::detect_save_for_game(&name, appid.as_deref());
            SaveBgMsg::Path { gen, result, manual }
        });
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

    pub(super) fn poll_save_bg(&mut self, _ctx: &Context) {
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
                SaveBgMsg::Path { gen, result, manual } => {
                    if gen != m.gen || !m.path_busy {
                        continue;
                    }
                    m.path_busy = false;
                    match result {
                        Some(p) => {
                            if manual || m.path.trim().is_empty() {
                                m.path = p;
                                m.path_note = "已自动识别存档位置".into();
                            } else {
                                m.path_note = "已识别到存档位置（当前路径未改动）".into();
                            }
                        }
                        None => {
                            m.path_note = "未自动识别到存档位置，请手动选择文件夹".into();
                        }
                    }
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

    fn start_save_scan(&mut self, ctx: &Context, manual: bool) {
        if self.save_scan_busy {
            if manual {
                self.toast("正在识别本机游戏…", false);
            }
            return;
        }
        self.save_scan_busy = true;
        self.save_scan_seq = self.save_scan_seq.wrapping_add(1);
        let gen = self.save_scan_seq;
        self.spawn_save_auto_job(ctx, "gt-save-scan", move || SaveAutoMsg::Scan {
            gen,
            manual,
            result: crate::savedetect::scan_detected_saves(),
        });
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
            self.start_save_scan(ctx, true);
            self.save_remote.clear();
            self.save_remote_err.clear();
            self.start_remote_fetch(ctx, peer);
        } else {
            self.start_save_scan(ctx, true);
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
            self.toast("正在识别存档位置…", false);
            return;
        }
        self.save_join_busy = Some(remote.name.clone());
        self.spawn_save_auto_job(ctx, "gt-save-join", move || {
            let path = sync::local_path_for_remote(&remote).or_else(|| {
                let appid = if remote.appid.trim().is_empty() {
                    None
                } else {
                    Some(remote.appid.as_str())
                };
                crate::savedetect::detect_save_for_game(&remote.name, appid)
            });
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
                SaveAutoMsg::Scan {
                    gen,
                    manual,
                    result,
                } => {
                    if gen != self.save_scan_seq {
                        continue;
                    }
                    self.save_scan_busy = false;
                    let mut added = 0usize;
                    let mut dirty = false;
                    if let Ok(mut st) = self.save_store.lock() {
                        for d in result.detected {
                            if st.is_ignored(&d.name, &d.appid) {
                                continue;
                            }
                            let norm = sync::normalize_win_path(&d.path);
                            if let Some(e) = st
                                .entries
                                .iter_mut()
                                .find(|e| sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&norm))
                            {
                                // 旧条目补全 AppID（用于双机配对与按 AppID 刮削封面）
                                if e.appid.trim().is_empty() && !d.appid.trim().is_empty() {
                                    e.appid = d.appid.clone();
                                    dirty = true;
                                }
                                continue;
                            }
                            if st
                                .entries
                                .iter()
                                .any(|e| sync::same_game(&e.appid, &e.name, &d.appid, &d.name))
                            {
                                continue;
                            }
                            if st.entries.len() >= 256 {
                                break;
                            }
                            st.entries.push(SaveEntry {
                                name: d.name,
                                path: d.path,
                                kind: SaveKind::Folder,
                                sync: false,
                                cover: String::new(),
                                appid: d.appid,
                            });
                            added += 1;
                            dirty = true;
                        }
                        if dirty {
                            st.save();
                        }
                    }
                    if added > 0 {
                        self.toast(
                            if manual {
                                format!("已识别 {} 个游戏存档", added)
                            } else {
                                format!("已自动识别 {} 个游戏存档", added)
                            },
                            false,
                        );
                    } else if manual {
                        if result.installed == 0 {
                            self.toast("未发现已安装游戏，可手动添加", false);
                        } else {
                            self.toast("没有新的可识别游戏存档", false);
                        }
                    } else if result.installed == 0 {
                        self.toast("未发现已安装游戏，可手动添加", false);
                    }
                    ctx.request_repaint();
                }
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
            }
        }
    }

    fn open_join_game_modal(&mut self, remote: &sync::RemoteSaveInfo, ctx: &Context) {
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
            name_edit_at: None,
            // 已为这个名称做过存档位置识别（失败才会走到这里），不再自动重复请求；手动「自动识别」仍可用
            auto_done_for: title_key(&remote.name),
            path_busy: false,
            cover_busy: false,
            search_busy: false,
            path_note: "未自动识别到存档位置，请手动选择文件夹".into(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: if has_appid {
                Some(remote.appid.clone())
            } else {
                None
            },
            kb_open: false,
            kb_shift: false,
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
        self.nav.focus(ids::SAVE_EDIT_PICK_FOLDER);
        ctx.request_repaint();
    }

    pub(super) fn close_save_modal_kb(&mut self, ctx: &Context) -> bool {
        let was_open = self
            .save_game_modal
            .as_mut()
            .map(|m| {
                if m.kb_open {
                    m.kb_open = false;
                    m.kb_shift = false;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if was_open {
            self.nav.focus(ids::SAVE_EDIT_KB);
            ctx.request_repaint();
        }
        was_open
    }

    fn apply_save_modal_name(&mut self, new_name: String, ctx: &Context) {
        let mut bump = false;
        if let Some(m) = self.save_game_modal.as_mut() {
            if m.name == new_name {
                return;
            }
            let had_async = m.cover_busy || m.path_busy || m.search_busy || m.results_open;
            m.name = new_name;
            m.name_edit_at = Some(Instant::now());
            m.auto_done_for.clear();
            m.appid = None;
            m.error = None;
            m.delete_armed = false;
            if had_async {
                bump = true;
                m.cover_busy = false;
                m.path_busy = false;
                m.search_busy = false;
                m.results_open = false;
                m.results.clear();
                m.path_note.clear();
                m.cover_note.clear();
            }
        }
        if bump {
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
        ctx.request_repaint();
    }

    // ============================================================ 打开 / 关闭弹窗

    pub(super) fn open_add_game_modal(&mut self, ctx: &Context) {
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: None,
            name: String::new(),
            path: String::new(),
            cover: String::new(),
            error: None,
            focus_pending: true,
            name_edit_at: None,
            auto_done_for: String::new(),
            path_busy: false,
            cover_busy: false,
            search_busy: false,
            path_note: String::new(),
            cover_note: String::new(),
            results: Vec::new(),
            results_open: false,
            appid: None,
            kb_open: false,
            kb_shift: false,
            delete_armed: false,
        });
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_SAVE);
        ctx.request_repaint();
    }

    pub(super) fn open_edit_game_modal(&mut self, idx: usize, ctx: &Context) {
        let entry = self
            .save_store
            .lock()
            .ok()
            .and_then(|s| s.entries.get(idx).cloned());
        let Some(e) = entry else { return };
        self.save_bg_seq = self.save_bg_seq.wrapping_add(1);
        let gen = self.save_bg_seq;
        self.save_game_modal = Some(SaveGameModal {
            gen,
            editing: Some(e.name.clone()),
            name: e.name.clone(),
            path: e.path.clone(),
            cover: e.cover.clone(),
            error: None,
            focus_pending: true,
            name_edit_at: None,
            auto_done_for: title_key(&e.name),
            path_busy: false,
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
            kb_open: false,
            kb_shift: false,
            delete_armed: false,
        });
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_SAVE);
        ctx.request_repaint();
    }

    pub(super) fn close_save_game_modal(&mut self, ctx: &Context) {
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
        if self.sync.is_busy() {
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
            ids::SAVE_EDIT_CANCEL => self.close_save_game_modal(ctx),
            ids::SAVE_EDIT_SAVE => self.confirm_save_game_modal(ctx),
            ids::SAVE_EDIT_DETECT => self.launch_path_job(ctx, true),
            ids::SAVE_EDIT_PICK_FOLDER => {
                if let Some(p) = self.pick_folder_guarded() {
                    let norm = sync::normalize_win_path(&p);
                    if let Some(m) = self.save_game_modal.as_mut() {
                        // 手动选定路径后，之前尚未返回的自动识别结果作废（path_busy=false 时会忽略旧消息）
                        m.path_busy = false;
                        m.path = norm;
                        m.error = None;
                        m.path_note = "已选择存档文件夹".into();
                    }
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_COVER_SCRAPE => self.launch_cover_job(ctx, CoverJobMode::Scrape),
            ids::SAVE_EDIT_COVER_SEARCH => {
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.kb_open = false;
                    m.kb_shift = false;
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
                let path = self.pick_image_guarded();
                if let Some(p) = path {
                    self.launch_cover_job(ctx, CoverJobMode::Local(p));
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_KB => {
                let was_open = self
                    .save_game_modal
                    .as_ref()
                    .map(|m| m.kb_open)
                    .unwrap_or(false);
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.kb_open = !was_open;
                    m.kb_shift = false;
                    m.results_open = false;
                    m.results.clear();
                    m.error = None;
                }
                if let Some(f) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(f));
                }
                self.nav.focus(if was_open {
                    ids::SAVE_EDIT_KB
                } else {
                    ids::save_kb_id(0)
                });
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_KB_CLOSE => {
                self.close_save_modal_kb(ctx);
            }
            ids::SAVE_EDIT_KB_SHIFT => {
                if let Some(m) = self.save_game_modal.as_mut() {
                    m.kb_shift = !m.kb_shift;
                }
                ctx.request_repaint();
            }
            ids::SAVE_EDIT_KB_SPACE => {
                let next = self.save_game_modal.as_ref().and_then(|m| {
                    if m.name.chars().count() < 32 {
                        let mut n = m.name.clone();
                        n.push(' ');
                        Some(n)
                    } else {
                        None
                    }
                });
                if let Some(n) = next {
                    self.apply_save_modal_name(n, ctx);
                }
            }
            ids::SAVE_EDIT_KB_DEL => {
                let next = self.save_game_modal.as_ref().map(|m| {
                    let mut n = m.name.clone();
                    n.pop();
                    n
                });
                if let Some(n) = next {
                    self.apply_save_modal_name(n, ctx);
                }
            }
            ids::SAVE_EDIT_KB_CLEAR => {
                self.apply_save_modal_name(String::new(), ctx);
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
                        self.nav.focus(ids::SAVE_EDIT_SAVE);
                        self.launch_cover_job(ctx, CoverJobMode::AppId(item.appid));
                    }
                    ctx.request_repaint();
                } else if let Some(idx) = ids::save_kb_idx(id) {
                    if let Some(ch) = kb_char(idx) {
                        let next = self.save_game_modal.as_ref().and_then(|m| {
                            if m.name.chars().count() >= 32 {
                                return None;
                            }
                            let c = if m.kb_shift && ch.is_ascii_alphabetic() {
                                ch.to_ascii_uppercase()
                            } else {
                                ch
                            };
                            let mut n = m.name.clone();
                            n.push(c);
                            Some(n)
                        });
                        if let Some(n) = next {
                            self.apply_save_modal_name(n, ctx);
                        }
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

        // 首次进入存档页：后台自动识别本机已安装游戏与存档位置
        if !self.save_auto_ready {
            self.save_auto_ready = true;
            self.start_save_scan(&ctx, false);
        }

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
        let scan_busy = self.save_scan_busy;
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
            let col = if scan_busy || remote_busy { BLUE } else { TEXT2 };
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
        if scan_busy {
            p.text(
                Pos2::new(body.left() + 2.0, info_y),
                Align2::LEFT_CENTER,
                "正在识别本机游戏与存档…",
                prop(10.2),
                BLUE,
            );
        } else {
            p.text(
                Pos2::new(body.left() + 2.0, info_y),
                Align2::LEFT_CENTER,
                format!("本机 {} · 已选 {}", entries.len(), selected_count),
                prop(10.2),
                TEXT3,
            );
        }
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

        // ---------- 底部：大号一键同步按钮 ----------
        let sync_btn = Rect::from_min_size(
            Pos2::new(body.left(), body.bottom() - SYNC_BTN_H),
            egui::vec2(cw, SYNC_BTN_H),
        );
        let can_sync = selected_count > 0 && !peers.is_empty() && !entries.is_empty();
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
            !busy && !modal_open,
            sync_kind,
            Some(sync_icon),
            &sync_label,
        ) {
            self.pending_actions.push(ids::SAVE_SYNC_NOW);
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
            draw_icon(
                &p,
                if scan_busy { "clock" } else { "folder" },
                ic.center(),
                12.0,
                BLUE,
                1.9,
            );
            if scan_busy {
                p.text(
                    Pos2::new(cx, cy + 22.0),
                    Align2::CENTER_CENTER,
                    "正在识别本机游戏…",
                    bold(12.6),
                    TEXT2,
                );
            } else {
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
                    "点右上角刷新重扫，或添加手动选择",
                    prop(10.2),
                    TEXT3,
                );
            }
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
                        ("正在识别存档位置…", BLUE)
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

    pub(super) fn handle_save_page_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::SAVE_ADD => self.open_add_game_modal(ctx),
            ids::SAVE_SYNC_NOW => self.start_save_sync(ctx),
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
        let orig_path = m.path.clone();
        let mut name_buf = m.name.clone();
        let mut path_buf = m.path.clone();
        let focus_pending = m.focus_pending;
        let is_edit = m.editing.is_some();
        let error = m.error.clone();
        let path_busy = m.path_busy;
        let cover_busy = m.cover_busy;
        let search_busy = m.search_busy;
        let path_note = m.path_note.clone();
        let cover_note = m.cover_note.clone();
        let results_open = m.results_open;
        let results = m.results.clone();
        let modal_cover = m.cover.clone();
        let kb_open = m.kb_open;
        let kb_shift = m.kb_shift;
        let delete_armed = m.delete_armed;

        let cover_tex = self.save_cover_texture(ctx, &modal_cover);

        let cw = (area.width() - 24.0).max(280.0);
        let base_h = 360.0f32;
        let extra_h = if results_open {
            144.0
        } else if kb_open {
            MODAL_KB_EXTRA_H
        } else {
            0.0
        };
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
                    Pos2::new(inner_x, card.top() + 26.0),
                    Align2::LEFT_CENTER,
                    if is_edit { "编辑游戏" } else { "添加游戏" },
                    bold(15.5),
                    TEXT,
                );

                // ---------- 游戏名称 ----------
                let name_rect = Rect::from_min_size(
                    Pos2::new(inner_x, card.top() + 46.0),
                    egui::vec2(inner_w, 44.0),
                );
                p.rect(name_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                // ---------- 本机存档文件夹 ----------
                let path_rect = Rect::from_min_size(
                    Pos2::new(inner_x, card.top() + 98.0),
                    egui::vec2(inner_w, 40.0),
                );
                p.rect(path_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));

                let name_id = Id::new("save_game_name");
                let path_id = Id::new("save_game_path");
                if focus_pending && !kb_open {
                    let target = if name_buf.trim().is_empty() { name_id } else { path_id };
                    ui.ctx().memory_mut(|m| {
                        m.request_focus(target);
                    });
                }
                let name_te = egui::TextEdit::singleline(&mut name_buf)
                    .id(name_id)
                    .frame(false)
                    .char_limit(32)
                    .desired_width(f32::INFINITY)
                    .vertical_align(egui::Align::Center)
                    .font(prop(12.8))
                    .text_color(TEXT)
                    .hint_text(egui::RichText::new("游戏名称").color(TEXT3).font(prop(12.0)));
                let name_edit_rect = Rect::from_min_max(
                    Pos2::new(name_rect.left() + 10.0, name_rect.top() + 5.0),
                    Pos2::new(name_rect.right() - 58.0, name_rect.bottom() - 5.0),
                );
                let name_resp = ui.put(name_edit_rect, name_te);
                let kb_btn_rect = Rect::from_min_max(
                    Pos2::new(name_rect.right() - 52.0, name_rect.top() + 7.0),
                    Pos2::new(name_rect.right() - 6.0, name_rect.bottom() - 7.0),
                );
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_KB,
                    kb_btn_rect,
                    true,
                    if kb_open { BtnKind::Soft } else { BtnKind::Ghost },
                    None,
                    if kb_open { "收起" } else { "键盘" },
                ) {
                    clicks.push(ids::SAVE_EDIT_KB);
                }

                let path_te = egui::TextEdit::singleline(&mut path_buf)
                    .id(path_id)
                    .frame(false)
                    .char_limit(400)
                    .desired_width(f32::INFINITY)
                    .vertical_align(egui::Align::Center)
                    .font(prop(10.8))
                    .text_color(TEXT)
                    .hint_text(egui::RichText::new("本机存档文件夹路径").color(TEXT3).font(prop(10.5)));
                let path_resp = ui.put(path_rect.shrink2(egui::vec2(10.0, 4.0)), path_te);
                if ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && (name_resp.lost_focus() || path_resp.lost_focus())
                {
                    clicks.push(ids::SAVE_EDIT_SAVE);
                }

                // ---------- 路径操作 ----------
                let btn_y = card.top() + 144.0;
                let half_w = (inner_w - 6.0) * 0.5;
                let detect_b = Rect::from_min_size(Pos2::new(inner_x, btn_y), egui::vec2(half_w, 36.0));
                let pick_b = Rect::from_min_size(Pos2::new(detect_b.right() + 6.0, btn_y), egui::vec2(half_w, 36.0));
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_DETECT,
                    detect_b,
                    !path_busy,
                    BtnKind::Soft,
                    Some("search"),
                    if path_busy { "识别中…" } else { "自动识别" },
                ) {
                    clicks.push(ids::SAVE_EDIT_DETECT);
                }
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_EDIT_PICK_FOLDER,
                    pick_b,
                    true,
                    BtnKind::Soft,
                    Some("folder"),
                    "选择文件夹",
                ) {
                    clicks.push(ids::SAVE_EDIT_PICK_FOLDER);
                }

                // 状态 / 错误行
                let note_y = card.top() + 193.0;
                if let Some(err) = &error {
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, err, prop(10.5), RED, inner_w);
                } else if !path_note.is_empty() {
                    let col = if path_note.starts_with("已自动识别") || path_note.starts_with("已选择") {
                        GREEN
                    } else if path_note.starts_with("正在") {
                        BLUE
                    } else {
                        AMBER
                    };
                    text_elided(&p, Pos2::new(inner_x, note_y), Align2::LEFT_CENTER, &path_note, prop(10.3), col, inner_w);
                }

                // ---------- 封面：预览 + 自动刮削 / 搜索 / 上传 ----------
                let cover_y = card.top() + 208.0;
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
                    !cover_busy && !search_busy,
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
                    !cover_busy && !search_busy,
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
                    !cover_busy,
                    BtnKind::Ghost,
                    Some("image"),
                    "上传封面",
                ) {
                    clicks.push(ids::SAVE_EDIT_COVER_UPLOAD);
                }

                // 封面状态行
                let cover_note_y = card.top() + 285.0;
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

                // ---------- 内置屏幕键盘（掌机触控 / 手柄输入游戏名） ----------
                if kb_open {
                    let kb_top = card.top() + 304.0;
                    let kgap = 4.0f32;
                    let key_h = 30.0f32;
                    let kcols = 10.0f32;
                    let kw = ((inner_w - kgap * (kcols - 1.0)) / kcols).max(20.0);
                    let mut idx_base = 0usize;
                    for (ri, row) in KB_ROWS.iter().enumerate() {
                        let chars: Vec<char> = row.chars().collect();
                        let row_w = chars.len() as f32 * kw
                            + (chars.len() as f32 - 1.0) * kgap;
                        let start_x = inner_x + ((inner_w - row_w) * 0.5).max(0.0);
                        let y = kb_top + ri as f32 * (key_h + kgap);
                        for (ci, ch) in chars.iter().enumerate() {
                            let idx = idx_base + ci;
                            if idx >= kb_count() {
                                break;
                            }
                            let kr = Rect::from_min_size(
                                Pos2::new(start_x + ci as f32 * (kw + kgap), y),
                                egui::vec2(kw, key_h),
                            );
                            let kid = ids::save_kb_id(idx);
                            if choice_tile(ui, &p, nav, kid, kr, &kb_label(*ch), false, true, BLUE) {
                                clicks.push(kid);
                            }
                        }
                        idx_base += chars.len();
                    }
                    let fy = kb_top + KB_ROWS.len() as f32 * (key_h + kgap);
                    let fgap = 6.0f32;
                    let fw = ((inner_w - fgap * 3.0) / 4.0).max(40.0);
                    let f1 = Rect::from_min_size(Pos2::new(inner_x, fy), egui::vec2(fw, 30.0));
                    let f2 = Rect::from_min_size(Pos2::new(f1.right() + fgap, fy), egui::vec2(fw, 30.0));
                    let f3 = Rect::from_min_size(Pos2::new(f2.right() + fgap, fy), egui::vec2(fw, 30.0));
                    let f4 = Rect::from_min_size(Pos2::new(f3.right() + fgap, fy), egui::vec2(fw, 30.0));
                    if button(
                        ui,
                        &p,
                        nav,
                        ids::SAVE_EDIT_KB_SHIFT,
                        f1,
                        true,
                        if kb_shift { BtnKind::Soft } else { BtnKind::Ghost },
                        None,
                        "大写",
                    ) {
                        clicks.push(ids::SAVE_EDIT_KB_SHIFT);
                    }
                    if button(ui, &p, nav, ids::SAVE_EDIT_KB_SPACE, f2, true, BtnKind::Ghost, None, "空格") {
                        clicks.push(ids::SAVE_EDIT_KB_SPACE);
                    }
                    if button(ui, &p, nav, ids::SAVE_EDIT_KB_DEL, f3, true, BtnKind::Soft, None, "删除") {
                        clicks.push(ids::SAVE_EDIT_KB_DEL);
                    }
                    if button(ui, &p, nav, ids::SAVE_EDIT_KB_CLEAR, f4, true, BtnKind::Ghost, None, "清空") {
                        clicks.push(ids::SAVE_EDIT_KB_CLEAR);
                    }
                }

                // ---------- 封面搜索结果（最多 3 条） ----------
                if results_open {
                    let res_y = card.top() + 300.0;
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
                let act_y = card.top() + card_h - 56.0;
                let (cancel_b, save_b) = if is_edit {
                    let del_w = 96.0f32;
                    let del_b = Rect::from_min_size(
                        Pos2::new(inner_x, act_y),
                        egui::vec2(del_w, 42.0),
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
                        egui::vec2(aw, 42.0),
                    );
                    let sb = Rect::from_min_size(
                        Pos2::new(cb.right() + gap2, act_y),
                        egui::vec2(aw, 42.0),
                    );
                    (cb, sb)
                } else {
                    let aw = (inner_w - 8.0) * 0.5;
                    let cb = Rect::from_min_size(Pos2::new(inner_x, act_y), egui::vec2(aw, 42.0));
                    let sb = Rect::from_min_size(Pos2::new(cb.right() + 8.0, act_y), egui::vec2(aw, 42.0));
                    (cb, sb)
                };
                if button(ui, &p, nav, ids::SAVE_EDIT_CANCEL, cancel_b, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::SAVE_EDIT_CANCEL);
                }
                if button(ui, &p, nav, ids::SAVE_EDIT_SAVE, save_b, true, BtnKind::Primary, Some("check"), "保存") {
                    clicks.push(ids::SAVE_EDIT_SAVE);
                }
            });

        // 写回输入框并检测名称 / 路径修改
        let now = Instant::now();
        let mut auto_cover: Option<(String, Option<String>)> = None;
        let mut auto_path: Option<(String, Option<String>)> = None;
        let mut bump_gen = false;
        if let Some(m) = self.save_game_modal.as_mut() {
            if gen != m.gen {
                return;
            }
            if name_buf != orig_name {
                let had_async = m.cover_busy || m.path_busy || m.search_busy || m.results_open;
                m.name = name_buf;
                m.name_edit_at = Some(now);
                m.auto_done_for.clear();
                m.appid = None;
                m.error = None;
                m.delete_armed = false;
                if had_async {
                    // 名称变了：用新的会话代号作废旧的后台结果，避免把上一个游戏的封面 / 路径填进来
                    bump_gen = true;
                    m.cover_busy = false;
                    m.path_busy = false;
                    m.search_busy = false;
                    m.results_open = false;
                    m.results.clear();
                    m.path_note.clear();
                    m.cover_note.clear();
                }
            }
            if path_buf != orig_path {
                m.path = path_buf;
                m.path_busy = false;
                m.error = None;
            }
            m.focus_pending = false;
            let key = title_key(&m.name);
            if !key.is_empty() && key != m.auto_done_for {
                if let Some(at) = m.name_edit_at {
                    if at.elapsed() >= Duration::from_millis(800) {
                        m.auto_done_for = key;
                        let name = m.name.trim().to_string();
                        let appid = m.appid.clone();
                        if m.cover.trim().is_empty() && !m.cover_busy && !m.search_busy {
                            auto_cover = Some((name.clone(), appid.clone()));
                        }
                        if m.path.trim().is_empty() && !m.path_busy {
                            auto_path = Some((name, appid));
                        }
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
        // 自动识别任务：后台执行，不覆盖已有的路径 / 封面
        if let (Some((name, appid)), Some(m)) = (auto_cover, self.save_game_modal.as_mut()) {
            if !name.is_empty() {
                m.cover_busy = true;
                m.cover_note = "正在刮削封面…".into();
                let gen2 = m.gen;
                self.spawn_save_job(ctx, move || {
                    let result = cover::scrape_cover(&name, appid.as_deref());
                    SaveBgMsg::Cover { gen: gen2, result }
                });
            }
        }
        if let (Some((name, appid)), Some(m)) = (auto_path, self.save_game_modal.as_mut()) {
            if !name.is_empty() {
                m.path_busy = true;
                m.path_note = "正在识别存档位置…".into();
                let gen2 = m.gen;
                self.spawn_save_job(ctx, move || {
                    let result = crate::savedetect::detect_save_for_game(&name, appid.as_deref());
                    SaveBgMsg::Path { gen: gen2, result, manual: false }
                });
            }
        }
        for cid in clicks {
            self.handle_save_modal_action(cid, ctx);
        }
    }
}