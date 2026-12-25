//! ROG Command Center 风格右侧窄面板的四个页面：控制台 / 游戏冰箱 / 帧率锁定 / 设置。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::limiter::rtss;
use crate::monitor::Monitor;
use crate::store::{APP_VERSION, FPS_PRESETS, MAX_FPS, MIN_FPS};

fn fmt_mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

pub(super) fn panel_card(p: &egui::Painter, r: Rect, fill: Color32, stroke: Color32) {
    p.rect(r, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));
}

fn preset_tile(ui: &Ui, p: &egui::Painter, nav: &mut Nav, id: u64, rect: Rect, label: &str, selected: bool) -> bool {
    let resp = ui.interact(rect, Id::new(id), Sense::click());
    let focused = nav.register(id, rect);
    let hovered = resp.hovered();
    let clicked = resp.clicked();
    if clicked {
        nav.focus(id);
    }
    let hover_t = anim_bool(ui.ctx(), Id::new(("preset_hover", id)), hovered, 0.10);
    let sel_t = anim_bool(ui.ctx(), Id::new(("preset_sel", id)), selected, 0.14);
    let fill = mix(mix(CARD3, CARD_HOVER, hover_t), BLUE, 0.20 * sel_t);
    let border = alpha(
        mix(
            mix(BORDER, FOCUS_BORDER, if focused { 1.0 } else { hover_t * 0.7 }),
            BLUE,
            sel_t,
        ),
        235,
    );
    p.rect(rect, Rounding::same(9.0), fill, Stroke::new(1.0_f32, border));
    p.text(
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(12.5) } else { prop(12.5) },
        mix(TEXT2, Color32::WHITE, sel_t),
    );
    focus_ring(ui, p, id, rect, 9.0, focused);
    clicked
}

