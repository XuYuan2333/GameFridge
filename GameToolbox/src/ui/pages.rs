//! 四个页面：总览 / 游戏冰箱 / 帧率锁定 / 设置，以及热键录制弹窗。
use super::theme::*;
use super::widgets::*;
use super::*;
use egui::{Margin, RichText, TextEdit};

fn fmt_mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

fn header(p: &egui::Painter, area: Rect, title: &str, subtitle: &str) -> Rect {
    p.text(
        Pos2::new(area.left(), area.top() + 16.0),
        Align2::LEFT_CENTER,
        title,
        bold(22.0),
        TEXT,
    );
    p.text(
        Pos2::new(area.left(), area.top() + 43.0),
        Align2::LEFT_CENTER,
        subtitle,
        prop(12.5),
        TEXT3,
    );
    Rect::from_min_max(Pos2::new(area.left(), area.top() + 60.0), area.max)
}

/// 画一个圆角卡片并返回内部可用区域（仅描边卡片，不处理焦点）。
fn card_box(p: &egui::Painter, rect: Rect, fill: Color32, stroke: Color32, radius: f32) {
    p.rect(rect, Rounding::same(radius), fill, Stroke::new(1.5_f32, stroke));
}

impl App {
    // ============================================================ 总览

    pub fn page_home(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = header(
            &p,
            area,
            "总览",
            "掌机游戏工具箱 · 冻结后台游戏释放内存，锁定帧率稳定功耗",
        );

        // 右上角热键提示
        pill(
            &p,
            Pos2::new(area.right(), area.top() + 22.0),
            Align2::RIGHT_CENTER,
            &format!(
                "冻结 {}   ·   锁帧 {}",
                self.settings.freeze_hotkey_text(),
                self.settings.limit_hotkey_text()
            ),
            CARD,
            TEXT2,
            11.5,
        );

        // ---------- 当前目标 Hero 卡片 ----------
        let hero = Rect::from_min_size(body.min, egui::vec2(body.width(), 168.0));
        card_box(&p, hero, CARD, BORDER, 16.0);

        let frozen = self.monitor.frozen.clone();
        let target = self.monitor.target().cloned();
        let limiter_active = self.limiter.active;
        let limiter_busy = self.limiter.busy;
        let limiter_busy_text = self.limiter.busy_text.clone();
        let target_fps = self.limiter.target_fps;
        let fridge_busy = self.fridge.busy;
        let fridge_busy_text = self.fridge.busy_text.clone();

        // 左侧图标块
        let tile = Rect::from_min_size(
            Pos2::new(hero.left() + 24.0, hero.top() + 24.0),
            egui::vec2(64.0, 64.0),
        );
        p.rect_filled(tile, Rounding::same(16.0), BLUE_BG);
        let tile_color = if frozen.is_some() { AMBER } else { BLUE };
        if frozen.is_some() {
            p.rect_filled(tile, Rounding::same(16.0), AMBER_BG);
        }
        draw_icon(
            &p,
            if frozen.is_some() { "snow" } else { "gamepad" },
            tile.center(),
            17.0,
            tile_color,
            2.4,
        );

        // 标题 + 副标题
        let pills_reserved = 250.0;
        let (title_text, sub_text) = if let Some(f) = &frozen {
            (
                format!("「{}」已冻结", f.title()),
                format!(
                    "{} · PID {} · 已释放 {} MB",
                    f.process_name, f.pid, f.released_ram_mb
                ),
            )
        } else if let Some(t) = &target {
            (
                t.display_title(),
                format!("{} · PID {} · {}", t.name, t.pid, fmt_mb(t.ws)),
            )
        } else {
            (
                "未检测到游戏".to_string(),
                "请先启动游戏，工具箱会自动识别前台窗口".to_string(),
            )
        };
        text_elided(
            &p,
            Pos2::new(hero.left() + 104.0, hero.top() + 42.0),
            Align2::LEFT_CENTER,
            &title_text,
            bold(21.0),
            TEXT,
            hero.width() - 104.0 - pills_reserved,
        );
        text_elided(
            &p,
            Pos2::new(hero.left() + 104.0, hero.top() + 70.0),
            Align2::LEFT_CENTER,
            &sub_text,
            prop(12.5),
            TEXT2,
            hero.width() - 104.0 - pills_reserved,
        );

        // 右侧状态胶囊（从右往左排）
        let mut pills: Vec<(String, Color32, Color32)> = Vec::new();
        if frozen.is_some() {
            pills.push(("已冻结".into(), AMBER_BG, AMBER));
        } else {
            if let Some(t) = &target {
                if limiter_active && self.limiter.active_pid == t.pid {
                    pills.push((format!("已锁定 {} FPS", target_fps), GREEN_BG, GREEN));
                }
                if t.fullscreen {
                    pills.push(("全屏".into(), PURPLE_BG, PURPLE));
                }
                if t.is_foreground {
                    pills.push(("前台".into(), BLUE_BG, FOCUS_BORDER));
                }
            }
        }
        let mut px = hero.right() - 22.0;
        for (txt, bg, fg) in &pills {
            let w = pill(&p, Pos2::new(px, hero.top() + 42.0), Align2::RIGHT_CENTER, txt, *bg, *fg, 11.0);
            px -= w + 8.0;
        }

        // 按钮行
        let by = hero.top() + 104.0;
        let bh = 46.0;
        let freeze_label = if frozen.is_some() {
            if fridge_busy { fridge_busy_text.clone() } else { "解冻游戏".to_string() }
        } else if fridge_busy {
            fridge_busy_text.clone()
        } else {
            "冻结游戏".to_string()
        };
        let freeze_icon = if frozen.is_some() { "unlock" } else { "snow" };
        let freeze_kind = if frozen.is_some() { BtnKind::Amber } else { BtnKind::Primary };
        let freeze_enabled = !fridge_busy && (frozen.is_some() || target.is_some());
        let b1 = Rect::from_min_size(Pos2::new(hero.left() + 24.0, by), egui::vec2(196.0, bh));
        if button(ui, &p, &mut self.nav, ids::HOME_FREEZE, b1, freeze_enabled, freeze_kind, Some(freeze_icon), &freeze_label) {
            self.pending_actions.push(ids::HOME_FREEZE);
        }

        let limit_label = if limiter_active {
            "停止锁帧".to_string()
        } else if limiter_busy {
            limiter_busy_text.clone()
        } else {
            format!("锁定 {} 帧", target_fps)
        };
        let limit_icon = if limiter_active { "stop" } else { "lock" };
        let limit_kind = if limiter_active { BtnKind::Soft } else { BtnKind::Purple };
        let limit_enabled = !limiter_busy && (limiter_active || target.is_some());
        let b2 = Rect::from_min_size(Pos2::new(b1.right() + 10.0, by), egui::vec2(196.0, bh));
        if button(ui, &p, &mut self.nav, ids::HOME_LIMIT, b2, limit_enabled, limit_kind, Some(limit_icon), &limit_label) {
            self.pending_actions.push(ids::HOME_LIMIT);
        }

        let b3 = Rect::from_min_size(Pos2::new(b2.right() + 10.0, by), egui::vec2(140.0, bh));
        if button(ui, &p, &mut self.nav, ids::HOME_REFRESH, b3, true, BtnKind::Ghost, Some("refresh"), "刷新列表") {
            self.pending_actions.push(ids::HOME_REFRESH);
        }

        // ---------- 下方两张功能卡片 ----------
        let tiles_y = hero.bottom() + 14.0;
        let tiles_h = (body.bottom() - tiles_y).max(180.0);
        let tile_w = (body.width() - 14.0) / 2.0;
        let left_tile = Rect::from_min_size(Pos2::new(body.left(), tiles_y), egui::vec2(tile_w, tiles_h));
        let right_tile = Rect::from_min_size(Pos2::new(left_tile.right() + 14.0, tiles_y), egui::vec2(tile_w, tiles_h));

        // ---- 游戏冰箱卡片 ----
        card_box(&p, left_tile, CARD, BORDER, 16.0);
        let it = Rect::from_min_size(Pos2::new(left_tile.left() + 20.0, left_tile.top() + 20.0), egui::vec2(44.0, 44.0));
        p.rect_filled(it, Rounding::same(12.0), AMBER_BG);
        draw_icon(&p, "snow", it.center(), 11.0, AMBER, 2.0);
        p.text(Pos2::new(left_tile.left() + 76.0, left_tile.top() + 42.0), Align2::LEFT_CENTER, "游戏冰箱", bold(16.0), TEXT);

        let (fridge_big, fridge_desc) = if let Some(f) = &frozen {
            (
                format!("已冻结「{}」", f.title()),
                format!(
                    "PID {} · 已释放 {} MB{} · 冻结于 {}。解冻后自动恢复声音与窗口。",
                    f.pid,
                    f.released_ram_mb,
                    if f.muted_by_fridge && !f.was_muted_before { " · 已静音" } else { "" },
                    f.frozen_time_hm()
                ),
            )
        } else if fridge_busy {
            (fridge_busy_text.clone(), "正在挂起游戏线程并回收工作集内存…".to_string())
        } else {
            (
                "冰箱空闲".to_string(),
                "把暂时不玩的游戏冻结起来：挂起全部线程、按会话静音、最小化窗口并裁剪工作集，把内存让给正在玩的游戏。".to_string(),
            )
        };
        p.text(
            Pos2::new(left_tile.left() + 22.0, left_tile.top() + 98.0),
            Align2::LEFT_CENTER,
            elide(&p, &fridge_big, bold(18.0), left_tile.width() - 44.0),
            bold(18.0),
            if frozen.is_some() { AMBER } else { TEXT },
        );
        let desc_y = left_tile.top() + 122.0;
        let galley = p.layout(fridge_desc, prop(12.5), TEXT2, left_tile.width() - 44.0);
        p.galley(Pos2::new(left_tile.left() + 22.0, desc_y), galley, TEXT2);
        let gb = Rect::from_min_size(Pos2::new(left_tile.left() + 22.0, left_tile.bottom() - 58.0), egui::vec2(168.0, 40.0));
        if button(ui, &p, &mut self.nav, ids::HOME_GOTO_FRIDGE, gb, true, BtnKind::Ghost, Some("chevron_right"), "打开游戏冰箱") {
            self.pending_actions.push(ids::HOME_GOTO_FRIDGE);
        }

        // ---- 帧率锁定卡片 ----
        card_box(&p, right_tile, CARD, BORDER, 16.0);
        let it2 = Rect::from_min_size(Pos2::new(right_tile.left() + 20.0, right_tile.top() + 20.0), egui::vec2(44.0, 44.0));
        p.rect_filled(it2, Rounding::same(12.0), PURPLE_BG);
        draw_icon(&p, "gauge", it2.center(), 11.0, PURPLE, 2.0);
        p.text(Pos2::new(right_tile.left() + 76.0, right_tile.top() + 42.0), Align2::LEFT_CENTER, "帧率锁定", bold(16.0), TEXT);

        let (limit_big, limit_desc) = if limiter_active {
            let measured = if self.limiter.backend == LimitBackend::BuiltIn && self.limiter.measured_fps > 0.05 {
                format!(" · 实时 {:.1} FPS", self.limiter.measured_fps)
            } else {
                String::new()
            };
            (
                format!("已锁定 · {} FPS", target_fps),
                format!(
                    "{}「{}」{}。游戏退出后自动停止；重启该游戏时按记忆设置恢复锁帧。",
                    self.limiter.backend.label(),
                    self.limiter.active_title,
                    measured
                ),
            )
        } else if limiter_busy {
            (limiter_busy_text.clone(), "正在向游戏进程注入锁帧引擎…".to_string())
        } else {
            (
                "未锁帧".to_string(),
                "把游戏帧率稳定锁到目标值，降低功耗与发热。内置引擎免安装（DX9 / DX11 注入），RTSS 后端兼容 Vulkan / OpenGL。".to_string(),
            )
        };
        p.text(
            Pos2::new(right_tile.left() + 22.0, right_tile.top() + 98.0),
            Align2::LEFT_CENTER,
            elide(&p, &limit_big, bold(18.0), right_tile.width() - 44.0),
            bold(18.0),
            if limiter_active { GREEN } else { TEXT },
        );
        let galley = p.layout(limit_desc, prop(12.5), TEXT2, right_tile.width() - 44.0);
        p.galley(Pos2::new(right_tile.left() + 22.0, desc_y), galley, TEXT2);
        let gb2 = Rect::from_min_size(Pos2::new(right_tile.left() + 22.0, right_tile.bottom() - 58.0), egui::vec2(168.0, 40.0));
        if button(ui, &p, &mut self.nav, ids::HOME_GOTO_LIMITER, gb2, true, BtnKind::Ghost, Some("chevron_right"), "打开帧率锁定") {
            self.pending_actions.push(ids::HOME_GOTO_LIMITER);
        }
    }

