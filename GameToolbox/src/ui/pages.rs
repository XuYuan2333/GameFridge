//! ROG Command Center 风格右侧窄面板页面：控制台 / 游戏冰箱 / 帧率锁定 / CPU / 磁贴 / 设置。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::cpu_tune::{
    FREQ_MAX_MHZ, FREQ_MIN_MHZ, FREQ_STEP_MHZ, MAX_CORE_SELECT,
};
use crate::monitor::Monitor;
use crate::store::{FPS_PRESETS, MAX_FPS, MIN_FPS};

fn fmt_mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

/// 目标/列表共用的精简元信息：平台 · 最小化 · 内存（不显示 PID / exe 名）
fn target_meta(e: &crate::native::WindowEntry) -> String {
    let mut s = String::new();
    if e.known_game && !e.platform.is_empty() {
        s.push_str(&e.platform);
        s.push_str(" · ");
    }
    if e.minimized {
        s.push_str("已最小化 · ");
    }
    s.push_str(&fmt_mb(e.ws));
    s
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

/// CPU 页的选择芯片：支持禁用态与强调色。
fn choice_tile(
    ui: &Ui,
    p: &egui::Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    label: &str,
    selected: bool,
    enabled: bool,
    accent: Color32,
) -> bool {
    let resp = ui.interact(rect, Id::new(id), Sense::click());
    let focused = nav.register(id, rect);
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked();
    if clicked {
        nav.focus(id);
    }
    let hover_t = anim_bool(ui.ctx(), Id::new(("choice_hover", id)), hovered, 0.10);
    let sel_t = anim_bool(ui.ctx(), Id::new(("choice_sel", id)), selected, 0.14);
    let base = if enabled { CARD3 } else { CARD };
    let fill = mix(mix(base, CARD_HOVER, hover_t), accent, 0.22 * sel_t);
    let border = alpha(
        mix(
            mix(
                BORDER,
                FOCUS_BORDER,
                if focused && enabled { 1.0 } else { hover_t * 0.6 },
            ),
            accent,
            sel_t,
        ),
        if enabled { 235 } else { 130 },
    );
    p.rect(rect, Rounding::same(9.0), fill, Stroke::new(1.0_f32, border));
    text_elided(
        p,
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(12.5) } else { prop(12.5) },
        if !enabled {
            alpha(TEXT3, 140)
        } else {
            mix(TEXT2, Color32::WHITE, sel_t)
        },
        rect.width() - 6.0,
    );
    focus_ring(ui, p, id, rect, 9.0, focused && enabled);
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
    combo: &str,
    btn_id: u64,
    enabled: bool,
    vk_btn_id: Option<u64>,
) -> (bool, bool) {
    p.rect(r, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
    let it = Rect::from_min_size(Pos2::new(r.left() + 10.0, r.top() + 9.0), egui::vec2(30.0, 30.0));
    p.rect_filled(it, Rounding::same(8.0), icon_bg);
    draw_icon(p, icon, it.center(), 7.3, icon_color, 1.8);

    let has_vk = vk_btn_id.is_some();
    let vk_w = if has_vk { 44.0 } else { 0.0 };
    let vk_gap = if has_vk { 5.0 } else { 0.0 };
    let btn_w = if has_vk { 48.0 } else { 56.0 };
    let chip_w = if has_vk { 90.0 } else { 112.0 };
    let btn_rect = Rect::from_min_size(
        Pos2::new(r.right() - 8.0 - vk_w - vk_gap - btn_w, r.top() + 8.0),
        egui::vec2(btn_w, 32.0),
    );
    let chip_rect = Rect::from_min_size(
        Pos2::new(btn_rect.left() - 6.0 - chip_w, r.top() + 10.0),
        egui::vec2(chip_w, 28.0),
    );
    let text_left = r.left() + 48.0;
    let text_w = (chip_rect.left() - text_left - 4.0).max(36.0);
    text_elided(p, Pos2::new(text_left, r.center().y), Align2::LEFT_CENTER, title, bold(12.5), TEXT, text_w);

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
    let rec_clicked = button(ui, p, nav, btn_id, btn_rect, enabled, BtnKind::Ghost, None, "重录");
    let mut vk_clicked = false;
    if let Some(vid) = vk_btn_id {
        let vk_rect = Rect::from_min_size(
            Pos2::new(r.right() - 8.0 - vk_w, r.top() + 8.0),
            egui::vec2(vk_w, 32.0),
        );
        vk_clicked = button(ui, p, nav, vid, vk_rect, enabled, BtnKind::Ghost, None, "键盘");
    }
    (rec_clicked, vk_clicked)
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
                format!("已释放 {} MB", f.released_ram_mb),
                Some(("已冻结", AMBER_BG, AMBER)),
            )
        } else if let Some(t) = &target {
            let tag = if limiter_active && limiter_pid == t.pid {
                Some(("锁帧中", ROG_RED_BG, RED))
            } else if muted {
                Some(("已静音", BLUE_BG, BLUE))
            } else {
                None
            };
            (t.display_title(), target_meta(t), tag)
        } else {
            ("未检测到游戏".to_string(), String::new(), None)
        };
        let text_left = card.left() + 70.0;
        let reserved = if state_tag.is_some() { 74.0 } else { 4.0 };
        let title_y = if sub.is_empty() { card.top() + 53.0 } else { card.top() + 36.0 };
        text_elided(&p, Pos2::new(text_left, title_y), Align2::LEFT_CENTER, &title, bold(14.0), TEXT, cw - 70.0 - reserved);
        if !sub.is_empty() {
            text_elided(&p, Pos2::new(text_left, card.top() + 63.0), Align2::LEFT_CENTER, &sub, prop(10.5), TEXT2, cw - 70.0 - 6.0);
        }
        if let Some((tag, bg, fg)) = state_tag {
            pill(&p, Pos2::new(card.right() - 12.0, title_y), Align2::RIGHT_CENTER, tag, bg, fg, 9.8);
        }

        // ---------- 快捷操作 2×2 磁贴 ----------
        let sec_y = card.bottom() + 18.0;
        p.text(Pos2::new(body.left() + 2.0, sec_y), Align2::LEFT_CENTER, "快捷操作", bold(12.0), TEXT2);

        let tiles_top = sec_y + 20.0;
        let bottom_need = 60.0;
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
        let freeze_sub: Option<String> = if hold_pending {
            Some("正在冻结，即将休眠…".to_string())
        } else if fridge_busy {
            Some(fridge_busy_text.clone())
        } else if is_frozen {
            Some("已冻结".to_string())
        } else if let Some(p) = hold_p {
            Some(format!("{:.1}s 后休眠", ((1.0 - p) * 3.0).max(0.0)))
        } else {
            None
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
            freeze_sub.as_deref(),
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
        let limit_sub: Option<String> = if limiter_busy {
            Some(limiter_busy_text.clone())
        } else if limiter_active {
            Some(format!("锁帧中 · {} FPS", fps))
        } else {
            None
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
            limit_sub.as_deref(),
            ROG_RED,
            limiter_active || limiter_busy,
        ) {
            self.pending_actions.push(ids::HOME_LIMIT);
        }

        // 3) 帧率设置（跳转锁帧页）
        let fps_sub = format!("{} FPS", fps);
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
        let mute_sub = if muted { Some("已静音") } else { None };
        if tile(
            ui,
            &p,
            &mut self.nav,
            ids::HOME_MUTE,
            r4,
            target.is_some() && !is_frozen && !fridge_busy,
            "speaker",
            "游戏静音",
            mute_sub,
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
            let mut meta = format!("已释放 {} MB", f.released_ram_mb);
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
                (t.display_title(), target_meta(t))
            } else {
                ("未检测到游戏".to_string(), String::new())
            };
            let btn = Rect::from_min_size(Pos2::new(card.right() - 12.0 - 96.0, card.top() + 31.0), egui::vec2(96.0, 42.0));
            let title_y = if sub.is_empty() { card.top() + 53.0 } else { card.top() + 36.0 };
            text_elided(&p, Pos2::new(card.left() + 70.0, title_y), Align2::LEFT_CENTER, &title, bold(13.5), TEXT, cw - 70.0 - 110.0);
            if !sub.is_empty() {
                text_elided(&p, Pos2::new(card.left() + 70.0, card.top() + 63.0), Align2::LEFT_CENTER, &sub, prop(10.2), TEXT2, cw - 70.0 - 110.0);
            }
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
        } else {
            let rf = Rect::from_min_size(Pos2::new(body.right() - 78.0, sec_y - 16.0), egui::vec2(78.0, 30.0));
            if button(ui, &p, &mut self.nav, ids::FRIDGE_REFRESH, rf, true, BtnKind::Ghost, None, "刷新") {
                self.pending_actions.push(ids::FRIDGE_REFRESH);
            }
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
                Pos2::new(list_rect.center().x, list_rect.center().y),
                Align2::CENTER_CENTER,
                "没有可冻结的窗口",
                bold(13.0),
                TEXT2,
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
                let meta = target_meta(e);
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 55.0, rr.top() + 47.0),
                    Align2::LEFT_CENTER,
                    &meta,
                    prop(10.0),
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
        let card_h = 232.0;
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
                p.text(Pos2::new(card.left() + 74.0, card.top() + 40.0), Align2::LEFT_CENTER, "结束任务？", bold(16.0), TEXT);

                let info = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 64.0), egui::vec2(cw - 36.0, 60.0));
                p.rect(info, Rounding::same(9.0), CARD2, Stroke::new(1.0_f32, BORDER));
                text_elided(
                    &p,
                    Pos2::new(info.left() + 12.0, info.top() + 21.0),
                    Align2::LEFT_CENTER,
                    &title,
                    bold(13.0),
                    TEXT,
                    info.width() - 24.0,
                );
                text_elided(
                    &p,
                    Pos2::new(info.left() + 12.0, info.top() + 42.0),
                    Align2::LEFT_CENTER,
                    &name,
                    prop(10.2),
                    TEXT2,
                    info.width() - 24.0,
                );

                if frozen {
                    text_elided(
                        &p,
                        Pos2::new(card.left() + 18.0, card.top() + 143.0),
                        Align2::LEFT_CENTER,
                        "已冻结，结束后无法恢复",
                        prop(10.0),
                        AMBER,
                        cw - 36.0,
                    );
                }

                let bw = (cw - 36.0 - 8.0) / 2.0;
                let btn_y = card.top() + 172.0;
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
        let active_pid = self.limiter.active_pid;
        let measured = self.limiter.measured_fps;
        let active_title = self.limiter.active_title.clone();
        let last_error = self.limiter.last_error.clone();
        let notice = self.limiter.notice.clone();
        let busy_text = self.limiter.busy_text.clone();
        let target = self.monitor.target().cloned();

        let body = area;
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

        // ---------- 主操作按钮 ----------
        let act_rect = Rect::from_min_size(Pos2::new(body.left(), fps_card.bottom() + 10.0), egui::vec2(cw, 50.0));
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
            ("锁帧中".to_string(), GREEN)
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
            if measured > 0.05 {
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
            format!("「{}」 · 目标 {} FPS", active_title, fps)
        } else if err_mode {
            last_error.clone()
        } else if notice_mode {
            notice.clone()
        } else {
            String::new()
        };
        if !caption.is_empty() {
            let cap_color = if err_mode { RED } else if warn_card { AMBER } else { TEXT2 };
            text_elided(
                &p,
                Pos2::new(st_card.left() + 16.0, st_card.top() + 116.0),
                Align2::LEFT_CENTER,
                &caption,
                prop(10.5),
                cap_color,
                st_card.width() - 32.0,
            );
        }
    }

    // ============================================================ CPU 智能调度

    pub fn page_cpu(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = area;
        let cw = body.width();
        let target = self.monitor.target().cloned();
        let has_target = target.is_some();
        let auto_on = self.settings.cpu_smart;
        let mode = self.cpu_tune.mode();
        let status = self.cpu_tune.status_text();
        let (sel_cores, sel_mhz) = self.cpu_tune.manual_values(target.as_ref());
        let mut show_mhz = self.cpu_freq_drag.unwrap_or(sel_mhz);
        let all_cores = self.cpu_tune.all_cores();
        let running = self.cpu_tune.is_tuning();
        let live = self.cpu_tune.live_view();
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(420));

        // ---------- 当前目标 / 状态卡片 ----------
        let card = Rect::from_min_size(body.min, egui::vec2(cw, 106.0));
        let accent = match mode {
            crate::cpu_tune::CpuMode::Tuning => AMBER,
            crate::cpu_tune::CpuMode::Unavailable => RED,
            crate::cpu_tune::CpuMode::Manual => PURPLE,
            _ => BLUE,
        };
        panel_card(&p, card, CARD2, if mode == crate::cpu_tune::CpuMode::Unavailable { alpha(RED, 150) } else { BORDER });
        let tile_rect = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 16.0), egui::vec2(46.0, 46.0));
        p.rect_filled(tile_rect, Rounding::same(11.0), alpha(accent, 30));
        draw_icon(&p, "cpu", tile_rect.center(), 11.5, accent, 2.0);

        let title = target
            .as_ref()
            .map(|t| t.display_title())
            .unwrap_or_else(|| "未检测到游戏".to_string());
        let sub = if has_target { status.clone() } else { String::new() };
        let tag: Option<(&str, Color32, Color32, Color32)> = match mode {
            crate::cpu_tune::CpuMode::Tuning | crate::cpu_tune::CpuMode::WaitFrames => {
                Some(("计算中", AMBER_BG, AMBER, AMBER))
            }
            crate::cpu_tune::CpuMode::Auto => Some(("自动", BLUE_BG, BLUE, BLUE)),
            crate::cpu_tune::CpuMode::Manual => Some(("手动", PURPLE_BG, PURPLE, PURPLE)),
            crate::cpu_tune::CpuMode::Unavailable => Some(("不可用", RED_BG, RED, RED)),
            crate::cpu_tune::CpuMode::Off => Some(("已关闭", CARD3, TEXT2, TEXT2)),
            crate::cpu_tune::CpuMode::Idle => None,
        };
        let text_left = card.left() + 70.0;
        let reserved = if tag.is_some() { 80.0 } else { 4.0 };
        let title_y = if sub.is_empty() { card.top() + 53.0 } else { card.top() + 36.0 };
        text_elided(&p, Pos2::new(text_left, title_y), Align2::LEFT_CENTER, &title, bold(14.0), TEXT, cw - 70.0 - reserved);
        if !sub.is_empty() {
            text_elided(
                &p,
                Pos2::new(text_left, card.top() + 63.0),
                Align2::LEFT_CENTER,
                &sub,
                prop(10.5),
                if mode == crate::cpu_tune::CpuMode::Unavailable { RED } else { TEXT2 },
                cw - 70.0 - 6.0,
            );
        }
        if let Some((tag_txt, bg, fg, _)) = tag {
            pill(&p, Pos2::new(card.right() - 12.0, title_y), Align2::RIGHT_CENTER, tag_txt, bg, fg, 9.8);
        }

        // ---------- 自动优化开关 ----------
        let auto_card = Rect::from_min_size(Pos2::new(body.left(), card.bottom() + 10.0), egui::vec2(cw, 58.0));
        panel_card(&p, auto_card, CARD2, BORDER);
        let ai = Rect::from_min_size(Pos2::new(auto_card.left() + 10.0, auto_card.top() + 10.0), egui::vec2(34.0, 34.0));
        p.rect_filled(ai, Rounding::same(9.0), BLUE_BG);
        draw_icon(&p, "bolt", ai.center(), 7.6, BLUE, 1.8);
        p.text(
            Pos2::new(auto_card.left() + 54.0, auto_card.center().y),
            Align2::LEFT_CENTER,
            "自动优化",
            bold(13.0),
            TEXT,
        );
        let sw = Rect::from_min_size(Pos2::new(auto_card.right() - 10.0 - 56.0, auto_card.top() + 10.0), egui::vec2(56.0, 38.0));
        if toggle(ui, &p, &mut self.nav, ids::CPU_AUTO_TOGGLE, sw, auto_on, true) {
            self.pending_actions.push(ids::CPU_AUTO_TOGGLE);
        }

        // ---------- 手动：核心数量（8–1 核，不参与自动计算） ----------
        let mut y = auto_card.bottom() + 12.0;
        p.text(Pos2::new(body.left() + 2.0, y), Align2::LEFT_CENTER, "核心", bold(12.0), TEXT2);
        y += 16.0;
        let max_core = all_cores.min(MAX_CORE_SELECT).max(1);
        let core_opts: Vec<u8> = (1..=max_core).rev().collect();
        let cgap = 4.0;
        let ccw = (cw - cgap * (core_opts.len() as f32 - 1.0)) / core_opts.len() as f32;
        for (i, c) in core_opts.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(body.left() + i as f32 * (ccw + cgap), y),
                egui::vec2(ccw, 44.0),
            );
            let cid = ids::cpu_core(*c);
            if choice_tile(
                ui,
                &p,
                &mut self.nav,
                cid,
                r,
                &format!("{}", c),
                sel_cores == *c,
                has_target,
                PURPLE,
            ) {
                self.pending_actions.push(cid);
            }
        }
        y += 44.0 + 12.0;

        // ---------- 手动：最高频率（1000–5100 MHz，100 MHz 步进） ----------
        let head_h = 30.0;
        let unlim_w = 68.0;
        let unlim_rect = Rect::from_min_size(Pos2::new(body.right() - unlim_w, y), egui::vec2(unlim_w, head_h));
        p.text(
            Pos2::new(body.left() + 2.0, y + head_h / 2.0),
            Align2::LEFT_CENTER,
            "最高频率",
            bold(12.0),
            TEXT2,
        );
        let unlim_sel = sel_mhz == 0 && self.cpu_freq_drag.is_none();
        if choice_tile(
            ui,
            &p,
            &mut self.nav,
            ids::CPU_FREQ_UNLIMITED,
            unlim_rect,
            "不限",
            unlim_sel,
            has_target,
            BLUE,
        ) {
            self.pending_actions.push(ids::CPU_FREQ_UNLIMITED);
        }
        let freq_hdr_y = y + head_h / 2.0;
        let value_right_x = unlim_rect.left() - 8.0;
        y += head_h + 4.0;

        // 频率滑块：触摸/鼠标拖动，松手应用一次
        let step_w = 44.0;
        let minus_rect = Rect::from_min_size(Pos2::new(body.left(), y), egui::vec2(step_w, 44.0));
        let plus_rect = Rect::from_min_size(Pos2::new(body.right() - step_w, y), egui::vec2(step_w, 44.0));
        let can_minus = has_target && sel_mhz != FREQ_MIN_MHZ;
        let can_plus = has_target && sel_mhz != 0 && sel_mhz < FREQ_MAX_MHZ;
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::CPU_FREQ_MINUS,
            minus_rect,
            can_minus,
            BtnKind::Soft,
            Some("minus"),
            "",
        ) {
            self.pending_actions.push(ids::CPU_FREQ_MINUS);
        }
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::CPU_FREQ_PLUS,
            plus_rect,
            can_plus,
            BtnKind::Soft,
            Some("plus"),
            "",
        ) {
            self.pending_actions.push(ids::CPU_FREQ_PLUS);
        }
        let track_zone = Rect::from_min_max(
            Pos2::new(minus_rect.right() + 6.0, y),
            Pos2::new(plus_rect.left() - 6.0, y + 44.0),
        );
        let slider_resp = ui.interact(
            track_zone,
            Id::new(ids::CPU_FREQ_SLIDER),
            if has_target { Sense::click_and_drag() } else { Sense::hover() },
        );
        if has_target && (slider_resp.dragged() || slider_resp.clicked()) {
            if let Some(pos) = slider_resp.interact_pointer_pos() {
                let bar_w = (track_zone.width() - 12.0).max(1.0);
                let frac = ((pos.x - (track_zone.left() + 6.0)) / bar_w).clamp(0.0, 1.0);
                let steps = ((FREQ_MAX_MHZ - FREQ_MIN_MHZ) / FREQ_STEP_MHZ) as f32;
                let idx = (frac * steps).round() as u32;
                let mhz = FREQ_MIN_MHZ + idx * FREQ_STEP_MHZ;
                if slider_resp.dragged() {
                    if self.cpu_freq_drag != Some(mhz) {
                        self.cpu_freq_drag = Some(mhz);
                        ui.ctx().request_repaint();
                    }
                    show_mhz = mhz;
                } else if slider_resp.clicked() {
                    show_mhz = mhz;
                    self.pending_actions.push(ids::cpu_freq(mhz));
                }
            }
        }
        if slider_resp.drag_stopped() {
            if let Some(mhz) = self.cpu_freq_drag.take() {
                self.pending_actions.push(ids::cpu_freq(mhz));
            }
        }
        let knob_mhz = if slider_resp.dragged() || slider_resp.drag_stopped() {
            show_mhz.max(FREQ_MIN_MHZ).min(FREQ_MAX_MHZ)
        } else if sel_mhz == 0 {
            FREQ_MAX_MHZ
        } else {
            sel_mhz.clamp(FREQ_MIN_MHZ, FREQ_MAX_MHZ)
        };
        let frac = (knob_mhz.saturating_sub(FREQ_MIN_MHZ)) as f32
            / (FREQ_MAX_MHZ - FREQ_MIN_MHZ).max(1) as f32;
        let bx0 = track_zone.left() + 6.0;
        let bx1 = track_zone.right() - 6.0;
        let knob_x = bx0 + frac * (bx1 - bx0);
        let cy = track_zone.center().y;
        let bar = Rect::from_min_max(Pos2::new(bx0, cy - 3.5), Pos2::new(bx1, cy + 3.5));
        p.rect_filled(bar, Rounding::same(3.5), CARD3);
        let fill_rect = Rect::from_min_max(
            Pos2::new(bx0, cy - 3.5),
            Pos2::new(knob_x.max(bx0 + 7.0), cy + 3.5),
        );
        p.rect_filled(
            fill_rect,
            Rounding::same(3.5),
            if has_target { BLUE } else { alpha(BLUE, 80) },
        );
        let knob_active = has_target && (slider_resp.hovered() || slider_resp.dragged());
        let knob_pos = Pos2::new(knob_x, cy);
        let knob_r = if knob_active { 9.0 } else { 8.0 };
        p.circle_filled(
            knob_pos,
            knob_r,
            if !has_target {
                alpha(TEXT3, 160)
            } else if knob_active {
                Color32::WHITE
            } else {
                mix(TEXT, Color32::WHITE, 0.35)
            },
        );
        p.circle_stroke(
            knob_pos,
            knob_r,
            Stroke::new(2.0_f32, if has_target { BLUE } else { alpha(BLUE, 90) }),
        );
        // 当前频率数值（拖动时实时预览）
        let freq_txt = if show_mhz == 0 {
            "不限".to_string()
        } else {
            format!("{:.1} GHz", show_mhz as f64 / 1000.0)
        };
        text_elided(
            &p,
            Pos2::new(value_right_x, freq_hdr_y),
            Align2::RIGHT_CENTER,
            &freq_txt,
            bold(13.0),
            if has_target { TEXT } else { TEXT3 },
            (unlim_rect.left() - body.left() - 80.0).max(70.0),
        );
        y += 44.0 + 8.0;

        // 快捷档位（可再精细微调）
        let presets: [u32; 5] = [4800, 3600, 2400, 1500, 1000];
        let pgap = 6.0;
        let pw = (cw - pgap * (presets.len() as f32 - 1.0)) / presets.len() as f32;
        for (i, mhz) in presets.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(body.left() + i as f32 * (pw + pgap), y),
                egui::vec2(pw, 34.0),
            );
            let fid = ids::cpu_freq(*mhz);
            let label = format!("{:.1}", *mhz as f64 / 1000.0);
            if choice_tile(
                ui,
                &p,
                &mut self.nav,
                fid,
                r,
                &label,
                sel_mhz == *mhz && self.cpu_freq_drag.is_none(),
                has_target,
                BLUE,
            ) {
                self.pending_actions.push(fid);
            }
        }
        y += 34.0 + 12.0;

        // ---------- 重新优化 ----------
        let retune_rect = Rect::from_min_size(Pos2::new(body.left(), y), egui::vec2(cw, 46.0));
        let retune_enabled = has_target && auto_on && !running;
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::CPU_RETUNE,
            retune_rect,
            retune_enabled,
            if retune_enabled { BtnKind::Primary } else { BtnKind::Soft },
            Some(if running { "clock" } else { "refresh" }),
            if running { "计算中…" } else { "重新优化" },
        ) {
            self.pending_actions.push(ids::CPU_RETUNE);
        }

        // ---------- 实时生效卡片（读取系统当前实际参数） ----------
        let st_top = retune_rect.bottom() + 10.0;
        let st_card = Rect::from_min_size(Pos2::new(body.left(), st_top), egui::vec2(cw, (body.bottom() - st_top).max(116.0)));
        panel_card(
            &p,
            st_card,
            if mode == crate::cpu_tune::CpuMode::Unavailable { mix(CARD2, RED_BG, 0.55) } else { CARD2 },
            if mode == crate::cpu_tune::CpuMode::Unavailable { alpha(RED, 140) } else { BORDER },
        );
        let st_color = match mode {
            crate::cpu_tune::CpuMode::Auto => GREEN,
            crate::cpu_tune::CpuMode::Manual => PURPLE,
            crate::cpu_tune::CpuMode::Tuning | crate::cpu_tune::CpuMode::WaitFrames => AMBER,
            crate::cpu_tune::CpuMode::Unavailable => RED,
            _ => TEXT3,
        };
        let top_y = st_card.top() + 18.0;
        p.circle_filled(Pos2::new(st_card.left() + 18.0, top_y), 4.5, st_color);
        text_elided(
            &p,
            Pos2::new(st_card.left() + 31.0, top_y),
            Align2::LEFT_CENTER,
            &status,
            bold(12.0),
            if mode == crate::cpu_tune::CpuMode::Unavailable { RED } else { TEXT },
            st_card.width() - 140.0,
        );
        // 右侧实时状态标签：优先提示核心未生效，其次限频是否生效
        let core_bad = has_target
            && sel_cores < all_cores
            && live.cores > 0
            && live.cores != sel_cores;
        let (tag_txt, tag_bg, tag_fg): (&str, Color32, Color32) = if !has_target {
            ("待机", CARD3, TEXT2)
        } else if core_bad {
            ("核心未生效", RED_BG, RED)
        } else if live.target_mhz == 0 {
            ("不限频", CARD3, TEXT2)
        } else if live.limit_ok {
            ("限频生效", GREEN_BG, GREEN)
        } else {
            ("限频未生效", RED_BG, RED)
        };
        pill(
            &p,
            Pos2::new(st_card.right() - 14.0, top_y),
            Align2::RIGHT_CENTER,
            tag_txt,
            tag_bg,
            tag_fg,
            9.2,
        );

        let big_y = st_card.top() + 54.0;
        let lab_y = big_y + 24.0;
        let col_l = st_card.left() + 16.0;
        let col_m = st_card.center().x;
        let col_r = st_card.right() - 16.0;
        let ghz = |mhz: u32| -> String {
            if mhz == 0 { "--".to_string() } else { format!("{:.2} GHz", mhz as f64 / 1000.0) }
        };
        // 生效核心
        let cores_txt = if has_target && live.cores > 0 {
            format!("{} 核", live.cores)
        } else {
            "--".to_string()
        };
        p.text(Pos2::new(col_l, big_y), Align2::LEFT_CENTER, &cores_txt, bold(20.0), if has_target { TEXT } else { TEXT3 });
        p.text(Pos2::new(col_l, lab_y), Align2::LEFT_CENTER, "生效核心", prop(9.8), TEXT3);
        // 实时最高频率
        let cur_txt = if live.current_max_mhz > 0 { ghz(live.current_max_mhz) } else { "--".to_string() };
        let cur_color = if has_target && live.target_mhz > 0 && !live.limit_ok { RED } else if has_target { TEXT } else { TEXT3 };
        p.text(Pos2::new(col_m, big_y), Align2::CENTER_CENTER, &cur_txt, bold(20.0), cur_color);
        p.text(Pos2::new(col_m, lab_y), Align2::CENTER_CENTER, "实时最高", prop(9.8), TEXT3);
        // Windows 当前生效的频率上限
        let lim_txt = if live.limit_mhz > 0 { ghz(live.limit_mhz) } else { "--".to_string() };
        p.text(Pos2::new(col_r, big_y), Align2::RIGHT_CENTER, &lim_txt, bold(20.0), if has_target { TEXT } else { TEXT3 });
        p.text(Pos2::new(col_r, lab_y), Align2::RIGHT_CENTER, "当前上限", prop(9.8), TEXT3);

        // 底部一行：实际 CPU 列表 + 目标/未生效原因
        let foot_y = st_card.bottom() - 16.0;
        let cpu_txt = if has_target && !live.cpu_list.is_empty() {
            live.cpu_list.clone()
        } else {
            "--".to_string()
        };
        text_elided(
            &p,
            Pos2::new(col_l, foot_y),
            Align2::LEFT_CENTER,
            &cpu_txt,
            prop(10.0),
            TEXT2,
            st_card.width() * 0.5 - 20.0,
        );
        let foot_right = if !has_target {
            String::new()
        } else if live.target_mhz == 0 {
            "目标 不限".to_string()
        } else if !live.limit_ok {
            let why = if !live.overlay_ok {
                "电源模式覆盖"
            } else if !live.plan_ok {
                "方案被切走"
            } else {
                "系统未接受"
            };
            format!("目标 {:.1} GHz · {}", live.target_mhz as f64 / 1000.0, why)
        } else {
            format!("目标 {:.1} GHz", live.target_mhz as f64 / 1000.0)
        };
        if !foot_right.is_empty() {
            text_elided(
                &p,
                Pos2::new(col_r, foot_y),
                Align2::RIGHT_CENTER,
                &foot_right,
                prop(10.0),
                if !live.limit_ok && live.target_mhz > 0 { RED } else { TEXT2 },
                st_card.width() * 0.58,
            );
        }
    }

    // ============================================================ 设置

    pub fn page_settings(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        // 不画顶部标题行：直接就是主体内容
        let body = area;
        let cw = body.width();
        let ctx = ui.ctx().clone();
        let rec_ok = self.recording.is_none();

        // ---------- 呼出面板：键盘 + 手柄两套独立快捷键（手柄只保留一套） ----------
        let open_card = Rect::from_min_size(body.min, egui::vec2(cw, 120.0));
        panel_card(&p, open_card, CARD2, BORDER);
        let r1 = Rect::from_min_size(Pos2::new(open_card.left() + 8.0, open_card.top() + 6.0), egui::vec2(cw - 16.0, 50.0));
        let r2 = Rect::from_min_size(Pos2::new(open_card.left() + 8.0, open_card.top() + 58.0), egui::vec2(cw - 16.0, 50.0));
        let (rec1, vk1) = hotkey_row(
            ui,
            &p,
            &mut self.nav,
            r1,
            "window",
            BLUE,
            BLUE_BG,
            "呼出面板 · 键盘",
            &self.settings.panel_hotkey_text(),
            ids::SET_HOTKEY_PANEL_KEY,
            rec_ok,
            Some(ids::SET_HOTKEY_PANEL_VK),
        );
        if rec1 {
            self.pending_actions.push(ids::SET_HOTKEY_PANEL_KEY);
        }
        if vk1 {
            self.open_vk_modal(RecordTarget::PanelKey, &ctx);
        }
        let (rec2, _) = hotkey_row(
            ui,
            &p,
            &mut self.nav,
            r2,
            "gamepad",
            ROG_RED,
            ROG_RED_BG,
            "呼出面板 · 手柄",
            &self.settings.panel_pad_text(),
            ids::SET_HOTKEY_PANEL_PAD,
            rec_ok,
            None,
        );
        if rec2 {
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
        p.text(Pos2::new(g3.left() + 48.0, g3.center().y), Align2::LEFT_CENTER, "动画效果", bold(12.5), TEXT);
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
        p.text(Pos2::new(g4.left() + 48.0, g4.center().y), Align2::LEFT_CENTER, "自动恢复锁帧", bold(12.5), TEXT);
        let sw4 = Rect::from_min_size(Pos2::new(g4.right() - 8.0 - 54.0, g4.top() + 6.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::LIMIT_REMEMBER, sw4, self.settings.limit_remember, true) {
            self.pending_actions.push(ids::LIMIT_REMEMBER);
        }

        // ---------- 底部按钮 ----------
        let btn_y = body.bottom() - 42.0;

        let bw = (cw - 8.0) / 2.0;
        let open_b = Rect::from_min_size(Pos2::new(body.left(), btn_y), egui::vec2(bw, 42.0));
        let exit_b = Rect::from_min_size(Pos2::new(open_b.right() + 8.0, btn_y), egui::vec2(bw, 42.0));
        if button(ui, &p, &mut self.nav, ids::SET_OPEN_DATA, open_b, true, BtnKind::Ghost, Some("folder"), "打开数据目录") {
            self.pending_actions.push(ids::SET_OPEN_DATA);
        }
        if button(ui, &p, &mut self.nav, ids::SET_EXIT, exit_b, true, BtnKind::Ghost, Some("exit"), "退出工具箱") {
            self.pending_actions.push(ids::SET_EXIT);
        }
        if self.vk_modal.is_some() {
            self.draw_vk_modal(ui, &ctx, area);
        }
    }
}
