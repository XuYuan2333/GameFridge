//! 存档同步弹窗：管理本机存档（添加 / 编辑 / 删除）+ 添加对方存档 + 存档编辑表单。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::sync::{self, RemoteSaveInfo, SaveEntry, SaveKind};
use egui::{Align2, Color32, Id, Order, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::collections::HashSet;
use std::time::Duration;

const SAVE_ROW_H: f32 = 58.0;
const SAVE_ROW_GAP: f32 = 6.0;
const REMOTE_ROW_H: f32 = 48.0;
const REMOTE_ROW_GAP: f32 = 6.0;

pub(crate) struct SaveEdit {
    /// 编辑已有条目时的原名称（None 表示新增）
    pub orig_name: Option<String>,
    pub name: String,
    pub path: String,
    pub error: Option<String>,
    pub focus_pending: bool,
}

fn norm_key(s: &str) -> String {
    s.trim().to_lowercase()
}

impl App {
    // ============================================================ 打开 / 关闭

    pub(super) fn open_save_manage_modal(&mut self, ctx: &Context) {
        self.save_edit = None;
        self.save_modal = true;
        self.save_manage_scroll = 0.0;
        self.list_scroll.cancel_for(SCROLL_SAVES);
        self.nav.reset_base();
        self.nav.focus(ids::SAVE_MANAGE_DETECT);
        // 还没有存档时自动识别一次已安装游戏（显式点按钮可重新识别；无结果不弹错误提示）
        let empty = self
            .save_store
            .lock()
            .map(|s| s.entries.is_empty())
            .unwrap_or(false);
        if empty {
            self.start_save_detect(ctx, true);
        }
        ctx.request_repaint();
    }

    pub(super) fn close_save_modal(&mut self, ctx: &Context) {
        self.save_modal = false;
        self.save_edit = None;
        self.save_manage_scroll = 0.0;
        self.list_scroll.cancel_for(SCROLL_SAVES);
        self.nav.reset_base();
        self.nav.focus(ids::SET_SAVE_MANAGE);
        ctx.request_repaint();
    }

    fn open_save_edit(&mut self, edit: SaveEdit, ctx: &Context) {
        self.save_edit = Some(edit);
        self.nav.reset_base();
        ctx.request_repaint();
    }

    pub(super) fn cancel_save_edit(&mut self, ctx: &Context) {
        self.save_edit = None;
        if self.save_modal {
            self.nav.reset_base();
            self.nav.focus(ids::SAVE_MANAGE_ADD);
        }
        ctx.request_repaint();
    }

    fn selected_save_peer(&self) -> Option<crate::sync::PeerView> {
        if !self.settings.save_sync_enabled {
            return None;
        }
        let peers = self.sync.peers();
        peers
            .iter()
            .find(|p| p.id == self.settings.save_sync_peer)
            .cloned()
            .or_else(|| peers.first().cloned())
    }

    fn remote_unpaired_saves(&self, entries: &[SaveEntry]) -> Vec<RemoteSaveInfo> {
        let Some(peer) = self.selected_save_peer() else {
            return Vec::new();
        };
        let local_names: HashSet<String> = entries.iter().map(|e| norm_key(&e.name)).collect();
        self.sync
            .remote_saves(&peer.id)
            .into_iter()
            .filter(|r| r.kind == SaveKind::Folder && !local_names.contains(&norm_key(&r.name)))
            .collect()
    }

    // ============================================================ 弹窗动作

    // ============================================================ 自动识别游戏存档

    fn start_save_detect(&mut self, ctx: &Context, auto: bool) {
        if self.save_detect_busy {
            return;
        }
        self.save_detect_busy = true;
        self.save_detect_auto = auto;
        let tx = self.save_detect_tx.clone();
        let repaint_ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gt-save-detect".into())
            .spawn(move || {
                let out = crate::savedetect::scan_detected_saves();
                let _ = tx.send(out);
                repaint_ctx.request_repaint();
            });
        if spawned.is_err() {
            self.save_detect_busy = false;
            self.save_detect_auto = false;
            self.toast("无法启动存档识别", true);
        }
        ctx.request_repaint();
    }

    pub(super) fn poll_save_detect(&mut self, ctx: &Context) {
        loop {
            match self.save_detect_rx.try_recv() {
                Ok(out) => {
                    self.save_detect_busy = false;
                    let auto = self.save_detect_auto;
                    self.save_detect_auto = false;
                    self.apply_detected_saves(out, auto);
                    ctx.request_repaint();
                }
                Err(_) => break,
            }
        }
    }

    fn apply_detected_saves(&mut self, out: crate::savedetect::DetectOutcome, auto_silent: bool) {
        if out.installed == 0 {
            if !auto_silent {
                self.toast("未发现已安装游戏", true);
            }
            return;
        }
        if out.detected.is_empty() {
            if !auto_silent {
                self.toast("未识别到可用存档目录", true);
            }
            return;
        }
        let mut added = 0usize;
        let mut kept = 0usize;
        let mut capped = false;
        let store = self.save_store.clone();
        let Ok(mut st) = store.lock() else {
            self.toast("识别结果保存失败：存档数据忙", true);
            return;
        };
        let mut changed = false;
        for d in out.detected {
            let name = sync::sanitize_save_name(&d.name);
            let path = sync::normalize_win_path(&d.path);
            if name.is_empty() || path.is_empty() || sync::validate_save_folder(&path).is_err() {
                continue;
            }
            let key = norm_key(&name);
            let same_path = st
                .entries
                .iter()
                .position(|e| sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&path));
            if let Some(idx) = same_path {
                if norm_key(&st.entries[idx].name) == key {
                    let before = st.ignored.len();
                    st.ignored.retain(|k| *k != key);
                    if st.ignored.len() != before {
                        changed = true;
                    }
                }
                kept += 1;
                continue;
            }
            if let Some(idx) = st.entries.iter().position(|e| norm_key(&e.name) == key) {
                let old_exists = std::path::Path::new(&st.entries[idx].path).exists();
                if st.entries[idx].auto && !old_exists {
                    st.entries[idx].path = path;
                    st.entries[idx].kind = SaveKind::Folder;
                    st.entries[idx].auto = true;
                    st.ignored.retain(|k| *k != key);
                    changed = true;
                    added += 1;
                } else {
                    // 用户已有同名条目（手动配置或旧路径仍有效）：保留原配置
                    kept += 1;
                }
                continue;
            }
            if st.entries.len() >= 256 {
                capped = true;
                continue;
            }
            st.entries.push(SaveEntry {
                name,
                path,
                kind: SaveKind::Folder,
                auto: true,
            });
            st.ignored.retain(|k| *k != key);
            changed = true;
            added += 1;
        }
        if changed {
            st.save();
        }
        drop(st);
        if added > 0 {
            if self.save_modal {
                self.save_manage_scroll = 0.0;
            }
            if kept > 0 {
                self.toast(
                    format!("已识别 {} 项存档，新增 {} 项", added + kept, added),
                    false,
                );
            } else {
                self.toast(format!("已新增 {} 项存档", added), false);
            }
        } else if capped {
            if !auto_silent {
                self.toast("存档数量已达上限，无法继续添加", true);
            }
        } else if kept > 0 {
            if !auto_silent {
                self.toast(format!("识别到的 {} 项存档已在列表中", kept), false);
            }
        } else if !auto_silent {
            self.toast("未识别到可用存档目录", true);
        }
    }

    pub(super) fn handle_save_edit_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::SAVE_EDIT_PICK_FOLDER => {
                if let Some(p) = self.pick_folder_guarded() {
                    if let Some(ed) = self.save_edit.as_mut() {
                        ed.path = sync::normalize_win_path(&p);
                        ed.error = None;
                    }
                    ctx.request_repaint();
                }
            }
            ids::SAVE_EDIT_SAVE => self.confirm_save_edit(ctx),
            ids::SAVE_EDIT_CANCEL => self.cancel_save_edit(ctx),
            _ => {}
        }
    }

    pub(super) fn handle_save_manage_action(&mut self, id: u64, ctx: &Context) {
        if id == ids::SAVE_MANAGE_CLOSE {
            self.close_save_modal(ctx);
            return;
        }
        if id == ids::SAVE_MANAGE_DETECT {
            self.start_save_detect(ctx, false);
            return;
        }
        if id == ids::SAVE_MANAGE_ADD {
            self.open_save_edit(
                SaveEdit {
                    orig_name: None,
                    name: String::new(),
                    path: String::new(),
                    error: None,
                    focus_pending: true,
                },
                ctx,
            );
            return;
        }
        if let Some(idx) = ids::save_edit_idx(id) {
            let entry = self
                .save_store
                .lock()
                .ok()
                .and_then(|s| s.entries.get(idx).cloned());
            if let Some(e) = entry {
                self.open_save_edit(
                    SaveEdit {
                        orig_name: Some(e.name.clone()),
                        name: e.name,
                        path: e.path,
                        error: None,
                        focus_pending: false,
                    },
                    ctx,
                );
            }
            return;
        }
        if let Some(idx) = ids::save_del_idx(id) {
            let removed = {
                match self.save_store.lock() {
                    Ok(mut st) => {
                        if idx < st.entries.len() {
                            let e = st.entries.remove(idx);
                            let key = norm_key(&e.name);
                            if !st.ignored.iter().any(|k| *k == key) {
                                st.ignored.push(key);
                            }
                            st.save();
                            Some(e.name)
                        } else {
                            None
                        }
                    }
                    Err(_) => None,
                }
            };
            if let Some(name) = removed {
                self.toast(format!("已删除存档：{}", name), false);
                self.nav.focus(ids::SAVE_MANAGE_ADD);
                ctx.request_repaint();
            }
            return;
        }
        if let Some(idx) = ids::save_remote_add_idx(id) {
            let entries = self
                .save_store
                .lock()
                .map(|s| s.entries.clone())
                .unwrap_or_default();
            let unpaired = self.remote_unpaired_saves(&entries);
            if let Some(r) = unpaired.get(idx).cloned() {
                self.open_save_edit(
                    SaveEdit {
                        orig_name: None,
                        name: r.name,
                        path: String::new(),
                        error: None,
                        focus_pending: true,
                    },
                    ctx,
                );
            }
        }
    }

    pub(super) fn confirm_save_edit(&mut self, ctx: &Context) {
        let Some(mut ed) = self.save_edit.take() else {
            return;
        };
        let name = sync::sanitize_save_name(&ed.name);
        if name.is_empty() {
            ed.error = Some("请填写游戏名称".into());
            self.save_edit = Some(ed);
            ctx.request_repaint();
            return;
        }
        let path_raw = ed.path.trim().to_string();
        if let Err(e) = sync::validate_save_folder(&path_raw) {
            ed.error = Some(e);
            self.save_edit = Some(ed);
            ctx.request_repaint();
            return;
        }
        let norm_path = sync::normalize_win_path(&path_raw);
        let check: Result<(), String> = match self.save_store.lock() {
            Ok(st) => {
                let is_orig = |e: &SaveEntry| -> bool {
                    ed.orig_name
                        .as_deref()
                        .map(|orig| orig.eq_ignore_ascii_case(&e.name))
                        .unwrap_or(false)
                };
                let dup_name = st
                    .entries
                    .iter()
                    .any(|e| !is_orig(e) && norm_key(&e.name) == norm_key(&name));
                if dup_name {
                    Err("已存在同名存档".into())
                } else {
                    let dup_path = st.entries.iter().any(|e| {
                        !is_orig(e)
                            && sync::normalize_win_path(&e.path).eq_ignore_ascii_case(&norm_path)
                    });
                    if dup_path {
                        Err("该路径已添加到其它存档".into())
                    } else {
                        Ok(())
                    }
                }
            }
            Err(_) => Err("存档数据忙".into()),
        };
        if let Err(e) = check {
            ed.error = Some(e);
            self.save_edit = Some(ed);
            ctx.request_repaint();
            return;
        }
        let saved_name = name.clone();
        let write_ok = match self.save_store.lock() {
            Ok(mut st) => {
                let mut updated = false;
                if let Some(orig) = ed.orig_name.as_deref() {
                    if let Some(entry) = st
                        .entries
                        .iter_mut()
                        .find(|e| e.name.eq_ignore_ascii_case(orig))
                    {
                        entry.name = name.clone();
                        entry.path = norm_path.clone();
                        entry.kind = SaveKind::Folder;
                        entry.auto = false;
                        updated = true;
                    }
                }
                if !updated {
                    st.entries.push(SaveEntry {
                        name: name.clone(),
                        path: norm_path.clone(),
                        kind: SaveKind::Folder,
                        auto: false,
                    });
                }
                st.save();
                true
            }
            Err(_) => false,
        };
        if write_ok {
            if let Ok(mut st) = self.save_store.lock() {
                let key = norm_key(&saved_name);
                let before = st.ignored.len();
                st.ignored.retain(|k| *k != key);
                if st.ignored.len() != before {
                    st.save();
                }
            }
        }
        if !write_ok {
            ed.error = Some("保存失败：存档数据忙".into());
            self.save_edit = Some(ed);
            ctx.request_repaint();
            return;
        }
        self.save_edit = None;
        self.toast(format!("已保存存档：{}", saved_name), false);
        if self.save_modal {
            self.nav.reset_base();
            self.nav.focus(ids::SAVE_MANAGE_ADD);
        }
        ctx.request_repaint();
    }

    // ============================================================ 管理存档弹窗

    pub(super) fn draw_save_manage_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        if !self.save_modal || self.save_edit.is_some() {
            return;
        }
        let entries: Vec<SaveEntry> = self
            .save_store
            .lock()
            .map(|s| s.entries.clone())
            .unwrap_or_default();
        let remote_peer = self.selected_save_peer();
        let remote_unpaired = self.remote_unpaired_saves(&entries);
        let detect_busy = self.save_detect_busy;
        let cw = (area.width() - 24.0).max(260.0);
        let view_max_h = (area.height() - 24.0 - 160.0).max(120.0);
        let local_block_h = if entries.is_empty() {
            46.0
        } else {
            entries.len() as f32 * SAVE_ROW_H + (entries.len() as f32 - 1.0).max(0.0) * SAVE_ROW_GAP
        };
        let remote_block_h = if remote_unpaired.is_empty() {
            0.0
        } else {
            34.0 + remote_unpaired.len() as f32 * (REMOTE_ROW_H + REMOTE_ROW_GAP)
        };
        let raw_content_h = local_block_h + remote_block_h + 6.0;
        let list_view_h = raw_content_h.min(view_max_h).max(46.0);
        let content_h = raw_content_h.max(list_view_h);
        let card_h = 158.0 + list_view_h;
        let t = if animations_enabled() && self.modal_kind == 10 {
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
        let detect_rect = Rect::from_min_size(
            Pos2::new(card.left() + 10.0, card.top() + 46.0),
            egui::vec2(cw - 20.0, 42.0),
        );
        let list_top = card.top() + 96.0;
        let viewport = Rect::from_min_size(
            Pos2::new(card.left() + 10.0, list_top),
            egui::vec2(cw - 20.0, list_view_h),
        );
        let track = Rect::from_min_max(
            Pos2::new(card.right() - 10.0, list_top + 2.0),
            Pos2::new(card.right() - 2.0, list_top + list_view_h - 2.0),
        );
        let content_w = (viewport.width() - 8.0).max(100.0);
        let btn_y = list_top + list_view_h + 10.0;
        let bw = (cw - 20.0 - 8.0) * 0.5;
        let close_rect = Rect::from_min_size(Pos2::new(card.left() + 10.0, btn_y), egui::vec2(bw, 42.0));
        let add_rect = Rect::from_min_size(Pos2::new(close_rect.right() + 8.0, btn_y), egui::vec2(bw, 42.0));

        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let list_scroll = &mut self.list_scroll;
        let scroll_off = &mut self.save_manage_scroll;
        let local_count = entries.len();
        let total_count = local_count + remote_unpaired.len();

        egui::Area::new(Id::new("save_manage_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF3u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));
                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 27.0),
                    Align2::LEFT_CENTER,
                    "管理存档",
                    bold(15.5),
                    TEXT,
                );
                p.text(
                    Pos2::new(card.right() - 18.0, card.top() + 27.0),
                    Align2::RIGHT_CENTER,
                    format!("{} 项", total_count),
                    prop(10.5),
                    TEXT3,
                );
                let detect_label = if detect_busy {
                    "正在识别已安装游戏…"
                } else {
                    "自动识别游戏存档"
                };
                if button(
                    ui,
                    &p,
                    nav,
                    ids::SAVE_MANAGE_DETECT,
                    detect_rect,
                    !detect_busy,
                    BtnKind::Primary,
                    Some("search"),
                    detect_label,
                ) {
                    clicks.push(ids::SAVE_MANAGE_DETECT);
                }

                // 滚动列表（本机存档 + 对方未配对存档）
                *scroll_off = (*scroll_off).clamp(0.0, (content_h - list_view_h).max(0.0));
                scroll_begin(
                    ui,
                    list_scroll,
                    SCROLL_SAVES,
                    viewport,
                    track,
                    scroll_off,
                    list_view_h,
                    content_h,
                    true,
                );
                let orig_clip = ui.clip_rect();
                let clip = orig_clip.intersect(viewport);
                ui.set_clip_rect(clip);
                let pc = p.with_clip_rect(clip);
                let ptr_in = ui
                    .ctx()
                    .pointer_interact_pos()
                    .map(|pos| viewport.contains(pos))
                    .unwrap_or(false);
                let base_y = viewport.top() - *scroll_off;

                if entries.is_empty() {
                    let empty = Rect::from_min_size(
                        Pos2::new(viewport.left(), base_y),
                        egui::vec2(content_w, 46.0),
                    );
                    if empty.bottom() > viewport.top() && empty.top() < viewport.bottom() {
                        pc.rect(empty, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
                        pc.text(empty.center(), Align2::CENTER_CENTER, "还没有存档", prop(11.5), TEXT2);
                    }
                } else {
                    for (i, e) in entries.iter().enumerate() {
                        let y = base_y + i as f32 * (SAVE_ROW_H + SAVE_ROW_GAP);
                        let row = Rect::from_min_size(
                            Pos2::new(viewport.left(), y),
                            egui::vec2(content_w, SAVE_ROW_H),
                        );
                        if row.bottom() < viewport.top() || row.top() > viewport.bottom() {
                            continue;
                        }
                        let rid = 0x5A00_0000u64 + i as u64;
                        let resp = ui.interact(row, Id::new(rid), Sense::click());
                        let hovered = resp.hovered() && ptr_in;
                        let hover_t = anim_bool(ui.ctx(), Id::new(("save_row_hover", i)), hovered, 0.10);
                        pc.rect(
                            row,
                            Rounding::same(9.0),
                            mix(CARD2, CARD_HOVER, hover_t),
                            Stroke::new(1.0_f32, mix(BORDER, BORDER_LIGHT, hover_t)),
                        );
                        let edit_b = Rect::from_min_size(
                            Pos2::new(row.right() - 8.0 - 34.0 - 6.0 - 34.0, row.center().y - 17.0),
                            egui::vec2(34.0, 34.0),
                        );
                        let del_b = Rect::from_min_size(
                            Pos2::new(row.right() - 8.0 - 34.0, row.center().y - 17.0),
                            egui::vec2(34.0, 34.0),
                        );
                        if e.auto {
                            let tag = Rect::from_min_size(
                                Pos2::new(edit_b.left() - 6.0 - 36.0, row.top() + 9.0),
                                egui::vec2(36.0, 18.0),
                            );
                            pc.rect_filled(tag, Rounding::same(5.0), BLUE_BG);
                            pc.text(tag.center(), Align2::CENTER_CENTER, "自动", prop(9.5), BLUE);
                        }
                        let name_right = if e.auto {
                            edit_b.left() - 6.0 - 36.0 - 6.0
                        } else {
                            edit_b.left() - 8.0
                        };
                        text_elided(
                            &pc,
                            Pos2::new(row.left() + 12.0, row.top() + 18.0),
                            Align2::LEFT_CENTER,
                            &e.name,
                            bold(12.5),
                            TEXT,
                            (name_right - (row.left() + 12.0)).max(40.0),
                        );
                        text_elided(
                            &pc,
                            Pos2::new(row.left() + 12.0, row.top() + 40.0),
                            Align2::LEFT_CENTER,
                            &e.path,
                            prop(10.0),
                            TEXT3,
                            (edit_b.left() - 8.0 - (row.left() + 12.0)).max(40.0),
                        );
                        if button(ui, &pc, nav, ids::save_edit_id(i), edit_b, true, BtnKind::Soft, Some("tune"), "") {
                            clicks.push(ids::save_edit_id(i));
                        }
                        if button(ui, &pc, nav, ids::save_del_id(i), del_b, true, BtnKind::Ghost, Some("close"), "") {
                            clicks.push(ids::save_del_id(i));
                        }
                    }
                }

                if !remote_unpaired.is_empty() {
                    let local_h = if entries.is_empty() {
                        46.0
                    } else {
                        local_count as f32 * SAVE_ROW_H + (local_count as f32 - 1.0).max(0.0) * SAVE_ROW_GAP
                    };
                    let sec_y = base_y + local_h + 6.0;
                    let header = Rect::from_min_size(
                        Pos2::new(viewport.left() + 2.0, sec_y),
                        egui::vec2(content_w - 2.0, 28.0),
                    );
                    if header.bottom() > viewport.top() && header.top() < viewport.bottom() {
                        let pname = remote_peer
                            .as_ref()
                            .map(|p| p.name.as_str())
                            .unwrap_or("对方");
                        text_elided(
                            &pc,
                            Pos2::new(header.left(), header.center().y),
                            Align2::LEFT_CENTER,
                            &format!("对方存档 · {}", pname),
                            bold(11.5),
                            TEXT2,
                            header.width(),
                        );
                    }
                    for (j, r) in remote_unpaired.iter().enumerate() {
                        let y = sec_y + 34.0 + j as f32 * (REMOTE_ROW_H + REMOTE_ROW_GAP);
                        let row = Rect::from_min_size(
                            Pos2::new(viewport.left(), y),
                            egui::vec2(content_w, REMOTE_ROW_H),
                        );
                        if row.bottom() < viewport.top() || row.top() > viewport.bottom() {
                            continue;
                        }
                        pc.rect(
                            row,
                            Rounding::same(9.0),
                            CARD2,
                            Stroke::new(1.0_f32, BORDER),
                        );
                        let add_b = Rect::from_min_size(
                            Pos2::new(row.right() - 8.0 - 62.0, row.center().y - 16.0),
                            egui::vec2(62.0, 32.0),
                        );
                        text_elided(
                            &pc,
                            Pos2::new(row.left() + 12.0, row.top() + 16.0),
                            Align2::LEFT_CENTER,
                            &r.name,
                            bold(12.2),
                            TEXT,
                            (add_b.left() - 8.0 - (row.left() + 12.0)).max(40.0),
                        );
                        let show_path = r
                            .token
                            .clone()
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| r.path.clone());
                        text_elided(
                            &pc,
                            Pos2::new(row.left() + 12.0, row.top() + 35.0),
                            Align2::LEFT_CENTER,
                            &show_path,
                            prop(10.0),
                            TEXT3,
                            (add_b.left() - 8.0 - (row.left() + 12.0)).max(40.0),
                        );
                        if button(ui, &pc, nav, ids::save_remote_add_id(j), add_b, true, BtnKind::Soft, Some("plus"), "添加") {
                            clicks.push(ids::save_remote_add_id(j));
                        }
                    }
                }
                ui.set_clip_rect(orig_clip);
                scroll_draw(&p, list_scroll, SCROLL_SAVES, track, *scroll_off, list_view_h, content_h);

                if button(ui, &p, nav, ids::SAVE_MANAGE_CLOSE, close_rect, true, BtnKind::Ghost, None, "关闭") {
                    clicks.push(ids::SAVE_MANAGE_CLOSE);
                }
                if button(ui, &p, nav, ids::SAVE_MANAGE_ADD, add_rect, true, BtnKind::Soft, Some("plus"), "添加存档") {
                    clicks.push(ids::SAVE_MANAGE_ADD);
                }
            });

        for cid in clicks {
            self.handle_action(cid, ctx);
        }
    }

    // ============================================================ 存档编辑弹窗

    pub(super) fn draw_save_edit_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some(ed_ref) = self.save_edit.as_ref() else {
            return;
        };
        let mut name_buf = ed_ref.name.clone();
        let mut path_buf = ed_ref.path.clone();
        let focus_pending = ed_ref.focus_pending;
        let error = ed_ref.error.clone();
        let is_edit = ed_ref.orig_name.is_some();

        let cw = (area.width() - 24.0).max(260.0);
        let card_h = 300.0f32;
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
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;

        egui::Area::new(Id::new("save_edit_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF4u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));
                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 27.0),
                    Align2::LEFT_CENTER,
                    if is_edit { "编辑存档" } else { "添加存档" },
                    bold(15.5),
                    TEXT,
                );

                // 名称
                let name_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 18.0, card.top() + 50.0),
                    egui::vec2(cw - 36.0, 48.0),
                );
                p.rect(name_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                // 路径
                let path_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 18.0, card.top() + 106.0),
                    egui::vec2(cw - 36.0, 48.0),
                );
                p.rect(path_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));

                let name_id = Id::new("save_edit_name");
                let path_id = Id::new("save_edit_path");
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
                    .font(prop(12.5))
                    .text_color(TEXT)
                    .hint_text(egui::RichText::new("游戏名称").color(TEXT3).font(prop(11.5)));
                let name_resp = ui.put(name_rect.shrink2(egui::vec2(10.0, 6.0)), name_te);

                let path_te = egui::TextEdit::singleline(&mut path_buf)
                    .id(path_id)
                    .frame(false)
                    .char_limit(400)
                    .desired_width(f32::INFINITY)
                    .vertical_align(egui::Align::Center)
                    .font(prop(11.5))
                    .text_color(TEXT)
                    .hint_text(egui::RichText::new("本机存档路径").color(TEXT3).font(prop(11.0)));
                let path_resp = ui.put(path_rect.shrink2(egui::vec2(10.0, 6.0)), path_te);
                // 回车保存（与名称输入弹窗一致：交给输入框处理，避免打断中文输入法上屏）
                if ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && (name_resp.lost_focus() || path_resp.lost_focus())
                {
                    clicks.push(ids::SAVE_EDIT_SAVE);
                }

                // 存档按整个文件夹同步：只提供选择文件夹
                let pick_y = card.top() + 164.0;
                let folder_b = Rect::from_min_size(
                    Pos2::new(card.left() + 18.0, pick_y),
                    egui::vec2(cw - 36.0, 42.0),
                );
                let folder_kind = if !path_buf.trim().is_empty() { BtnKind::Primary } else { BtnKind::Soft };
                if button(ui, &p, nav, ids::SAVE_EDIT_PICK_FOLDER, folder_b, true, folder_kind, Some("folder"), "选择存档文件夹") {
                    clicks.push(ids::SAVE_EDIT_PICK_FOLDER);
                }

                if let Some(err) = &error {
                    text_elided(
                        &p,
                        Pos2::new(card.left() + 18.0, card.top() + 223.0),
                        Align2::LEFT_CENTER,
                        err,
                        prop(10.5),
                        RED,
                        cw - 36.0,
                    );
                }

                let act_y = card.top() + 244.0;
                let aw = (cw - 36.0 - 8.0) * 0.5;
                let cancel_b = Rect::from_min_size(Pos2::new(card.left() + 18.0, act_y), egui::vec2(aw, 42.0));
                let save_b = Rect::from_min_size(Pos2::new(cancel_b.right() + 8.0, act_y), egui::vec2(aw, 42.0));
                if button(ui, &p, nav, ids::SAVE_EDIT_CANCEL, cancel_b, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::SAVE_EDIT_CANCEL);
                }
                if button(ui, &p, nav, ids::SAVE_EDIT_SAVE, save_b, true, BtnKind::Primary, Some("check"), "保存") {
                    clicks.push(ids::SAVE_EDIT_SAVE);
                }
            });

        if let Some(ed) = self.save_edit.as_mut() {
            ed.name = name_buf;
            ed.path = path_buf;
            ed.focus_pending = false;
        }
        for cid in clicks {
            self.handle_save_edit_action(cid, ctx);
        }
    }
}