    // ============================================================ 游戏冰箱

    pub fn page_fridge(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = header(
            &p,
            area,
            "游戏冰箱",
            "冻结后台游戏释放内存 · 在列表里按 A 可手动指定目标（Y 恢复自动识别）",
        );

        let frozen = self.monitor.frozen.clone();
        let target = self.monitor.target().cloned();
        let fridge_busy = self.fridge.busy;
        let busy_text = self.fridge.busy_text.clone();

        // 顶部按钮
        let toggle_label = if frozen.is_some() {
            if fridge_busy { busy_text.clone() } else { "解冻".to_string() }
        } else if fridge_busy {
            busy_text.clone()
        } else {
            "冻结目标".to_string()
        };
        let toggle_kind = if frozen.is_some() { BtnKind::Amber } else { BtnKind::Primary };
        let toggle_enabled = !fridge_busy && (frozen.is_some() || target.is_some());
        let tb = Rect::from_min_size(Pos2::new(area.right() - 150.0, area.top() + 14.0), egui::vec2(150.0, 38.0));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::FRIDGE_TOGGLE,
            tb,
            toggle_enabled,
            toggle_kind,
            Some(if frozen.is_some() { "unlock" } else { "snow" }),
            &toggle_label,
        ) {
            self.pending_actions.push(ids::FRIDGE_TOGGLE);
        }
        let rb = Rect::from_min_size(Pos2::new(tb.left() - 114.0, area.top() + 14.0), egui::vec2(104.0, 38.0));
        if button(ui, &p, &mut self.nav, ids::FRIDGE_REFRESH, rb, true, BtnKind::Ghost, Some("refresh"), "刷新") {
            self.pending_actions.push(ids::FRIDGE_REFRESH);
        }