/// 冰箱结束任务确认弹窗内的按钮（不参与焦点导航，键盘/手柄由 A 确认、B 取消直接处理）。
fn modal_confirm_button(
    ui: &Ui,
    p: &egui::Painter,
    rect: Rect,
    id: u64,
    label: &str,
    danger: bool,
) -> bool {
    let resp = ui.interact(rect, Id::new(id), Sense::click());
    let hover = anim_bool(ui.ctx(), Id::new(("fridge_modal_hover", id)), resp.hovered(), 0.08);
    let pressed = resp.is_pointer_button_down_on();
    let dr = rect.shrink(if pressed { 1.2 } else { 0.0 });
    let (fill, border, fg) = if danger {
        (
            mix(ROG_RED, Color32::WHITE, 0.14 * hover),
            Color32::TRANSPARENT,
            Color32::from_rgb(0xFF, 0xF6, 0xF7),
        )
    } else {
        (
            mix(CARD2, CARD_HOVER, hover),
            BORDER_LIGHT,
            TEXT,
        )
    };
    p.rect(dr, Rounding::same(9.0), fill, Stroke::new(1.0_f32, border));
    p.text(
        Pos2::new(dr.center().x, dr.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        bold(13.2),
        fg,
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn hotkey_row(
    ui: &Ui,
    p: &egui::Painter,
    nav: &mut Nav,
    r: Rect,
    icon: &str,
    icon_color: Color32,
    icon_bg: Color32,
    title: &str,
    desc: &str,
    combo: &str,
    btn_id: u64,
    enabled: bool,
) -> bool {
    p.rect(r, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
    let it = Rect::from_min_size(Pos2::new(r.left() + 10.0, r.top() + 9.0), egui::vec2(30.0, 30.0));
    p.rect_filled(it, Rounding::same(8.0), icon_bg);
    draw_icon(p, icon, it.center(), 7.3, icon_color, 1.8);

    let btn_w = 56.0;
    let chip_w = 112.0;
    let btn_rect = Rect::from_min_size(Pos2::new(r.right() - 8.0 - btn_w, r.top() + 8.0), egui::vec2(btn_w, 32.0));
    let chip_rect = Rect::from_min_size(
        Pos2::new(btn_rect.left() - 6.0 - chip_w, r.top() + 10.0),
        egui::vec2(chip_w, 28.0),
    );
    let text_left = r.left() + 48.0;
    let text_w = (chip_rect.left() - text_left - 4.0).max(36.0);
    text_elided(p, Pos2::new(text_left, r.top() + 16.0), Align2::LEFT_CENTER, title, bold(11.5), TEXT, text_w);
    text_elided(p, Pos2::new(text_left, r.top() + 34.0), Align2::LEFT_CENTER, desc, prop(8.8), TEXT3, text_w);

    p.rect_filled(chip_rect, Rounding::same(7.0), CARD3);
    p.rect_stroke(chip_rect, Rounding::same(7.0), Stroke::new(1.0_f32, BORDER));
    text_elided(
        p,
        Pos2::new(chip_rect.center().x, chip_rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        combo,
        bold(10.2),
        TEXT,
        chip_w - 8.0,
    );
    button(ui, p, nav, btn_id, btn_rect, enabled, BtnKind::Ghost, None, "重录")
}

impl App {
    // ============================================================ 控制台（首页）

    pub fn page_home(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        // 不画顶部标题行：直接就是主体内容
        let body = area;
        let cw = body.width();

        let frozen = self.monitor.frozen.clone();
        let target = self.monitor.target().cloned();
        let fridge_busy = self.fridge.busy;
        let fridge_busy_text = self.fridge.busy_text.clone();
        let limiter_active = self.limiter.active;
        let limiter_busy = self.limiter.busy;
        let limiter_busy_text = self.limiter.busy_text.clone();
        let limiter_pid = self.limiter.active_pid;
        let fps = self.limiter.target_fps;
        let backend_label = self.limiter.backend.label();
        let target_pid = target.as_ref().map(|t| t.pid).unwrap_or(0);
        let muted = self.muted_on && self.muted_pid == target_pid && target_pid != 0;

        // ---------- 当前目标卡片 ----------
        let card = Rect::from_min_size(body.min, egui::vec2(cw, 106.0));
        let is_frozen = frozen.is_some();
        let accent = if is_frozen { AMBER } else { BLUE };
        panel_card(
            &p,
            card,
            if is_frozen { mix(CARD2, AMBER_BG, 0.45) } else { CARD2 },
            if is_frozen { alpha(AMBER, 150) } else { BORDER },
        );
        let tile_rect = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 16.0), egui::vec2(46.0, 46.0));
        p.rect_filled(tile_rect, Rounding::same(11.0), alpha(accent, 30));
        draw_icon(
            &p,
            if is_frozen { "snow" } else { "gamepad" },
            tile_rect.center(),
            11.5,
            accent,
            2.0,
        );

        let (title, sub, state_tag): (String, String, Option<(&str, Color32, Color32)>) = if let Some(f) = &frozen {
            (
                format!("「{}」", f.title()),
                format!("{} · PID {} · 已释放 {} MB", f.process_name, f.pid, f.released_ram_mb),
                Some(("已冻结", AMBER_BG, AMBER)),
            )
        } else if let Some(t) = &target {
            let tag = if limiter_active && limiter_pid == t.pid {
                Some(("锁帧中", ROG_RED_BG, RED))
            } else if muted {
                Some(("已静音", BLUE_BG, BLUE))
            } else if t.fullscreen {
                Some(("全屏", PURPLE_BG, PURPLE))
            } else if t.is_foreground {
                Some(("前台", BLUE_BG, BLUE))
            } else {
                None
            };
            (
                t.display_title(),
                format!("{} · PID {} · {}", t.name, t.pid, fmt_mb(t.ws)),
                tag,
            )
        } else {
            (
                "未检测到游戏".to_string(),
                "先启动游戏，面板会自动识别前台窗口".to_string(),
                None,
            )
        };
        let text_left = card.left() + 70.0;
        let reserved = if state_tag.is_some() { 74.0 } else { 4.0 };
        text_elided(&p, Pos2::new(text_left, card.top() + 36.0), Align2::LEFT_CENTER, &title, bold(14.0), TEXT, cw - 70.0 - reserved);
        text_elided(&p, Pos2::new(text_left, card.top() + 63.0), Align2::LEFT_CENTER, &sub, prop(10.2), TEXT2, cw - 70.0 - 6.0);
        if let Some((tag, bg, fg)) = state_tag {
            pill(&p, Pos2::new(card.right() - 12.0, card.top() + 36.0), Align2::RIGHT_CENTER, tag, bg, fg, 9.8);
        }

        // ---------- 快捷操作 2×2 磁贴 ----------
        let sec_y = card.bottom() + 18.0;
        p.text(Pos2::new(body.left() + 2.0, sec_y), Align2::LEFT_CENTER, "快捷操作", bold(12.0), TEXT2);
        p.text(Pos2::new(body.right() - 2.0, sec_y), Align2::RIGHT_CENTER, "点按立即执行", prop(9.2), TEXT3);

        let tiles_top = sec_y + 20.0;
        let bottom_need = 8.0 + 42.0 + 10.0 + 46.0;
        let th = (((body.bottom() - tiles_top - bottom_need) - 10.0) / 2.0).clamp(102.0, 128.0);
        let tw = (cw - 10.0) / 2.0;

        let r1 = Rect::from_min_size(Pos2::new(body.left(), tiles_top), egui::vec2(tw, th));
        let r2 = Rect::from_min_size(Pos2::new(r1.right() + 10.0, tiles_top), egui::vec2(tw, th));
        let r3 = Rect::from_min_size(Pos2::new(body.left(), r1.bottom() + 10.0), egui::vec2(tw, th));
        let r4 = Rect::from_min_size(Pos2::new(r3.right() + 10.0, r1.bottom() + 10.0), egui::vec2(tw, th));

        // 1) 游戏冰箱（点按 = 冻结/解冻；长按 3 秒 = 冻结完成后自动休眠）
        let limiter_conflict = limiter_active && limiter_pid == target_pid && target_pid != 0;
        let can_long_home = !fridge_busy && !is_frozen && target.is_some() && !limiter_conflict;
        self.freeze_rect = Some((ids::HOME_FREEZE, r1, can_long_home));
        let hold_p = self.freeze_hold_progress(ids::HOME_FREEZE);
        let hold_pending = self.freeze_hold_pending_sleep(ids::HOME_FREEZE);
        let freeze_sub = if hold_pending {
            "正在冻结，即将休眠…".to_string()
        } else if fridge_busy {
            fridge_busy_text.clone()
        } else if is_frozen {
            "已冻结 · 点按解冻".to_string()
        } else if let Some(p) = hold_p {
            format!("继续按住 {:.1}s 后休眠", ((1.0 - p) * 3.0).max(0.0))
        } else if target.is_some() {
            "点按冻结 · 长按 3s 休眠".to_string()
        } else {
            "冻结并释放内存".to_string()
        };
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::HOME_FREEZE,
            r1,
            !fridge_busy && (is_frozen || target.is_some()),
            "snow",
            "游戏冰箱",
            Some(&freeze_sub),
            AMBER,
            is_frozen || fridge_busy || hold_p.is_some() || hold_pending,
        ) {
            self.pending_actions.push(ids::HOME_FREEZE);
        }
        // 长按进度条（在磁贴底部强调条上方，不遮副标题）
        if let Some(prog) = hold_p {
            let track = Rect::from_min_size(
                Pos2::new(r1.left() + 14.0, r1.bottom() - 8.0),
                egui::vec2(r1.width() - 28.0, 3.0),
            );
            p.rect_filled(track, Rounding::same(1.5), alpha(BORDER, 190));
            let fill = Rect::from_min_size(track.min, egui::vec2(track.width() * prog, 3.0));
            p.rect_filled(fill, Rounding::same(1.5), AMBER);
        }

        // 2) 帧率锁定
        let limit_sub = if limiter_busy {
            limiter_busy_text.clone()
        } else if limiter_active {
            format!("锁帧中 · {} FPS", fps)
        } else {
            format!("开启 · {} FPS", fps)
        };
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::HOME_LIMIT,
            r2,
            !limiter_busy && (limiter_active || target.is_some()),
            "gauge",
            "帧率锁定",
            Some(&limit_sub),
            ROG_RED,
            limiter_active || limiter_busy,
        ) {
            self.pending_actions.push(ids::HOME_LIMIT);
        }

        // 3) 帧率设置（跳转锁帧页）
        let fps_sub = format!("{} FPS · {}", fps, backend_label);
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::HOME_FPS,
            r3,
            true,
            "tune",
            "帧率设置",
            Some(&fps_sub),
            BLUE,
            false,
        ) {
            self.pending_actions.push(ids::HOME_FPS);
        }

        // 4) 游戏静音（按进程 WASAPI 会话）
        let mute_sub = if is_frozen {
            "冰箱中不可用".to_string()
        } else if target.is_none() {
            "无游戏目标".to_string()
        } else if muted {
            "已静音 · 点按恢复".to_string()
        } else {
            "仅静音这个游戏".to_string()
        };
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::HOME_MUTE,
            r4,
            target.is_some() && !is_frozen && !fridge_busy,
            "speaker",
            "游戏静音",
            Some(&mute_sub),
            BLUE,
            muted,
        ) {
            self.pending_actions.push(ids::HOME_MUTE);
        }

        // ---------- 刷新 / 设置 ----------
        let row_y = r3.bottom() + 10.0;
        let bw = (cw - 8.0) / 2.0;
        let b1 = Rect::from_min_size(Pos2::new(body.left(), row_y), egui::vec2(bw, 42.0));
        let b2 = Rect::from_min_size(Pos2::new(b1.right() + 8.0, row_y), egui::vec2(bw, 42.0));
        if button(ui, &p, &mut self.nav, ids::HOME_REFRESH, b1, true, BtnKind::Ghost, Some("refresh"), "刷新识别") {
            self.pending_actions.push(ids::HOME_REFRESH);
        }
        if button(ui, &p, &mut self.nav, ids::HOME_GOTO_SETTINGS, b2, true, BtnKind::Ghost, Some("gear"), "设置") {
            self.pending_actions.push(ids::HOME_GOTO_SETTINGS);
        }

        // ---------- 底部说明：呼出键提示 ----------
        let tip_y = body.bottom() - 40.0;
        let tip1 = format!(
            "呼出：{} / 手柄 {}（也可点托盘）",
            self.settings.panel_hotkey_text(),
            self.settings.panel_pad_text()
        );
        draw_icon(&p, "bolt", Pos2::new(body.left() + 9.0, tip_y), 6.5, ROG_RED, 1.8);
        text_elided(
            &p,
            Pos2::new(body.left() + 24.0, tip_y),
            Align2::LEFT_CENTER,
            &tip1,
            prop(9.5),
            TEXT2,
            cw - 24.0,
        );
        let tip2 = "冰箱 / 锁帧 / 静音 / 磁贴 · 长按冰箱 3s 休眠 · 设置可改键与动画";
        text_elided(
            &p,
            Pos2::new(body.left() + 24.0, tip_y + 19.0),
            Align2::LEFT_CENTER,
            tip2,
            prop(9.2),
            TEXT3,
            cw - 24.0,
        );
    }

    // ============================================================ 游戏冰箱

    pub fn page_fridge(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = area;
        let cw = body.width();

        let frozen = self.monitor.frozen.clone();
        let is_frozen = frozen.is_some();
        let target = self.monitor.target().cloned();
        let fridge_busy = self.fridge.busy;
        let busy_text = self.fridge.busy_text.clone();
        let manual = self.monitor.manual_pid != 0;

        // 顶部目标 / 冻结记录卡片 + 主操作按钮
        let card = Rect::from_min_size(body.min, egui::vec2(cw, 106.0));
        if let Some(f) = &frozen {
            panel_card(&p, card, mix(CARD2, AMBER_BG, 0.5), alpha(AMBER, 160));
            let it = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 16.0), egui::vec2(46.0, 46.0));
            p.rect_filled(it, Rounding::same(11.0), alpha(AMBER, 34));
            draw_icon(&p, "snow", it.center(), 11.5, AMBER, 2.0);
            let btn = Rect::from_min_size(Pos2::new(card.right() - 12.0 - 92.0, card.top() + 32.0), egui::vec2(92.0, 42.0));
            let title = format!("「{}」", f.title());
            let mut meta = format!("{} · PID {} · 释放 {} MB", f.process_name, f.pid, f.released_ram_mb);
            if f.muted_by_fridge && !f.was_muted_before {
                meta.push_str(" · 已静音");
            }
            text_elided(&p, Pos2::new(card.left() + 70.0, card.top() + 36.0), Align2::LEFT_CENTER, &title, bold(13.5), TEXT, cw - 70.0 - 104.0);
            text_elided(&p, Pos2::new(card.left() + 70.0, card.top() + 63.0), Align2::LEFT_CENTER, &meta, prop(10.0), TEXT2, cw - 70.0 - 104.0);
            if button(ui, &p, &mut self.nav, ids::FRIDGE_THAW, btn, !fridge_busy, BtnKind::Amber, Some("unlock"), "解冻") {
                self.pending_actions.push(ids::FRIDGE_THAW);
            }
        } else {
            panel_card(&p, card, CARD2, BORDER);
            let it = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 16.0), egui::vec2(46.0, 46.0));
            p.rect_filled(it, Rounding::same(11.0), BLUE_BG);
            draw_icon(&p, "gamepad", it.center(), 11.5, BLUE, 2.0);
            let (title, sub) = if fridge_busy {
                ("正在冻结…".to_string(), busy_text.clone())
            } else if let Some(t) = &target {
                let mut sub = String::new();
                if t.known_game && !t.platform.is_empty() {
                    sub.push_str(&t.platform);
                    sub.push_str(" · ");
                }
                if t.minimized {
                    sub.push_str("已最小化 · ");
                }
                sub.push_str(&format!("{} · PID {} · {}", t.name, t.pid, fmt_mb(t.ws)));
                (t.display_title(), sub)
            } else {
                ("未检测到游戏".to_string(), "请先启动游戏，再点右上角刷新".to_string())
            };
            let btn = Rect::from_min_size(Pos2::new(card.right() - 12.0 - 96.0, card.top() + 31.0), egui::vec2(96.0, 42.0));
            text_elided(&p, Pos2::new(card.left() + 70.0, card.top() + 36.0), Align2::LEFT_CENTER, &title, bold(13.5), TEXT, cw - 70.0 - 110.0);
            text_elided(&p, Pos2::new(card.left() + 70.0, card.top() + 63.0), Align2::LEFT_CENTER, &sub, prop(10.0), TEXT2, cw - 70.0 - 110.0);
            let limiter_conflict = self.limiter.active
                && target.as_ref().map(|t| t.pid == self.limiter.active_pid).unwrap_or(false);
            let can_long_fridge = !fridge_busy && target.is_some() && !limiter_conflict;
            self.freeze_rect = Some((ids::FRIDGE_TOGGLE, btn, can_long_fridge));
            let hold_p = self.freeze_hold_progress(ids::FRIDGE_TOGGLE);
            let hold_pending = self.freeze_hold_pending_sleep(ids::FRIDGE_TOGGLE);
            let btn_label = if hold_pending {
                "即将休眠"
            } else if hold_p.is_some() {
                "按住…"
            } else {
                "冻结"
            };
            if button(
                ui,
                &p,
                &mut self.nav,
                ids::FRIDGE_TOGGLE,
                btn,
                !fridge_busy && target.is_some(),
                BtnKind::Primary,
                Some("snow"),
                btn_label,
            ) {
                self.pending_actions.push(ids::FRIDGE_TOGGLE);
            }
            if let Some(prog) = hold_p {
                // 长按进度条贴在按钮下方（卡片底部留白内）
                let track = Rect::from_min_size(
                    Pos2::new(btn.left() + 4.0, btn.bottom() + 8.0),
                    egui::vec2(btn.width() - 8.0, 3.0),
                );
                p.rect_filled(track, Rounding::same(1.5), alpha(BORDER, 200));
                let fill = Rect::from_min_size(track.min, egui::vec2(track.width() * prog, 3.0));
                p.rect_filled(fill, Rounding::same(1.5), AMBER);
            }
        }

        // 列表标题 + 刷新 / 恢复自动
        let sec_y = card.bottom() + 19.0;
        p.text(Pos2::new(body.left() + 2.0, sec_y), Align2::LEFT_CENTER, "选择目标", bold(12.0), TEXT2);
        if manual {
            let auto_btn = Rect::from_min_size(Pos2::new(body.right() - 106.0, sec_y - 17.0), egui::vec2(106.0, 32.0));
            if button(ui, &p, &mut self.nav, ids::FRIDGE_AUTO, auto_btn, true, BtnKind::Ghost, None, "恢复自动") {
                self.pending_actions.push(ids::FRIDGE_AUTO);
            }
            text_elided(
                &p,
                Pos2::new(auto_btn.left() - 10.0, sec_y),
                Align2::RIGHT_CENTER,
                "X 切换自动 · Y 结束任务",
                prop(9.2),
                TEXT3,
                (auto_btn.left() - 10.0 - body.left() - 2.0).max(40.0),
            );
        } else {
            let rf = Rect::from_min_size(Pos2::new(body.right() - 78.0, sec_y - 16.0), egui::vec2(78.0, 30.0));
            if button(ui, &p, &mut self.nav, ids::FRIDGE_REFRESH, rf, true, BtnKind::Ghost, None, "刷新") {
                self.pending_actions.push(ids::FRIDGE_REFRESH);
            }
            text_elided(
                &p,
                Pos2::new(rf.left() - 10.0, sec_y),
                Align2::RIGHT_CENTER,
                "A 选目标 · X 自动 · Y 结束任务",
                prop(9.2),
                TEXT3,
                (rf.left() - 10.0 - body.left() - 2.0).max(40.0),
            );
        }

        // 列表
        let list_rect = Rect::from_min_max(Pos2::new(body.left(), sec_y + 20.0), body.max);
        panel_card(&p, list_rect, CARD, BORDER);
        let view = list_rect.shrink(8.0);
        let view_h = view.height();
        let entries = self.monitor.entries.clone();
        let row_h = 68.0f32;
        let gap = 6.0f32;
        let stride = row_h + gap;
        let total_h = (entries.len() as f32 * stride - gap).max(0.0);
        let max_scroll = (total_h - view_h).max(0.0);

        // 焦点行滚入可见区域
        if let Some(cur) = self.nav.current() {
            if ids::is_row(cur) {
                let pid = ids::row_pid(cur);
                if let Some(idx) = entries.iter().position(|e| e.pid == pid) {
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

        if entries.is_empty() {
            p.text(
                Pos2::new(list_rect.center().x, list_rect.center().y - 18.0),
                Align2::CENTER_CENTER,
                "没有可冻结的窗口",
                bold(13.0),
                TEXT2,
            );
            p.text(
                Pos2::new(list_rect.center().x, list_rect.center().y + 14.0),
                Align2::CENTER_CENTER,
                "启动游戏后点右上角「刷新」",
                prop(10.5),
                TEXT3,
            );
        } else {
            let clipped = p.with_clip_rect(list_rect.shrink(2.0));
            for (i, e) in entries.iter().enumerate() {
                let top = view.top() + i as f32 * stride - self.scroll_fridge;
                let rr = Rect::from_min_max(
                    Pos2::new(view.left(), top),
                    Pos2::new(view.right() - 6.0, top + row_h),
                );
                if rr.bottom() < view.top() - 4.0 || rr.top() > view.bottom() + 4.0 {
                    continue;
                }
                let rid = ids::row_id(e.pid);
                let resp = ui.interact(rr, Id::new(rid), Sense::click());
                let focused = self.nav.register(rid, rr);
                let hovered = pointer_pos
                    .map(|pos| rr.contains(pos) && view.contains(pos))
                    .unwrap_or(false);
                if resp.clicked() && pointer_pos.map(|pos| view.contains(pos)).unwrap_or(false) {
                    self.nav.focus(rid);
                    self.pending_actions.push(rid);
                }
                let is_target = !is_frozen && self.monitor.target_pid == e.pid;
                let fill = if is_target {
                    mix(CARD2, BLUE, 0.16)
                } else if hovered || focused {
                    CARD_HOVER
                } else {
                    CARD2
                };
                let border = if is_target {
                    alpha(BLUE, 170)
                } else if focused {
                    FOCUS_BORDER
                } else {
                    alpha(BORDER, 190)
                };
                clipped.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, border));

                let icon_rect = Rect::from_min_size(Pos2::new(rr.left() + 10.0, rr.top() + 15.0), egui::vec2(38.0, 38.0));
                clipped.rect_filled(icon_rect, Rounding::same(9.0), CARD3);
                let likely = Monitor::is_likely_game(e);
                draw_icon(
                    &clipped,
                    if likely { "gamepad" } else { "window" },
                    icon_rect.center(),
                    8.8,
                    if likely { BLUE } else { TEXT2 },
                    1.7,
                );

                let mut badge_w = 0.0;
                if is_target {
                    let w = pill(&clipped, Pos2::new(rr.right() - 8.0, rr.top() + 23.0), Align2::RIGHT_CENTER, "当前目标", BLUE_SOFT, Color32::from_rgb(0xBF, 0xE9, 0xFF), 9.0);
                    badge_w = w + 6.0;
                } else if e.is_foreground {
                    let w = pill(&clipped, Pos2::new(rr.right() - 8.0, rr.top() + 23.0), Align2::RIGHT_CENTER, "前台", BLUE_BG, BLUE, 9.0);
                    badge_w = w + 6.0;
                }
                let text_w = (rr.width() - 58.0 - badge_w - 6.0).max(60.0);
                text_elided(&clipped, Pos2::new(rr.left() + 55.0, rr.top() + 24.0), Align2::LEFT_CENTER, &e.title, bold(12.0), TEXT, text_w);
                let mut meta = String::new();
                if e.known_game && !e.platform.is_empty() {
                    meta.push_str(&e.platform);
                    meta.push_str(" · ");
                }
                if e.minimized {
                    meta.push_str("已最小化 · ");
                }
                meta.push_str(&format!("{} · PID {} · {}", e.name, e.pid, fmt_mb(e.ws)));
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 55.0, rr.top() + 47.0),
                    Align2::LEFT_CENTER,
                    &meta,
                    prop(9.5),
                    TEXT2,
                    rr.width() - 64.0,
                );
                focus_ring(ui, &clipped, rid, rr, 10.0, focused);
            }
            scrollbar(
                &p,
                Rect::from_min_max(Pos2::new(list_rect.right() - 9.0, list_rect.top() + 8.0), Pos2::new(list_rect.right(), list_rect.bottom() - 8.0)),
                self.scroll_fridge,
                view_h,
                total_h,
            );
        }

        if self.fridge_close_confirm.is_some() {
            self.freeze_rect = None;
            self.draw_fridge_close_modal(ui, body);
        }
    }

    /// 冰箱页「结束任务」局部确认弹窗：A 确认强制结束进程，B 取消。
    fn draw_fridge_close_modal(&mut self, ui: &mut Ui, area: Rect) {
        let Some(target) = self.fridge_close_confirm.clone() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let cw = (area.width() - 24.0).max(300.0);
        let card_h = 268.0;
        let t = if animations_enabled() && self.modal_kind == 3 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let frozen = self
            .monitor
            .frozen
            .as_ref()
            .map(|f| f.pid == target.pid)
            .unwrap_or(false);
        let title = target.display_title();
        let name = if target.name.is_empty() {
            "未知进程".to_string()
        } else {
            target.name.clone()
        };
        let mut clicks: Vec<u64> = Vec::new();
        egui::Area::new(egui::Id::new("fridge_close_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(area.min)
            .show(&ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                // 吃掉底层点击
                let _ = ui.interact(area, egui::Id::new(0x24FF_FFF0u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(RED, 190)));

                let it = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 18.0), egui::vec2(44.0, 44.0));
                p.rect_filled(it, Rounding::same(10.0), RED_BG);
                draw_icon(&p, "exit", it.center(), 10.5, RED, 2.0);
                p.text(Pos2::new(card.left() + 74.0, card.top() + 32.0), Align2::LEFT_CENTER, "结束任务？", bold(16.0), TEXT);
                p.text(Pos2::new(card.right() - 18.0, card.top() + 32.0), Align2::RIGHT_CENTER, "A 确认 · B 取消", prop(9.2), TEXT3);
                p.text(Pos2::new(card.left() + 74.0, card.top() + 52.0), Align2::LEFT_CENTER, "将强制结束该应用的进程", prop(9.4), TEXT3);

                let info = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 80.0), egui::vec2(cw - 36.0, 66.0));
                p.rect(info, Rounding::same(9.0), CARD2, Stroke::new(1.0_f32, BORDER));
                text_elided(
                    &p,
                    Pos2::new(info.left() + 12.0, info.top() + 23.0),
                    Align2::LEFT_CENTER,
                    &title,
                    bold(12.8),
                    TEXT,
                    info.width() - 24.0,
                );
                text_elided(
                    &p,
                    Pos2::new(info.left() + 12.0, info.top() + 46.0),
                    Align2::LEFT_CENTER,
                    &format!("{} · PID {}", name, target.pid),
                    prop(9.6),
                    TEXT2,
                    info.width() - 24.0,
                );

                let warning = if frozen {
                    "该应用当前在冰箱中冻结，结束任务会直接终止它且无法恢复。"
                } else {
                    "未保存的内容会丢失，操作不可撤销。"
                };
                text_elided(
                    &p,
                    Pos2::new(card.left() + 18.0, card.top() + 169.0),
                    Align2::LEFT_CENTER,
                    warning,
                    prop(9.6),
                    AMBER,
                    cw - 36.0,
                );

                let bw = (cw - 36.0 - 8.0) / 2.0;
                let btn_y = card.top() + 204.0;
                let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, btn_y), egui::vec2(bw, 44.0));
                let ok = Rect::from_min_size(Pos2::new(cancel.right() + 8.0, btn_y), egui::vec2(bw, 44.0));
                if modal_confirm_button(ui, &p, cancel, ids::FRIDGE_CLOSE_CANCEL, "B  取消", false) {
                    clicks.push(ids::FRIDGE_CLOSE_CANCEL);
                }
                if modal_confirm_button(ui, &p, ok, ids::FRIDGE_CLOSE_OK, "A  确认结束", true) {
                    clicks.push(ids::FRIDGE_CLOSE_OK);
                }
            });
        for cid in clicks {
            self.pending_actions.push(cid);
        }
    }

    // ============================================================ 帧率锁定

    pub fn page_limiter(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let active = self.limiter.active;
        let busy = self.limiter.busy;
        let fps = self.limiter.target_fps;
        let backend = self.limiter.backend;
        let active_pid = self.limiter.active_pid;
        let measured = self.limiter.measured_fps;
        let active_title = self.limiter.active_title.clone();
        let last_error = self.limiter.last_error.clone();
        let notice = self.limiter.notice.clone();
        let busy_text = self.limiter.busy_text.clone();
        let target = self.monitor.target().cloned();
        let rtss_installed = self.rtss_installed;
        let rtss_running = rtss::running().is_some();

        let body = area;
        // 状态标签放在目标帧率卡片右上角
        let (st_text, st_color) = if busy {
            ("准备中…", BLUE)
        } else if active {
            ("● 锁帧中", GREEN)
        } else {
            ("○ 未锁帧", TEXT3)
        };
        p.text(Pos2::new(body.right() - 16.0, body.top() + 23.0), Align2::RIGHT_CENTER, st_text, bold(10.5), st_color);
        let cw = body.width();

        // ---------- 目标帧率卡片 ----------
        let fps_card = Rect::from_min_size(body.min, egui::vec2(cw, 164.0));
        panel_card(
            &p,
            fps_card,
            CARD2,
            if active { alpha(ROG_RED, 160) } else { BORDER },
        );
        p.text(Pos2::new(fps_card.left() + 16.0, fps_card.top() + 23.0), Align2::LEFT_CENTER, "目标帧率", prop(10.2), TEXT3);

        let num = format!("{}", fps);
        p.text(Pos2::new(fps_card.left() + 16.0, fps_card.top() + 64.0), Align2::LEFT_CENTER, &num, bold(34.0), TEXT);
        let nw = p.layout_no_wrap(num, bold(34.0), TEXT).size().x;
        p.text(Pos2::new(fps_card.left() + 26.0 + nw, fps_card.top() + 72.0), Align2::LEFT_CENTER, "FPS", bold(11.5), TEXT3);

        let bsize = 46.0;
        let minus = Rect::from_min_size(Pos2::new(fps_card.right() - 16.0 - bsize * 2.0 - 8.0, fps_card.top() + 29.0), egui::vec2(bsize, bsize));
        let plus = Rect::from_min_size(Pos2::new(fps_card.right() - 16.0 - bsize, fps_card.top() + 29.0), egui::vec2(bsize, bsize));
        if button(ui, &p, &mut self.nav, ids::LIMIT_MINUS, minus, fps > MIN_FPS, BtnKind::Soft, Some("minus"), "") {
            self.pending_actions.push(ids::LIMIT_MINUS);
        }
        if button(ui, &p, &mut self.nav, ids::LIMIT_PLUS, plus, fps < MAX_FPS, BtnKind::Soft, Some("plus"), "") {
            self.pending_actions.push(ids::LIMIT_PLUS);
        }

        let pgap = 6.0;
        let pw = (fps_card.width() - 32.0 - pgap * (FPS_PRESETS.len() as f32 - 1.0)) / FPS_PRESETS.len() as f32;
        let py = fps_card.bottom() - 12.0 - 38.0;
        for (i, pfps) in FPS_PRESETS.iter().enumerate() {
            let pr = Rect::from_min_size(Pos2::new(fps_card.left() + 16.0 + i as f32 * (pw + pgap), py), egui::vec2(pw, 38.0));
            let pid = ids::preset_id(*pfps);
            if preset_tile(ui, &p, &mut self.nav, pid, pr, &pfps.to_string(), *pfps == fps) {
                self.pending_actions.push(pid);
            }
        }

        // ---------- 锁帧引擎（两张磁贴） ----------
        let eng_y = fps_card.bottom() + 10.0;
        let tw = (cw - 10.0) / 2.0;
        let th = 96.0;
        let e1 = Rect::from_min_size(Pos2::new(body.left(), eng_y), egui::vec2(tw, th));
        let e2 = Rect::from_min_size(Pos2::new(e1.right() + 10.0, eng_y), egui::vec2(tw, th));
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::LIMIT_BACKEND_BUILTIN,
            e1,
            true,
            "bolt",
            "内置引擎",
            Some("免安装 · DX9 / DX11"),
            BLUE,
            backend == LimitBackend::BuiltIn,
        ) {
            self.pending_actions.push(ids::LIMIT_BACKEND_BUILTIN);
        }
        let rtss_sub = if rtss_installed {
            if rtss_running {
                "VK / GL · 运行中"
            } else {
                "VK / GL · 未运行"
            }
        } else {
            "未检测到 RTSS"
        };
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::LIMIT_BACKEND_RTSS,
            e2,
            true,
            "gauge",
            "RTSS",
            Some(rtss_sub),
            PURPLE,
            backend == LimitBackend::Rtss,
        ) {
            self.pending_actions.push(ids::LIMIT_BACKEND_RTSS);
        }

        // ---------- 主操作按钮 ----------
        let act_rect = Rect::from_min_size(Pos2::new(body.left(), e1.bottom() + 10.0), egui::vec2(cw, 50.0));
        let same_target = target.as_ref().map(|t| t.pid == active_pid).unwrap_or(false);
        let (act_label, act_kind, act_icon, act_enabled): (String, BtnKind, &str, bool) = if busy {
            (busy_text.clone(), BtnKind::Soft, "clock", false)
        } else if active {
            if target.is_some() && !same_target {
                ("改锁到当前目标".to_string(), BtnKind::Primary, "lock", true)
            } else {
                ("停止锁帧".to_string(), BtnKind::Soft, "stop", true)
            }
        } else {
            (
                format!("开启锁帧 · {} FPS", fps),
                BtnKind::Primary,
                "lock",
                target.is_some(),
            )
        };
        if button(ui, &p, &mut self.nav, ids::LIMIT_TOGGLE, act_rect, act_enabled, act_kind, Some(act_icon), &act_label) {
            self.pending_actions.push(ids::LIMIT_TOGGLE);
        }

        // ---------- 状态卡片 ----------
        let st_card = Rect::from_min_size(Pos2::new(body.left(), act_rect.bottom() + 10.0), egui::vec2(cw, (body.bottom() - act_rect.bottom() - 10.0).max(124.0)));
        let err_mode = !last_error.is_empty() && !active;
        // 已锁帧但带有重要提示（例如 RTSS 晚于游戏启动、需重启游戏才生效）时，也在状态卡上持续展示
        let active_notice = active && !notice.is_empty();
        let notice_mode = !notice.is_empty() && !active && !err_mode;
        let warn_card = notice_mode || active_notice;
        panel_card(
            &p,
            st_card,
            if err_mode {
                mix(CARD2, RED_BG, 0.6)
            } else if warn_card {
                mix(CARD2, AMBER_BG, 0.5)
            } else {
                CARD2
            },
            if err_mode {
                alpha(RED, 150)
            } else if warn_card {
                alpha(AMBER, 140)
            } else {
                BORDER
            },
        );
        let (state_text, state_color) = if active {
            (format!("锁帧中 · {}", backend.label()), GREEN)
        } else if err_mode {
            ("出错了".to_string(), RED)
        } else if notice_mode {
            ("提示".to_string(), AMBER)
        } else {
            ("未锁帧".to_string(), TEXT2)
        };
        p.circle_filled(Pos2::new(st_card.left() + 18.0, st_card.top() + 25.0), 4.5, state_color);
        p.text(Pos2::new(st_card.left() + 31.0, st_card.top() + 25.0), Align2::LEFT_CENTER, &state_text, bold(12.0), TEXT);

        // 实时 / 目标帧率大数字
        let (big, big_color, suffix): (String, Color32, &str) = if active {
            if backend == LimitBackend::BuiltIn && measured > 0.05 {
                (format!("{:.1}", measured), GREEN, "实时 FPS")
            } else {
                (format!("{}", fps), GREEN, "目标 FPS")
            }
        } else {
            ("—".to_string(), TEXT3, "FPS")
        };
        p.text(Pos2::new(st_card.left() + 16.0, st_card.top() + 76.0), Align2::LEFT_CENTER, &big, bold(32.0), big_color);
        let bw = p.layout_no_wrap(big, bold(32.0), big_color).size().x;
        p.text(Pos2::new(st_card.left() + 26.0 + bw, st_card.top() + 84.0), Align2::LEFT_CENTER, suffix, prop(10.5), TEXT3);

        let caption = if active_notice {
            notice.clone()
        } else if active {
            format!("「{}」 · PID {} · 目标 {} FPS", active_title, active_pid, fps)
        } else if err_mode {
            last_error.clone()
        } else if notice_mode {
            notice.clone()
        } else {
            format!("当前引擎：{} · 目标 {} FPS", backend.label(), fps)
        };
        let cap_color = if err_mode { RED } else if warn_card { AMBER } else { TEXT2 };
        text_elided(
            &p,
            Pos2::new(st_card.left() + 16.0, st_card.top() + 116.0),
            Align2::LEFT_CENTER,
            &caption,
            prop(10.2),
            cap_color,
            st_card.width() - 32.0,
        );

        let hint = if st_card.height() > 150.0 {
            Some("Y 切换引擎 · 使用 RTSS 时会请求一次管理员授权并自动启动 RTSS")
        } else {
            None
        };
        if let Some(h) = hint {
            let hy = st_card.bottom() - 19.0;
            hairline(&p, st_card.left() + 14.0, st_card.right() - 14.0, hy - 13.0);
            text_elided(
                &p,
                Pos2::new(st_card.left() + 16.0, hy),
                Align2::LEFT_CENTER,
                h,
                prop(9.0),
                TEXT3,
                st_card.width() - 32.0,
            );
        }
    }

    // ============================================================ 设置

    pub fn page_settings(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        // 不画顶部标题行：直接就是主体内容
        let body = area;
        let cw = body.width();
        let rec_ok = self.recording.is_none();

        // ---------- 呼出面板：键盘 + 手柄两套独立快捷键（手柄只保留一套） ----------
        let open_card = Rect::from_min_size(body.min, egui::vec2(cw, 120.0));
        panel_card(&p, open_card, CARD2, BORDER);
        let r1 = Rect::from_min_size(Pos2::new(open_card.left() + 8.0, open_card.top() + 6.0), egui::vec2(cw - 16.0, 50.0));
        let r2 = Rect::from_min_size(Pos2::new(open_card.left() + 8.0, open_card.top() + 58.0), egui::vec2(cw - 16.0, 50.0));
        if hotkey_row(
            ui,
            &p,
            &mut self.nav,
            r1,
            "window",
            BLUE,
            BLUE_BG,
            "呼出面板 · 键盘",
            "全局快捷键，游戏中也能呼出",
            &self.settings.panel_hotkey_text(),
            ids::SET_HOTKEY_PANEL_KEY,
            rec_ok,
        ) {
            self.pending_actions.push(ids::SET_HOTKEY_PANEL_KEY);
        }
        if hotkey_row(
            ui,
            &p,
            &mut self.nav,
            r2,
            "gamepad",
            ROG_RED,
            ROG_RED_BG,
            "呼出面板 · 手柄",
            "默认 LB+RB+菜单，可自行录制",
            &self.settings.panel_pad_text(),
            ids::SET_HOTKEY_PANEL_PAD,
            rec_ok,
        ) {
            self.pending_actions.push(ids::SET_HOTKEY_PANEL_PAD);
        }

        // ---------- 外观与行为：动画 / 自动恢复锁帧 ----------
        let beh_card = Rect::from_min_size(
            Pos2::new(body.left(), open_card.bottom() + 8.0),
            egui::vec2(cw, 116.0),
        );
        panel_card(&p, beh_card, CARD2, BORDER);
        let row = |i: usize| {
            Rect::from_min_size(
                Pos2::new(beh_card.left() + 8.0, beh_card.top() + 6.0 + i as f32 * 52.0),
                egui::vec2(cw - 16.0, 48.0),
            )
        };

        // 1) 动画效果
        let g3 = row(0);
        p.rect(g3, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let gi3 = Rect::from_min_size(Pos2::new(g3.left() + 10.0, g3.top() + 9.0), egui::vec2(30.0, 30.0));
        p.rect_filled(gi3, Rounding::same(8.0), BLUE_BG);
        draw_icon(&p, "bolt", gi3.center(), 7.3, BLUE, 1.8);
        p.text(Pos2::new(g3.left() + 48.0, g3.top() + 15.0), Align2::LEFT_CENTER, "动画效果", bold(11.5), TEXT);
        text_elided(
            &p,
            Pos2::new(g3.left() + 48.0, g3.top() + 34.0),
            Align2::LEFT_CENTER,
            "页面滑动 / 按钮反馈 / 显隐过渡；关闭后瞬时切换更省资源",
            prop(8.5),
            TEXT3,
            cw - 48.0 - 68.0,
        );
        let sw3 = Rect::from_min_size(Pos2::new(g3.right() - 8.0 - 54.0, g3.top() + 6.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::SET_ANIMATIONS, sw3, self.settings.animations, true) {
            self.pending_actions.push(ids::SET_ANIMATIONS);
        }

        // 2) 自动恢复锁帧
        let g4 = row(1);
        p.rect(g4, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let gi4 = Rect::from_min_size(Pos2::new(g4.left() + 10.0, g4.top() + 9.0), egui::vec2(30.0, 30.0));
        p.rect_filled(gi4, Rounding::same(8.0), AMBER_BG);
        draw_icon(&p, "clock", gi4.center(), 7.3, AMBER, 1.8);
        p.text(Pos2::new(g4.left() + 48.0, g4.top() + 15.0), Align2::LEFT_CENTER, "自动恢复锁帧", bold(11.5), TEXT);
        text_elided(
            &p,
            Pos2::new(g4.left() + 48.0, g4.top() + 34.0),
            Align2::LEFT_CENTER,
            "记住游戏与帧率，下次启动自动开启（不占用快捷键）",
            prop(8.5),
            TEXT3,
            cw - 48.0 - 68.0,
        );
        let sw4 = Rect::from_min_size(Pos2::new(g4.right() - 8.0 - 54.0, g4.top() + 6.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::LIMIT_REMEMBER, sw4, self.settings.limit_remember, true) {
            self.pending_actions.push(ids::LIMIT_REMEMBER);
        }

        // ---------- 底部按钮 ----------
        let btn_y = body.bottom() - 42.0;

        // ---------- 掌机操作提示（填充剩余空间） ----------
        let tips_top = beh_card.bottom() + 8.0;
        let tips_card = Rect::from_min_max(
            Pos2::new(body.left(), tips_top),
            Pos2::new(body.right(), (btn_y - 10.0).max(tips_top + 86.0)),
        );
        panel_card(&p, tips_card, CARD2, BORDER);
        p.text(Pos2::new(tips_card.left() + 14.0, tips_card.top() + 20.0), Align2::LEFT_CENTER, "掌机操作提示", bold(10.8), TEXT3);
        let tips = [
            "十字键 移动焦点 · A 确认 · B 返回上一级（最外层才关闭）".to_string(),
            "冰箱：X 切换自动 · Y 结束任务 · 磁贴：Y 编辑 / B 退出".to_string(),
            format!(
                "呼出：{} / 手柄 {}（也可点托盘）",
                self.settings.panel_hotkey_text(),
                self.settings.panel_pad_text()
            ),
            format!("v{} · Rust + egui · 单 exe 无驱动", APP_VERSION),
        ];
        for (i, line) in tips.iter().enumerate() {
            text_elided(
                &p,
                Pos2::new(tips_card.left() + 14.0, tips_card.top() + 46.0 + i as f32 * 23.0),
                Align2::LEFT_CENTER,
                line,
                if i == 3 { prop(8.8) } else { prop(9.4) },
                if i == 3 { TEXT3 } else { TEXT2 },
                cw - 28.0,
            );
        }

        let bw = (cw - 8.0) / 2.0;
        let open_b = Rect::from_min_size(Pos2::new(body.left(), btn_y), egui::vec2(bw, 42.0));
        let exit_b = Rect::from_min_size(Pos2::new(open_b.right() + 8.0, btn_y), egui::vec2(bw, 42.0));
        if button(ui, &p, &mut self.nav, ids::SET_OPEN_DATA, open_b, true, BtnKind::Ghost, Some("folder"), "打开数据目录") {
            self.pending_actions.push(ids::SET_OPEN_DATA);
        }
        if button(ui, &p, &mut self.nav, ids::SET_EXIT, exit_b, true, BtnKind::Ghost, Some("exit"), "退出工具箱") {
            self.pending_actions.push(ids::SET_EXIT);
        }
    }
}
