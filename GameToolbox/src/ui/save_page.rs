//! 「存档」独立标签页：游戏存档列表（封面 / 名称 / 路径 / 勾选记忆）+ 局域网一键手动同步。
//! 添加 / 编辑游戏弹窗支持：输入名称后自动识别存档文件夹、自动刮削 Steam 封面；失败时可手动选择
//! 文件夹、输入名称搜索封面或上传本地图片作为封面。
use super::pages::panel_card;
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::cover;
use crate::sync::{self, SaveEntry, SaveKind};
use egui::{Align2, Color32, Id, Order, Painter, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::fs;
use std::time::{Duration, Instant};

const ROW_H: f32 = 74.0;
const ROW_GAP: f32 = 6.0;
const TOP_BAR_H: f32 = 42.0;
const SYNC_BTN_H: f32 = 46.0;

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
        });
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_EDIT_SAVE);
        ctx.request_repaint();
    }

    fn open_edit_game_modal(&mut self, idx: usize, ctx: &Context) {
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
            appid: None,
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
        let save_res: Result<(String, Vec<SaveEntry>), String> = (|| {
            let mut st = self.save_store.lock().map_err(|_| "存档数据忙".to_string())?;
            let edit_key = editing.as_deref().map(norm_name);
            let key = norm_name(&name);
            for e in st.entries.iter() {
                let is_self = edit_key
                    .as_deref()
                    .map(|k| norm_name(&e.name) == k)
                    .unwrap_or(false);
                if is_self {
                    continue;
                }
                if norm_name(&e.name) == key {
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
                } else {
                    old_cover = String::new();
                    st.entries.push(SaveEntry {
                        name: name.clone(),
                        path: path.clone(),
                        kind: SaveKind::Folder,
                        sync: true,
                        cover: cover.clone(),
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
                });
            }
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
            ids::SAVE_EDIT_COVER_SEARCH => self.launch_search_job(ctx),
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
        let busy = self.sync.is_busy();
        self.save_peer_ids = peers.iter().map(|p| p.id.clone()).collect();
        let selected_peer = peers
            .iter()
            .find(|p| p.id == self.settings.save_sync_peer)
            .cloned()
            .or_else(|| peers.first().cloned());
        let selected_count = entries.iter().filter(|e| e.sync).count();
        let cover_texs: Vec<Option<egui::TextureId>> = entries
            .iter()
            .map(|e| self.save_cover_texture(&ctx, &e.cover))
            .collect();

        let modal_open = self.save_game_modal.is_some();
        let blocked = modal_open || self.list_scroll.click_blocked(SCROLL_SAVES);
        let mut clicks: Vec<u64> = Vec::new();

        // ---------- 顶部：同步设备选择 + 添加游戏 ----------
        let top_rect = Rect::from_min_size(body.min, egui::vec2(cw, TOP_BAR_H));
        let add_w = 88.0f32;
        let peer_rect = Rect::from_min_max(
            top_rect.min,
            Pos2::new(top_rect.right() - add_w - 8.0, top_rect.bottom()),
        );
        let add_rect = Rect::from_min_size(
            Pos2::new(top_rect.right() - add_w, top_rect.top()),
            egui::vec2(add_w, TOP_BAR_H),
        );
        {
            let id = ids::SAVE_PEER_SELECT;
            let resp = ui.interact(peer_rect, Id::new(id), Sense::click());
            let focused = self.nav.register(id, peer_rect);
            if resp.clicked() && !blocked && !busy {
                self.nav.focus(id);
                clicks.push(id);
            }
            let online = selected_peer.is_some();
            panel_card(&p, peer_rect, CARD2, BORDER);
            let dot = Pos2::new(peer_rect.left() + 16.0, peer_rect.center().y);
            p.circle_filled(dot, 4.2, if online { GREEN } else { alpha(TEXT3, 150) });
            let text_x = peer_rect.left() + 29.0;
            let right_reserve = if peers.len() > 1 { 26.0 } else { 10.0 };
            let max_w = (peer_rect.right() - right_reserve - text_x).max(40.0);
            match &selected_peer {
                Some(peer) => {
                    let label = format!("{}  ·  {}", peer.name, peer.ip);
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y),
                        Align2::LEFT_CENTER,
                        &label,
                        bold(11.8),
                        TEXT,
                        max_w,
                    );
                }
                None => {
                    text_elided(
                        &p,
                        Pos2::new(text_x, peer_rect.center().y),
                        Align2::LEFT_CENTER,
                        "未发现局域网设备",
                        prop(11.5),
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

        // ---------- 底部：已选统计 + 一键同步 ----------
        let sync_btn = Rect::from_min_size(
            Pos2::new(body.left(), body.bottom() - SYNC_BTN_H),
            egui::vec2(cw, SYNC_BTN_H),
        );
        let caption = if entries.is_empty() {
            String::new()
        } else if selected_count == 0 {
            "未勾选游戏".to_string()
        } else {
            format!("已勾选 {} 个游戏", selected_count)
        };
        if !caption.is_empty() {
            p.text(
                Pos2::new(body.center().x, sync_btn.top() - 12.0),
                Align2::CENTER_CENTER,
                &caption,
                prop(10.2),
                TEXT3,
            );
        }
        let can_sync = !entries.is_empty() && selected_count > 0 && !peers.is_empty();
        let (sync_label, sync_kind, sync_icon) = if busy {
            ("同步中…", BtnKind::Soft, "clock")
        } else {
            ("一键同步", if can_sync { BtnKind::Primary } else { BtnKind::Soft }, "sync")
        };
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SAVE_SYNC_NOW,
            sync_btn,
            !busy && !modal_open,
            sync_kind,
            Some(sync_icon),
            sync_label,
        ) {
            self.pending_actions.push(ids::SAVE_SYNC_NOW);
        }

        // ---------- 游戏列表 ----------
        let list_top = top_rect.bottom() + 8.0;
        let list_bottom = (sync_btn.top() - 24.0).max(list_top + 90.0);
        let list_rect = Rect::from_min_max(
            Pos2::new(body.left(), list_top),
            Pos2::new(body.right(), list_bottom),
        );
        panel_card(&p, list_rect, CARD, BORDER);

        if entries.is_empty() {
            let cy = list_rect.center().y - 12.0;
            let ic = Rect::from_center_size(Pos2::new(list_rect.center().x, cy - 22.0), egui::vec2(54.0, 54.0));
            p.rect_filled(ic, Rounding::same(16.0), BLUE_BG);
            draw_icon(&p, "folder", ic.center(), 12.0, BLUE, 1.9);
            p.text(
                Pos2::new(list_rect.center().x, cy + 30.0),
                Align2::CENTER_CENTER,
                "还没有添加游戏",
                bold(13.0),
                TEXT2,
            );
            p.text(
                Pos2::new(list_rect.center().x, cy + 52.0),
                Align2::CENTER_CENTER,
                "点右上角「添加」选择存档文件夹与封面",
                prop(10.5),
                TEXT3,
            );
        } else {
            let view = list_rect.shrink(8.0);
            let view_h = view.height();
            let stride = ROW_H + ROW_GAP;
            let total_h = (entries.len() as f32 * stride - ROW_GAP).max(0.0);
            let max_scroll = (total_h - view_h).max(0.0);
            let track = Rect::from_min_max(
                Pos2::new(list_rect.right() - 9.0, list_rect.top() + 8.0),
                Pos2::new(list_rect.right(), list_rect.bottom() - 8.0),
            );
            if self.list_scroll.focus_changed(SCROLL_SAVES, self.nav.current()) {
                if let Some(cur) = self.nav.current() {
                    if let Some(idx) = ids::save_row_idx(cur) {
                        let top = idx as f32 * stride;
                        if top < self.save_sync_scroll {
                            self.save_sync_scroll = top;
                        }
                        if top + ROW_H > self.save_sync_scroll + view_h {
                            self.save_sync_scroll = top + ROW_H - view_h;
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
            let clipped = p.with_clip_rect(list_rect.shrink(2.0));
            let nav = &mut self.nav;
            for (i, e) in entries.iter().enumerate() {
                let top = view.top() + i as f32 * stride - self.save_sync_scroll;
                let rr = Rect::from_min_max(
                    Pos2::new(view.left(), top),
                    Pos2::new(view.right() - 6.0, top + ROW_H),
                );
                let toggle_id = ids::save_toggle_id(i);
                let edit_id = ids::save_row_edit_id(i);
                let del_id = ids::save_row_del_id(i);
                let actions_w = 64.0f32;
                let toggle_rect = Rect::from_min_max(
                    rr.min,
                    Pos2::new(rr.right() - actions_w - 2.0, rr.bottom()),
                );
                let bw = 28.0f32;
                let bh = 28.0f32;
                let gap = 6.0f32;
                let bx = rr.right() - 8.0 - bw * 2.0 - gap;
                let edit_rect = Rect::from_center_size(Pos2::new(bx + bw * 0.5, rr.center().y), egui::vec2(bw, bh));
                let del_rect = Rect::from_center_size(
                    Pos2::new(bx + bw + gap + bw * 0.5, rr.center().y),
                    egui::vec2(bw, bh),
                );
                if rr.bottom() < view.top() - 4.0 || rr.top() > view.bottom() + 4.0 {
                    // 屏幕外的行也登记控件矩形：手柄 / 键盘方向键可以把焦点移过去，下一帧自动滚入视野
                    nav.register(toggle_id, toggle_rect);
                    nav.register(edit_id, edit_rect);
                    nav.register(del_id, del_rect);
                    continue;
                }
                let hovered_toggle = pointer_pos
                    .map(|pos| toggle_rect.contains(pos) && view.contains(pos))
                    .unwrap_or(false);
                let resp = ui.interact(toggle_rect, Id::new(toggle_id), Sense::click());
                let focused_toggle = nav.register(toggle_id, toggle_rect);
                if resp.clicked() && !blocked {
                    nav.focus(toggle_id);
                    clicks.push(toggle_id);
                }
                let hover_t = anim_bool(ui.ctx(), Id::new(("save_row_hover", toggle_id)), hovered_toggle, 0.10);
                let sel_t = anim_bool(ui.ctx(), Id::new(("save_row_sel", toggle_id)), e.sync, 0.14);
                let base_fill = mix(CARD2, CARD_HOVER, hover_t);
                let fill = mix(base_fill, BLUE_BG, 0.55 * sel_t);
                let base_stroke = mix(BORDER, BORDER_LIGHT, hover_t);
                let stroke = mix(base_stroke, BLUE, 0.55 * sel_t);
                clipped.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));

                // 勾选框
                let cb_center = Pos2::new(rr.left() + 22.0, rr.center().y);
                let cb = Rect::from_center_size(cb_center, egui::vec2(22.0, 22.0));
                if e.sync {
                    clipped.rect_filled(cb, Rounding::same(6.0), BLUE);
                    draw_icon(&clipped, "check", cb.center(), 4.8, Color32::WHITE, 1.8);
                } else {
                    clipped.rect(cb, Rounding::same(6.0), Color32::TRANSPARENT, Stroke::new(1.4_f32, BORDER_LIGHT));
                }

                // 封面
                let cover_rect = Rect::from_min_size(
                    Pos2::new(rr.left() + 42.0, rr.center().y - 25.0),
                    egui::vec2(88.0, 50.0),
                );
                clipped.rect_filled(cover_rect, Rounding::same(6.0), CARD3);
                if let Some(Some(tex)) = cover_texs.get(i) {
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
                        9.0,
                        alpha(TEXT3, 180),
                        1.6,
                    );
                }

                // 名称 / 路径
                let text_x = cover_rect.right() + 8.0;
                let text_max_w = (toggle_rect.right() - 6.0 - text_x).max(30.0);
                let name_color = mix(TEXT2, TEXT, sel_t);
                text_elided(
                    &clipped,
                    Pos2::new(text_x, rr.center().y - 10.0),
                    Align2::LEFT_CENTER,
                    &e.name,
                    bold(12.2),
                    name_color,
                    text_max_w,
                );
                text_elided(
                    &clipped,
                    Pos2::new(text_x, rr.center().y + 11.0),
                    Align2::LEFT_CENTER,
                    &e.path,
                    prop(9.6),
                    TEXT3,
                    text_max_w,
                );

                // 编辑 / 删除
                if icon_button(ui, &clipped, nav, edit_id, edit_rect, "edit", TEXT2, !modal_open) {
                    clicks.push(edit_id);
                }
                if icon_button(ui, &clipped, nav, del_id, del_rect, "trash", alpha(RED, 210), !modal_open) {
                    clicks.push(del_id);
                }
                focus_ring(ui, &clipped, toggle_id, toggle_rect, 10.0, focused_toggle);
            }
            ui.set_clip_rect(prev_clip);
            scroll_draw(&p, &self.list_scroll, SCROLL_SAVES, track, self.save_sync_scroll, view_h, total_h);
        }

        for cid in clicks {
            self.handle_save_page_action(cid, &ctx);
        }
    }

    pub(super) fn handle_save_page_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::SAVE_ADD => self.open_add_game_modal(ctx),
            ids::SAVE_SYNC_NOW => self.start_save_sync(ctx),
            ids::SAVE_PEER_SELECT => self.select_next_save_peer(ctx),
            _ => {
                if let Some(idx) = ids::save_toggle_idx(id) {
                    self.toggle_save_sync(idx, ctx);
                } else if let Some(idx) = ids::save_row_edit_idx(id) {
                    self.open_edit_game_modal(idx, ctx);
                } else if let Some(idx) = ids::save_row_del_idx(id) {
                    self.delete_save_entry(idx, ctx);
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

        let cover_tex = self.save_cover_texture(ctx, &modal_cover);

        let cw = (area.width() - 24.0).max(280.0);
        let base_h = 360.0f32;
        let results_h = if results_open { 144.0 } else { 0.0 };
        let card_h = base_h + results_h;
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
                if focus_pending {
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
                let name_resp = ui.put(name_rect.shrink2(egui::vec2(10.0, 5.0)), name_te);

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
                let aw = (inner_w - 8.0) * 0.5;
                let cancel_b = Rect::from_min_size(Pos2::new(inner_x, act_y), egui::vec2(aw, 42.0));
                let save_b = Rect::from_min_size(Pos2::new(cancel_b.right() + 8.0, act_y), egui::vec2(aw, 42.0));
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