        let mut y = body.top();

        // 冻结记录卡片
        if let Some(f) = &frozen {
            let fcard = Rect::from_min_size(Pos2::new(body.left(), y), egui::vec2(body.width(), 78.0));
            card_box(&p, fcard, mix(CARD, AMBER_BG, 0.55), alpha(AMBER, 95), 14.0);
            let ft = Rect::from_min_size(Pos2::new(fcard.left() + 16.0, fcard.top() + 17.0), egui::vec2(44.0, 44.0));
            p.rect_filled(ft, Rounding::same(12.0), alpha(AMBER, 30));
            draw_icon(&p, "snow", ft.center(), 11.0, AMBER, 2.0);
            let title = format!("已冻结「{}」", f.title());
            text_elided(
                &p,
                Pos2::new(fcard.left() + 74.0, fcard.top() + 27.0),
                Align2::LEFT_CENTER,
                &title,
                bold(15.5),
                TEXT,
                fcard.width() - 74.0 - 130.0,
            );
            let mut meta = format!(
                "{} · PID {} · 释放 {} MB",
                f.process_name, f.pid, f.released_ram_mb
            );
            if f.muted_by_fridge && !f.was_muted_before {
                meta.push_str(" · 已静音");
            }
            if !f.frozen_time_hm().is_empty() {
                meta.push_str(&format!(" · 冻结于 {}", f.frozen_time_hm()));
            }
            text_elided(
                &p,
                Pos2::new(fcard.left() + 74.0, fcard.top() + 51.0),
                Align2::LEFT_CENTER,
                &meta,
                prop(12.0),
                TEXT2,
                fcard.width() - 74.0 - 130.0,
            );
            let thaw_btn = Rect::from_min_size(Pos2::new(fcard.right() - 112.0, fcard.top() + 21.0), egui::vec2(96.0, 36.0));
            if button(ui, &p, &mut self.nav, ids::FRIDGE_THAW, thaw_btn, !fridge_busy, BtnKind::Amber, Some("power"), "解冻") {
                self.pending_actions.push(ids::FRIDGE_THAW);
            }
            y = fcard.bottom() + 12.0;
        }

        // 搜索框
        let search_rect = Rect::from_min_size(Pos2::new(body.left(), y), egui::vec2(320.0, 38.0));
        p.rect(search_rect, Rounding::same(10.0), CARD, Stroke::new(1.0_f32, BORDER));
        draw_icon(
            &p,
            "search",
            Pos2::new(search_rect.left() + 18.0, search_rect.center().y),
            7.5,
            TEXT3,
            1.7,
        );
        let search_focused_now = self.nav.register(ids::FRIDGE_SEARCH, search_rect);
        let inner = Rect::from_min_max(
            Pos2::new(search_rect.left() + 34.0, search_rect.top() + 2.0),
            Pos2::new(search_rect.right() - 10.0, search_rect.bottom() - 2.0),
        );
        if self.search_unfocus_req {
            ui.ctx().memory_mut(|m| m.surrender_focus(Id::new(ids::FRIDGE_SEARCH)));
            self.search_unfocus_req = false;
            self.search_has_focus = false;
        }
        let edit_resp = ui.put(
            inner,
            TextEdit::singleline(&mut self.filter)
                .frame(false)
                .hint_text(RichText::new("搜索名称 / 窗口标题 / PID").color(TEXT3).font(prop(13.5)))
                .font(prop(14.0))
                .text_color(TEXT)
                .vertical_align(egui::Align::Center)
                .margin(Margin::symmetric(0.0, 0.0))
                .desired_width(inner.width()),
        );
        if self.search_focus_req {
            edit_resp.request_focus();
            self.search_focus_req = false;
            self.search_has_focus = true;
        }
        if edit_resp.has_focus() {
            self.search_has_focus = true;
            if !search_focused_now {
                self.nav.focus(ids::FRIDGE_SEARCH);
            }
        } else if self.search_has_focus && !self.nav.current().map(|c| c == ids::FRIDGE_SEARCH).unwrap_or(false) {
            self.search_has_focus = false;
        }
        if self.nav.current() == Some(ids::FRIDGE_SEARCH) && !edit_resp.has_focus() && !self.search_has_focus {
            // 手柄 A 落在搜索框上：请求键盘焦点进入输入
            edit_resp.request_focus();
            self.search_has_focus = true;
        }
        // 搜索框获得焦点时，若当前导航焦点不是搜索框（鼠标点进来的），同步给导航
        if edit_resp.has_focus() && self.nav.current() != Some(ids::FRIDGE_SEARCH) {
            self.nav.focus(ids::FRIDGE_SEARCH);
        }
        focus_ring(ui, &p, ids::FRIDGE_SEARCH, search_rect, 10.0, self.nav.current() == Some(ids::FRIDGE_SEARCH));

        // 右侧提示文字
        let filtered: Vec<_> = self
            .monitor
            .entries
            .iter()
            .filter(|e| Monitor::matches(e, &self.filter))
            .cloned()
            .collect();
        let info_x = search_rect.right() + 14.0;
        if self.monitor.manual_pid != 0 {
            let w = pill(&p, Pos2::new(info_x, search_rect.center().y), Align2::LEFT_CENTER, "已手动选择目标", PURPLE_BG, PURPLE, 11.0);
            p.text(
                Pos2::new(info_x + w + 10.0, search_rect.center().y + 0.5),
                Align2::LEFT_CENTER,
                "按 Y 恢复自动识别",
                prop(12.0),
                TEXT3,
            );
        } else {
            p.text(
                Pos2::new(info_x, search_rect.center().y + 0.5),
                Align2::LEFT_CENTER,
                format!("{} 个窗口 · 按 A 选择为目标", filtered.len()),
                prop(12.0),
                TEXT3,
            );
        }

        // 列表
        let list_rect = Rect::from_min_max(
            Pos2::new(body.left(), search_rect.bottom() + 10.0),
            body.max,
        );
        card_box(&p, list_rect, CARD, BORDER, 14.0);
        let inner_pad = 8.0;
        let view_rect = list_rect.shrink(inner_pad);
        let view_h = view_rect.height();
        let row_h = 62.0;
        let row_gap = 6.0;
        let stride = row_h + row_gap;
        let total_h = (filtered.len() as f32 * stride - row_gap).max(0.0);
        let max_scroll = (total_h - view_h).max(0.0);

        // 焦点行滚动到可见区域
        if let Some(cur) = self.nav.current() {
            if ids::is_row(cur) {
                let pid = ids::row_pid(cur);
                if let Some(idx) = filtered.iter().position(|e| e.pid == pid) {
                    let top = idx as f32 * stride;
                    if top < self.scroll_fridge {
                        self.scroll_fridge = top;
                    }
                    if top + row_h > self.scroll_fridge + view_h {
                        self.scroll_fridge = top + row_h - view_h;
                    }
                }
            }
        }
        // 鼠标滚轮
        let pointer_pos = ui.ctx().pointer_hover_pos();
        if let Some(pos) = pointer_pos {
            if list_rect.contains(pos) {
                let delta = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if delta.abs() > 0.01 {
                    self.scroll_fridge -= delta;
                }
            }
        }
        self.scroll_fridge = self.scroll_fridge.clamp(0.0, max_scroll);

        if filtered.is_empty() {
            let msg = if self.monitor.entries.is_empty() {
                "没有可冻结的窗口"
            } else {
                "没有匹配的窗口"
            };
            p.text(
                Pos2::new(list_rect.center().x, list_rect.center().y - 12.0),
                Align2::CENTER_CENTER,
                msg,
                bold(15.0),
                TEXT2,
            );
            p.text(
                Pos2::new(list_rect.center().x, list_rect.center().y + 14.0),
                Align2::CENTER_CENTER,
                "请先启动游戏，再按 X 刷新",
                prop(12.5),
                TEXT3,
            );
        } else {
            let clipped = p.with_clip_rect(list_rect.shrink(2.0));
            for (i, e) in filtered.iter().enumerate() {
                let top = view_rect.top() + i as f32 * stride - self.scroll_fridge;
                let rr = Rect::from_min_max(
                    Pos2::new(view_rect.left(), top),
                    Pos2::new(view_rect.right() - 8.0, top + row_h),
                );
                if rr.bottom() < view_rect.top() - 4.0 || rr.top() > view_rect.bottom() + 4.0 {
                    continue;
                }
                let rid = ids::row_id(e.pid);
                let resp = ui.interact(rr, Id::new(rid), Sense::click());
                let focused = self.nav.register(rid, rr);
                let hovered = pointer_pos
                    .map(|pos| rr.contains(pos) && view_rect.contains(pos))
                    .unwrap_or(false);
                let clicked = resp.clicked()
                    && pointer_pos.map(|pos| view_rect.contains(pos)).unwrap_or(false);
                if clicked {
                    self.nav.focus(rid);
                    self.pending_actions.push(rid);
                }
                let is_target = self.monitor.target_pid == e.pid && frozen.is_none();
                let fill = if is_target {
                    BLUE_BG
                } else if hovered || focused {
                    CARD_HOVER
                } else {
                    CARD2
                };
                let stroke = if is_target {
                    alpha(BLUE, 150)
                } else if focused {
                    Color32::TRANSPARENT
                } else {
                    alpha(BORDER, 150)
                };
                clipped.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));

                // 图标块
                let icon_rect = Rect::from_min_size(Pos2::new(rr.left() + 12.0, rr.top() + 12.0), egui::vec2(38.0, 38.0));
                clipped.rect_filled(icon_rect, Rounding::same(10.0), CARD3);
                let likely = Monitor::is_likely_game(e);
                draw_icon(
                    &clipped,
                    if likely { "gamepad" } else { "window" },
                    icon_rect.center(),
                    9.0,
                    if likely { BLUE } else { TEXT2 },
                    1.7,
                );

                // 右侧胶囊（先算占位）
                let mut badges: Vec<(&str, Color32, Color32)> = Vec::new();
                if is_target {
                    badges.push(("当前目标", BLUE_SOFT, FOCUS_BORDER));
                }
                if e.is_foreground {
                    badges.push(("前台", BLUE_BG, FOCUS_BORDER));
                }
                if e.fullscreen {
                    badges.push(("全屏", PURPLE_BG, PURPLE));
                }
                let mut bx = rr.right() - 12.0;
                for (t, bg, fg) in badges.iter().rev() {
                    let w = pill(&clipped, Pos2::new(bx, rr.top() + 20.0), Align2::RIGHT_CENTER, t, *bg, *fg, 10.0);
                    bx -= w + 6.0;
                }
                let text_w = (bx - (rr.left() + 60.0) - 6.0).max(60.0);
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 60.0, rr.top() + 21.0),
                    Align2::LEFT_CENTER,
                    &e.title,
                    bold(14.5),
                    TEXT,
                    text_w,
                );
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 60.0, rr.top() + 43.0),
                    Align2::LEFT_CENTER,
                    &format!("{} · PID {} · {}", e.name, e.pid, fmt_mb(e.ws)),
                    prop(12.0),
                    TEXT2,
                    rr.width() - 72.0,
                );
                focus_ring(ui, &clipped, rid, rr, 10.0, focused);
            }
            scrollbar(
                &p,
                Rect::from_min_max(
                    Pos2::new(list_rect.right() - 9.0, list_rect.top() + 10.0),
                    Pos2::new(list_rect.right(), list_rect.bottom() - 10.0),
                ),
                self.scroll_fridge,
                view_h,
                total_h,
            );
        }
    }

    // ============================================================ 帧率锁定

    pub fn page_limiter(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = header(
            &p,
            area,
            "帧率锁定",
            "把游戏帧率稳定锁到目标值 · 按 Y 快速切换内置引擎 / RTSS",
        );
        let target = self.monitor.target().cloned();
        let frozen = self.monitor.frozen.clone();
        let active = self.limiter.active;
        let busy = self.limiter.busy;
        let target_fps = self.limiter.target_fps;

        let main_label = if busy {
            self.limiter.busy_text.clone()
        } else if active {
            if let Some(t) = &target {
                if t.pid != self.limiter.active_pid {
                    "改锁到当前目标".to_string()
                } else {
                    "停止锁帧".to_string()
                }
            } else {
                "停止锁帧".to_string()
            }
        } else {
            "开启锁帧".to_string()
        };
        let main_enabled = !busy && (active || target.is_some());
        let mb = Rect::from_min_size(Pos2::new(area.right() - 176.0, area.top() + 14.0), egui::vec2(176.0, 38.0));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::LIMIT_TOGGLE,
            mb,
            main_enabled,
            if active && main_label == "停止锁帧" { BtnKind::Soft } else { BtnKind::Purple },
            Some(if active && main_label == "停止锁帧" { "stop" } else { "lock" }),
            &main_label,
        ) {
            self.pending_actions.push(ids::LIMIT_TOGGLE);
        }

        // 左右两栏
        let right_w = 336.0f32.min(body.width() * 0.5);
        let left_w = body.width() - right_w - 14.0;
        let left = Rect::from_min_size(body.min, egui::vec2(left_w, body.height()));
        let right = Rect::from_min_size(Pos2::new(left.right() + 14.0, body.top()), egui::vec2(right_w, body.height()));

        // ---------- 左栏：目标帧率 ----------
        let fps_card = Rect::from_min_size(left.min, egui::vec2(left.width(), 190.0));
        card_box(&p, fps_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(fps_card.left() + 22.0, fps_card.top() + 24.0), Align2::LEFT_CENTER, "目标帧率", prop(12.0), TEXT3);
        p.text(
            Pos2::new(fps_card.left() + 22.0, fps_card.top() + 68.0),
            Align2::LEFT_CENTER,
            format!("{}", target_fps),
            bold(38.0),
            TEXT,
        );
        let num_w = p.layout_no_wrap(target_fps.to_string(), bold(38.0), TEXT).size().x;
        p.text(
            Pos2::new(fps_card.left() + 30.0 + num_w, fps_card.top() + 76.0),
            Align2::LEFT_CENTER,
            "FPS",
            bold(14.0),
            TEXT3,
        );
        let minus_rect = Rect::from_min_size(Pos2::new(fps_card.right() - 116.0, fps_card.top() + 46.0), egui::vec2(44.0, 44.0));
        let plus_rect = Rect::from_min_size(Pos2::new(fps_card.right() - 62.0, fps_card.top() + 46.0), egui::vec2(44.0, 44.0));
        if button(ui, &p, &mut self.nav, ids::LIMIT_MINUS, minus_rect, target_fps > crate::store::MIN_FPS, BtnKind::Soft, Some("minus"), "") {
            self.pending_actions.push(ids::LIMIT_MINUS);
        }
        if button(ui, &p, &mut self.nav, ids::LIMIT_PLUS, plus_rect, target_fps < crate::store::MAX_FPS, BtnKind::Soft, Some("plus"), "") {
            self.pending_actions.push(ids::LIMIT_PLUS);
        }
        // 预设按钮
        let presets = crate::store::FPS_PRESETS;
        let gap = 8.0;
        let pw = (fps_card.width() - 44.0 - gap * (presets.len() as f32 - 1.0)) / presets.len() as f32;
        let py = fps_card.bottom() - 20.0 - 40.0;
        for (i, fps) in presets.iter().enumerate() {
            let pr = Rect::from_min_size(Pos2::new(fps_card.left() + 22.0 + i as f32 * (pw + gap), py), egui::vec2(pw, 40.0));
            let pid = ids::preset_id(*fps);
            let selected = *fps == target_fps;
            if button(ui, &p, &mut self.nav, pid, pr, true, if selected { BtnKind::Primary } else { BtnKind::Soft }, None, &fps.to_string()) {
                self.pending_actions.push(pid);
            }
        }

        // ---------- 左栏：锁帧引擎 ----------
        let eng_card = Rect::from_min_size(Pos2::new(left.left(), fps_card.bottom() + 12.0), egui::vec2(left.width(), 160.0));
        card_box(&p, eng_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(eng_card.left() + 22.0, eng_card.top() + 24.0), Align2::LEFT_CENTER, "锁帧引擎", prop(12.0), TEXT3);
        let tile_gap = 12.0;
        let tw = (eng_card.width() - 44.0 - tile_gap) / 2.0;
        let th = 104.0;
        let by = eng_card.top() + 38.0;
        let builtin_rect = Rect::from_min_size(Pos2::new(eng_card.left() + 22.0, by), egui::vec2(tw, th));
        let rtss_rect = Rect::from_min_size(Pos2::new(builtin_rect.right() + tile_gap, by), egui::vec2(tw, th));

        let rtss_running = rtss::running().is_some();
        let engines = [
            (
                ids::LIMIT_BACKEND_BUILTIN,
                builtin_rect,
                self.limiter.backend == LimitBackend::BuiltIn,
                "bolt",
                BLUE,
                BLUE_BG,
                "内置引擎",
                "免安装 · 注入 DX9 / DX11 的 Present 钩子，在游戏内改写交换链限帧。",
                "无需额外软件".to_string(),
                TEXT3,
            ),
            (
                ids::LIMIT_BACKEND_RTSS,
                rtss_rect,
                self.limiter.backend == LimitBackend::Rtss,
                "gauge",
                PURPLE,
                PURPLE_BG,
                "RTSS",
                "通过 RTSSHooks64 修改全局帧率上限，兼容 Vulkan / OpenGL。",
                if self.rtss_installed {
                    if rtss_running { "已安装 · 运行中".to_string() } else { "已安装 · 未运行".to_string() }
                } else {
                    "未检测到 RTSS".to_string()
                },
                if self.rtss_installed { GREEN } else { RED },
            ),
        ];
        for (id, rect, selected, icon, icon_color, icon_bg, name, desc, status, status_color) in engines {
            let resp = ui.interact(rect, Id::new(id), Sense::click());
            let focused = self.nav.register(id, rect);
            let hovered = resp.hovered();
            let clicked = resp.clicked();
            if clicked {
                self.nav.focus(id);
                self.pending_actions.push(id);
            }
            let fill = if selected {
                mix(CARD2, icon_bg, 0.55)
            } else if hovered {
                CARD_HOVER
            } else {
                CARD2
            };
            let border = if selected { icon_color } else if focused { FOCUS_BORDER } else { BORDER_LIGHT };
            p.rect(rect, Rounding::same(12.0), fill, Stroke::new(1.5_f32, border));
            let it = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.top() + 12.0), egui::vec2(34.0, 34.0));
            p.rect_filled(it, Rounding::same(9.0), icon_bg);
            draw_icon(&p, icon, it.center(), 8.5, icon_color, 1.8);
            p.text(Pos2::new(rect.left() + 54.0, rect.top() + 29.0), Align2::LEFT_CENTER, name, bold(15.0), TEXT);
            if selected {
                draw_icon(
                    &p,
                    "check",
                    Pos2::new(rect.right() - 20.0, rect.top() + 22.0),
                    7.0,
                    icon_color,
                    2.0,
                );
            }
            let g = p.layout(desc.to_string(), prop(11.0), TEXT2, rect.width() - 24.0);
            p.galley(Pos2::new(rect.left() + 12.0, rect.top() + 52.0), g, TEXT2);
            p.text(
                Pos2::new(rect.left() + 14.0, rect.bottom() - 14.0),
                Align2::LEFT_CENTER,
                status,
                bold(11.0),
                status_color,
            );
            focus_ring(ui, &p, id, rect, 12.0, focused);
        }

        // ---------- 左栏：锁帧目标 ----------
        let target_card = Rect::from_min_size(
            Pos2::new(left.left(), eng_card.bottom() + 12.0),
            egui::vec2(left.width(), (left.bottom() - eng_card.bottom() - 12.0).max(96.0)),
        );
        card_box(&p, target_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(target_card.left() + 22.0, target_card.top() + 22.0), Align2::LEFT_CENTER, "锁帧目标", prop(12.0), TEXT3);
        let (tt, ts, tag): (String, String, Option<(String, Color32, Color32)>) = if let Some(t) = &target {
            let tag = if frozen.as_ref().map(|f| f.pid == t.pid).unwrap_or(false) {
                Some(("冰箱中".to_string(), AMBER_BG, AMBER))
            } else if self.limiter.active && self.limiter.active_pid == t.pid {
                Some(("锁帧中".to_string(), GREEN_BG, GREEN))
            } else if self.monitor.manual_pid == t.pid {
                Some(("手动选择".to_string(), PURPLE_BG, PURPLE))
            } else if t.is_foreground {
                Some(("前台".to_string(), BLUE_BG, FOCUS_BORDER))
            } else {
                None
            };
            (
                t.display_title(),
                format!("{} · PID {} · {}", t.name, t.pid, fmt_mb(t.ws)),
                tag,
            )
        } else if let Some(f) = &frozen {
            (
                f.title(),
                format!("{} · PID {} · 当前在冰箱中冻结", f.process_name, f.pid),
                Some(("已冻结".to_string(), AMBER_BG, AMBER)),
            )
        } else {
            (
                "未选择目标".to_string(),
                "请先启动游戏；也可以到游戏冰箱页列表里按 A 手动指定目标。".to_string(),
                None,
            )
        };
        let title_w = target_card.width() - 44.0 - if tag.is_some() { 92.0 } else { 0.0 };
        text_elided(
            &p,
            Pos2::new(target_card.left() + 22.0, target_card.top() + 56.0),
            Align2::LEFT_CENTER,
            &tt,
            bold(16.0),
            TEXT,
            title_w,
        );
        if let Some((t, bg, fg)) = &tag {
            pill(&p, Pos2::new(target_card.right() - 20.0, target_card.top() + 56.0), Align2::RIGHT_CENTER, t, *bg, *fg, 10.5);
        }
        text_elided(
            &p,
            Pos2::new(target_card.left() + 22.0, target_card.top() + 82.0),
            Align2::LEFT_CENTER,
            &ts,
            prop(12.0),
            TEXT2,
            target_card.width() - 44.0,
        );

        // ---------- 右栏：锁帧状态 ----------
        let st_card = Rect::from_min_size(right.min, egui::vec2(right.width(), 196.0));
        card_box(&p, st_card, CARD, BORDER, 16.0);
        let (state_text, state_color) = if busy {
            (self.limiter.busy_text.clone(), BLUE)
        } else if active {
            (format!("锁帧中 · {}", self.limiter.backend.label()), GREEN)
        } else {
            ("未锁帧".to_string(), TEXT2)
        };
        p.circle_filled(Pos2::new(st_card.left() + 24.0, st_card.top() + 26.0), 4.5, state_color);
        p.text(Pos2::new(st_card.left() + 38.0, st_card.top() + 26.0), Align2::LEFT_CENTER, &state_text, bold(13.5), TEXT);

        let (big, big_color, suffix) = if active {
            if self.limiter.backend == LimitBackend::BuiltIn && self.limiter.measured_fps > 0.05 {
                (format!("{:.1}", self.limiter.measured_fps), GREEN, "实时 FPS")
            } else {
                (format!("{}", target_fps), GREEN, if self.limiter.backend == LimitBackend::Rtss { "目标 FPS · RTSS" } else { "目标 FPS" })
            }
        } else {
            ("—".to_string(), TEXT3, "FPS")
        };
        p.text(
            Pos2::new(st_card.left() + 22.0, st_card.top() + 86.0),
            Align2::LEFT_CENTER,
            &big,
            bold(40.0),
            big_color,
        );
        let bw = p.layout_no_wrap(big.clone(), bold(40.0), big_color).size().x;
        p.text(
            Pos2::new(st_card.left() + 30.0 + bw, st_card.top() + 96.0),
            Align2::LEFT_CENTER,
            suffix,
            prop(12.0),
            TEXT3,
        );
        let caption = if active {
            format!("目标 {} FPS · 实时帧率已平滑处理", target_fps)
        } else if busy {
            "正在准备锁帧引擎…".to_string()
        } else {
            "当前没有锁定任何游戏".to_string()
        };
        p.text(
            Pos2::new(st_card.left() + 22.0, st_card.top() + 134.0),
            Align2::LEFT_CENTER,
            elide(&p, &caption, prop(12.0), st_card.width() - 44.0),
            prop(12.0),
            TEXT2,
        );
        if active {
            let line = format!("「{}」 · PID {}", self.limiter.active_title, self.limiter.active_pid);
            text_elided(
                &p,
                Pos2::new(st_card.left() + 22.0, st_card.top() + 162.0),
                Align2::LEFT_CENTER,
                &line,
                bold(12.5),
                TEXT,
                st_card.width() - 44.0,
            );
        }

        // ---------- 右栏：记住锁帧 ----------
        let rem_card = Rect::from_min_size(Pos2::new(right.left(), st_card.bottom() + 12.0), egui::vec2(right.width(), 88.0));
        card_box(&p, rem_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(rem_card.left() + 20.0, rem_card.top() + 30.0), Align2::LEFT_CENTER, "记住锁帧设置", bold(14.0), TEXT);
        p.text(
            Pos2::new(rem_card.left() + 20.0, rem_card.top() + 56.0),
            Align2::LEFT_CENTER,
            "这个游戏下次启动时自动恢复锁帧",
            prop(11.5),
            TEXT2,
        );
        let sw_rect = Rect::from_min_size(Pos2::new(rem_card.right() - 70.0, rem_card.top() + 28.0), egui::vec2(52.0, 32.0));
        if toggle(ui, &p, &mut self.nav, ids::LIMIT_REMEMBER, sw_rect, self.settings.limit_remember, !busy) {
            self.pending_actions.push(ids::LIMIT_REMEMBER);
        }
        if self.settings.limit_remember && !self.settings.limit_exe_path.is_empty() {
            let line = format!(
                "已记住：{} · {} FPS",
                FrameLimiter::remember_exe_name(&self.settings),
                self.settings.limit_fps
            );
            text_elided(
                &p,
                Pos2::new(rem_card.left() + 20.0, rem_card.bottom() - 14.0),
                Align2::LEFT_CENTER,
                &line,
                prop(10.5),
                TEXT3,
                rem_card.width() - 40.0,
            );
        }

        // ---------- 右栏：提示 / 错误 ----------
        let msg_card = Rect::from_min_size(
            Pos2::new(right.left(), rem_card.bottom() + 12.0),
            egui::vec2(right.width(), (right.bottom() - rem_card.bottom() - 12.0).max(80.0)),
        );
        if !self.limiter.last_error.is_empty() {
            card_box(&p, msg_card, mix(CARD, RED_BG, 0.7), alpha(RED, 120), 16.0);
            p.text(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 24.0), Align2::LEFT_CENTER, "出错了", bold(13.5), RED);
            let g = p.layout(self.limiter.last_error.clone(), prop(12.0), TEXT, msg_card.width() - 40.0);
            p.galley(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 44.0), g, TEXT);
        } else if !self.limiter.notice.is_empty() {
            card_box(&p, msg_card, mix(CARD, AMBER_BG, 0.7), alpha(AMBER, 120), 16.0);
            p.text(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 24.0), Align2::LEFT_CENTER, "提示", bold(13.5), AMBER);
            let g = p.layout(self.limiter.notice.clone(), prop(12.0), TEXT, msg_card.width() - 40.0);
            p.galley(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 44.0), g, TEXT);
        } else {
            card_box(&p, msg_card, CARD, BORDER, 16.0);
            p.text(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 24.0), Align2::LEFT_CENTER, "使用提示", bold(13.0), TEXT2);
            let tips = "· 内置引擎适合 DX11 / DX9 游戏，需先启动游戏再开启锁帧。\n· Vulkan / OpenGL 游戏请切换到 RTSS 后端（需安装 RTSS，且先启动 RTSS 再启动游戏）。\n· 关闭工具箱时会停止当前锁帧；勾选「记住锁帧设置」可在下次自动恢复。\n· 检测到反作弊特征的目录会拒绝注入内置引擎。";
            let g = p.layout(tips.to_string(), prop(11.5), TEXT2, msg_card.width() - 40.0);
            p.galley(Pos2::new(msg_card.left() + 20.0, msg_card.top() + 42.0), g, TEXT2);
        }
    }

    // ============================================================ 设置

    pub fn page_settings(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = header(&p, area, "设置", "全局热键、数据目录与关于");

        // 热键卡片
        let hk_card = Rect::from_min_size(body.min, egui::vec2(body.width(), 198.0));
        card_box(&p, hk_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(hk_card.left() + 22.0, hk_card.top() + 24.0), Align2::LEFT_CENTER, "全局热键", prop(12.0), TEXT3);

        let row_w = hk_card.width() - 44.0;
        let row1 = Rect::from_min_size(Pos2::new(hk_card.left() + 22.0, hk_card.top() + 44.0), egui::vec2(row_w, 66.0));
        let row2 = Rect::from_min_size(Pos2::new(hk_card.left() + 22.0, row1.bottom() + 10.0), egui::vec2(row_w, 66.0));

        let hotkeys = [
            (
                ids::SET_HOTKEY_FREEZE,
                row1,
                "snow",
                AMBER,
                AMBER_BG,
                "冻结 / 解冻",
                "任何界面下按一下冻结当前目标，再按一下解冻",
                self.settings.freeze_hotkey_text(),
                "录制",
            ),
            (
                ids::SET_HOTKEY_LIMIT,
                row2,
                "lock",
                PURPLE,
                PURPLE_BG,
                "帧率锁定开关",
                "任何界面下按一下开启 / 关闭当前目标的锁帧",
                self.settings.limit_hotkey_text(),
                "录制",
            ),
        ];
        for (id, r, icon, icon_color, icon_bg, name, desc, combo, btn_text) in hotkeys {
            p.rect(r, Rounding::same(12.0), CARD2, Stroke::new(1.0_f32, BORDER));
            let it = Rect::from_min_size(Pos2::new(r.left() + 14.0, r.top() + 15.0), egui::vec2(36.0, 36.0));
            p.rect_filled(it, Rounding::same(10.0), icon_bg);
            draw_icon(&p, icon, it.center(), 9.0, icon_color, 1.8);
            p.text(Pos2::new(r.left() + 62.0, r.top() + 24.0), Align2::LEFT_CENTER, name, bold(14.5), TEXT);
            p.text(Pos2::new(r.left() + 62.0, r.top() + 45.0), Align2::LEFT_CENTER, desc, prop(11.5), TEXT2);
            // 键位 chip
            let chip = Rect::from_min_size(Pos2::new(r.right() - 108.0 - 182.0, r.top() + 14.0), egui::vec2(182.0, 38.0));
            p.rect_filled(chip, Rounding::same(9.0), CARD3);
            p.text(
                Pos2::new(chip.center().x, chip.center().y + 0.5),
                Align2::CENTER_CENTER,
                &combo,
                bold(15.0),
                TEXT,
            );
            let rec = Rect::from_min_size(Pos2::new(r.right() - 100.0, r.top() + 14.0), egui::vec2(88.0, 38.0));
            if button(ui, &p, &mut self.nav, id, rec, self.recording.is_none(), BtnKind::Ghost, None, btn_text) {
                self.pending_actions.push(id);
            }
        }

        // 数据卡片
        let data_card = Rect::from_min_size(Pos2::new(body.left(), hk_card.bottom() + 12.0), egui::vec2(body.width(), 116.0));
        card_box(&p, data_card, CARD, BORDER, 16.0);
        p.text(Pos2::new(data_card.left() + 22.0, data_card.top() + 24.0), Align2::LEFT_CENTER, "数据与文件", prop(12.0), TEXT3);
        let dir_text = store::data_dir().to_string_lossy().to_string();
        p.text(
            Pos2::new(data_card.left() + 22.0, data_card.top() + 54.0),
            Align2::LEFT_CENTER,
            format!("数据目录：{}", dir_text),
            prop(13.0),
            TEXT,
        );
        p.text(
            Pos2::new(data_card.left() + 22.0, data_card.top() + 82.0),
            Align2::LEFT_CENTER,
            "settings.json / frozen.json 字段与旧版兼容；bin 下为内嵌的锁帧引擎 DLL（gtlimiter_x64 / x86）。",
            prop(11.5),
            TEXT3,
        );
        let open_btn = Rect::from_min_size(Pos2::new(data_card.right() - 166.0, data_card.top() + 40.0), egui::vec2(144.0, 38.0));
        if button(ui, &p, &mut self.nav, ids::SET_OPEN_DATA, open_btn, true, BtnKind::Ghost, Some("folder"), "打开数据目录") {
            self.pending_actions.push(ids::SET_OPEN_DATA);
        }

        // 关于卡片
        let about = Rect::from_min_size(
            Pos2::new(body.left(), data_card.bottom() + 12.0),
            egui::vec2(body.width(), (body.bottom() - data_card.bottom() - 12.0).max(100.0)),
        );
        card_box(&p, about, CARD, BORDER, 16.0);
        p.text(Pos2::new(about.left() + 22.0, about.top() + 24.0), Align2::LEFT_CENTER, "关于", prop(12.0), TEXT3);
        let lines = [
            format!(
                "Game Toolbox v{}  ·  Rust + egui 重写：GPU 直接绘制，事件驱动刷新，空闲时几乎不占 CPU。",
                APP_VERSION
            ),
            "功能：游戏冰箱（挂起线程 / 静音 / 最小化 / 裁剪工作集释放内存）+ 帧率锁定（内置 Present 钩子引擎 / RTSS 后端）。".to_string(),
            "开源协议 GPL-3.0  ·  冻结逻辑参考 HaloDeck（GPL-3.0）  ·  帧率锁定思路参考 Handheld Companion / RTSS".to_string(),
            "手柄：方向键 / 左摇杆移动 · A 确认 · B 返回 · X 刷新 · Y 页面功能 · LB/RB 切页 · Start 开关设置页".to_string(),
        ];
        let mut ly = about.top() + 48.0;
        for (i, line) in lines.iter().enumerate() {
            let g = p.layout(line.clone(), prop(if i == 0 { 13.0 } else { 11.8 }), if i == 0 { TEXT } else { TEXT2 }, about.width() - 44.0);
            let h = g.size().y;
            p.galley(Pos2::new(about.left() + 22.0, ly), g, TEXT2);
            ly += h + 8.0;
        }
    }

    // ============================================================ 热键录制弹窗

    pub fn draw_recording_overlay(&mut self, ctx: &Context, full: Rect) {
        let Some(target) = self.recording else { return };
        let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("recording_overlay")));
        p.rect_filled(full, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 7, 12, 195));

        let card = Rect::from_center_size(full.center(), egui::vec2(560.0, 252.0));
        p.rect(card, Rounding::same(18.0), CARD, Stroke::new(1.5_f32, BORDER_LIGHT));

        let (title, combo, key_hint) = match target {
            RecordTarget::Freeze => (
                "录制 · 冻结 / 解冻热键",
                self.settings.freeze_hotkey_text(),
                "当前热键",
            ),
            RecordTarget::Limit => (
                "录制 · 帧率锁定开关热键",
                self.settings.limit_hotkey_text(),
                "当前热键",
            ),
        };
        p.text(Pos2::new(card.left() + 28.0, card.top() + 36.0), Align2::LEFT_CENTER, title, bold(19.0), TEXT);
        p.text(
            Pos2::new(card.left() + 28.0, card.top() + 66.0),
            Align2::LEFT_CENTER,
            format!("{}：", key_hint),
            prop(12.0),
            TEXT3,
        );
        let chip = Rect::from_min_size(Pos2::new(card.left() + 28.0, card.top() + 82.0), egui::vec2(card.width() - 56.0, 58.0));
        p.rect_filled(chip, Rounding::same(12.0), CARD3);
        p.text(
            chip.center(),
            Align2::CENTER_CENTER,
            &combo,
            bold(24.0),
            TEXT,
        );
        p.text(
            Pos2::new(card.left() + 28.0, card.top() + 168.0),
            Align2::LEFT_CENTER,
            "请按下新的组合键（需包含 Ctrl / Alt / Shift 至少一个修饰键）",
            prop(13.5),
            FOCUS_BORDER,
        );
        p.text(
            Pos2::new(card.left() + 28.0, card.top() + 200.0),
            Align2::LEFT_CENTER,
            "按 Esc 或手柄 B 取消；录制期间原来的热键暂时停用。",
            prop(12.0),
            TEXT3,
        );
        let line = Rect::from_min_size(Pos2::new(card.left() + 28.0, card.bottom() - 30.0), egui::vec2(card.width() - 56.0, 1.0));
        p.rect_filled(line, Rounding::ZERO, BORDER);
        p.text(
            Pos2::new(card.center().x, card.bottom() - 16.0),
            Align2::CENTER_CENTER,
            "GAME TOOLBOX · 热键录制中",
            prop(10.5),
            TEXT3,
        );
    }
}
