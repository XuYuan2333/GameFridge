//! ROG Command Center 风格右侧窄面板页面：控制台 / 游戏冰箱 / 帧率锁定 / 进程 / 磁贴 / 设置。
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::monitor::Monitor;
use crate::store::{fps_presets_for_refresh, HOLD_SECS_MAX, HOLD_SECS_MIN, MAX_FPS, MIN_FPS, SLEEP_WAIT_MAX, SLEEP_WAIT_MIN};
use crate::updater::UpdateState;

fn fmt_mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

/// 内存监控环：进度弧 + 中央百分比 + 下方 已用/总量 GB（居中于 center，紧凑版半径 r）。
fn draw_memory_ring(p: &egui::Painter, center: Pos2, r: f32, used: u64, total: u64) {
    let has = total > 0;
    let frac = if has {
        (used as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pct = (frac * 100.0).round() as u32;
    let accent = if pct >= 90 {
        RED
    } else if pct >= 70 {
        AMBER
    } else {
        ACCENT
    };
    let w = 5.0_f32;

    // 内圈略暗底盘 + 轨道
    p.circle_filled(center, r - w * 0.5, alpha(mix(CARD2, BG, 0.35), 200));
    p.circle_stroke(center, r, Stroke::new(w, alpha(BORDER_LIGHT, 150)));

    if has && frac > 0.002 {
        if frac >= 0.995 {
            p.circle_stroke(center, r, Stroke::new(w, accent));
        } else {
            let start = -std::f32::consts::FRAC_PI_2;
            let sweep = frac * std::f32::consts::TAU;
            let steps = ((64.0 * frac).ceil() as usize).max(6);
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let a = start + sweep * (i as f32 / steps as f32);
                pts.push(center + egui::vec2(a.cos(), a.sin()) * r);
            }
            p.add(egui::Shape::line(pts, Stroke::new(w, accent)));
            let cap = w * 0.5;
            p.circle_filled(center + egui::vec2(start.cos(), start.sin()) * r, cap, accent);
            let end = start + sweep;
            p.circle_filled(center + egui::vec2(end.cos(), end.sin()) * r, cap, accent);
        }
    }

    let pct_text = if has { format!("{}%", pct) } else { "--".to_string() };
    p.text(
        Pos2::new(center.x, center.y - 6.5),
        Align2::CENTER_CENTER,
        pct_text,
        bold(13.6),
        TEXT,
    );
    let gb_text = if has {
        let to_gb = |b: u64| b as f64 / 1024.0 / 1024.0 / 1024.0;
        let used_gb = to_gb(used);
        let used_s = if used_gb < 9.95 {
            format!("{:.1}", used_gb)
        } else {
            format!("{:.0}", used_gb)
        };
        format!("{}/{}G", used_s, format!("{:.0}", to_gb(total)))
    } else {
        "内存".to_string()
    };
    p.text(
        Pos2::new(center.x, center.y + 11.5),
        Align2::CENTER_CENTER,
        &gb_text,
        prop(8.2),
        TEXT2,
    );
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
    let radius = theme::RADIUS_CARD;
    // 动态背景主题下卡片略微半透明（约 89% 不透明），背景画面从卡片后透出一点层次，文字仍清晰
    let fill = if theme::video_bg_active() { alpha(fill, 228) } else { fill };
    p.rect(r, Rounding::same(radius), fill, Stroke::new(1.0_f32, stroke));
    // 顶部 1px 内高光 + 底部 1px 内阴影：纯线条，给深色卡片一点玻璃质感（几乎零开销）
    p.line_segment(
        [
            Pos2::new(r.left() + radius, r.top() + 0.8),
            Pos2::new(r.right() - radius, r.top() + 0.8),
        ],
        Stroke::new(1.0_f32, alpha(Color32::WHITE, 11)),
    );
    p.line_segment(
        [
            Pos2::new(r.left() + radius, r.bottom() - 0.8),
            Pos2::new(r.right() - radius, r.bottom() - 0.8),
        ],
        Stroke::new(1.0_f32, alpha(Color32::from_rgb(0, 0, 0), 70)),
    );
}

/// 区块标题：左侧极光青短竖条 + 标题 + 右侧细线延伸。
pub(super) fn section_title(p: &egui::Painter, left: f32, right: f32, y: f32, title: &str) {
    let bar = Rect::from_min_size(Pos2::new(left, y - 6.0), egui::vec2(3.0, 12.0));
    p.rect_filled(bar, Rounding::same(1.5), ACCENT);
    p.text(
        Pos2::new(left + 9.0, y),
        Align2::LEFT_CENTER,
        title,
        bold(11.6),
        TEXT,
    );
    let tw = p.layout_no_wrap(title.to_string(), bold(11.6), TEXT).size().x;
    let x0 = left + 9.0 + tw + 10.0;
    if right > x0 + 8.0 {
        p.line_segment(
            [Pos2::new(x0, y), Pos2::new(right, y)],
            Stroke::new(1.0_f32, alpha(BORDER, 150)),
        );
    }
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
    let base = mix(CARD2, CARD3, 0.55);
    let fill = mix(mix(base, CARD_HOVER, hover_t), ACCENT, 0.20 * sel_t);
    let border = alpha(
        mix(
            mix(BORDER, FOCUS_BORDER, if focused { 1.0 } else { hover_t * 0.7 }),
            ACCENT,
            sel_t,
        ),
        235,
    );
    p.rect(rect, Rounding::same(11.0), fill, Stroke::new(1.0_f32, border));
    p.text(
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(12.2) } else { prop(12.2) },
        mix(TEXT2, TEXT, sel_t),
    );
    focus_ring(ui, p, id, rect, 11.0, focused);
    clicked
}

/// 选择芯片（进程页核心档位等复用）：支持禁用态与强调色。
pub(super) fn choice_tile(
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
    let base = if enabled { mix(CARD2, CARD3, 0.55) } else { CARD };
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
    p.rect(rect, Rounding::same(11.0), fill, Stroke::new(1.0_f32, border));
    text_elided(
        p,
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(12.2) } else { prop(12.2) },
        if !enabled {
            alpha(TEXT3, 140)
        } else {
            mix(TEXT2, Color32::WHITE, sel_t)
        },
        rect.width() - 6.0,
    );
    focus_ring(ui, p, id, rect, 11.0, focused && enabled);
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
            mix(ACCENT, Color32::WHITE, 0.14 * hover),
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

        // ---------- 顶部 Hero 卡：当前目标信息 + 内存监控环（一体式） ----------
        let top_h = 118.0;
        let hero = Rect::from_min_size(body.min, egui::vec2(cw, top_h));
        let is_frozen = frozen.is_some();
        let accent = if is_frozen { AMBER } else { ACCENT };
        if is_frozen {
            panel_card(&p, hero, mix(CARD2, AMBER_BG, 0.38), alpha(AMBER, 150));
        } else {
            panel_card(&p, hero, mix(CARD2, ACCENT_BG, 0.26), alpha(ACCENT, 78));
        }
        // 卡片左侧强调光条
        let bar = Rect::from_min_size(Pos2::new(hero.left() + 1.5, hero.top() + 18.0), egui::vec2(3.0, top_h - 36.0));
        p.rect_filled(bar, Rounding::same(1.5), alpha(accent, 210));

        let tile_rect = Rect::from_min_size(Pos2::new(hero.left() + 14.0, hero.top() + 14.0), egui::vec2(40.0, 40.0));
        p.rect_filled(tile_rect, Rounding::same(12.0), alpha(accent, 32));
        draw_icon(
            &p,
            if is_frozen { "snow" } else { "gamepad" },
            tile_rect.center(),
            10.2,
            accent,
            1.9,
        );

        let (title, sub, state_tag): (String, String, Option<(&str, Color32, Color32)>) = if let Some(f) = &frozen {
            (
                format!("「{}」", f.title()),
                format!("已释放 {} MB", f.released_ram_mb),
                Some(("已冻结", AMBER_BG, AMBER)),
            )
        } else if let Some(t) = &target {
            let tag = if limiter_active && limiter_pid == t.pid {
                Some(("锁帧中", RED_BG, RED))
            } else if muted {
                Some(("已静音", BLUE_BG, BLUE))
            } else {
                None
            };
            (t.display_title(), target_meta(t), tag)
        } else {
            ("未检测到游戏".to_string(), String::new(), None)
        };

        // 右侧内存环（与目标信息合在一张卡里，形成仪表盘式主视觉）
        let ring_r = 30.0_f32;
        let ring_cx = hero.right() - 16.0 - ring_r - 4.0;
        let text_left = tile_rect.right() + 12.0;
        let text_w = (ring_cx - ring_r - 14.0 - text_left).max(60.0);
        let has_sub = !sub.is_empty();
        let title_y = match (has_sub, state_tag.is_some()) {
            (true, true) => hero.top() + 40.0,
            (true, false) => hero.top() + 46.0,
            (false, true) => hero.top() + 50.0,
            (false, false) => hero.center().y,
        };
        text_elided(&p, Pos2::new(text_left, title_y), Align2::LEFT_CENTER, &title, bold(15.0), TEXT, text_w);
        if has_sub {
            text_elided(&p, Pos2::new(text_left, hero.top() + 65.0), Align2::LEFT_CENTER, &sub, prop(9.7), TEXT2, text_w);
        }
        if let Some((tag, bg, fg)) = state_tag {
            let pill_y = if has_sub { hero.top() + 92.0 } else { hero.top() + 76.0 };
            pill(&p, Pos2::new(text_left, pill_y), Align2::LEFT_CENTER, tag, bg, fg, 9.4);
        }
        draw_memory_ring(&p, Pos2::new(ring_cx, hero.center().y), ring_r, self.mem_used, self.mem_total);

        // ---------- 快捷操作 2×2 卡片 ----------
        let sec_y = hero.bottom() + 19.0;
        section_title(&p, body.left() + 1.0, body.right(), sec_y, "快捷操作");

        let tiles_top = sec_y + 17.0;
        let btn_y = body.bottom() - 42.0;
        let th = (((btn_y - 12.0 - tiles_top) - 10.0) / 2.0).clamp(96.0, 188.0);
        let tw = (cw - 10.0) / 2.0;

        let r1 = Rect::from_min_size(Pos2::new(body.left(), tiles_top), egui::vec2(tw, th));
        let r2 = Rect::from_min_size(Pos2::new(r1.right() + 10.0, tiles_top), egui::vec2(tw, th));
        let r3 = Rect::from_min_size(Pos2::new(body.left(), r1.bottom() + 10.0), egui::vec2(tw, th));
        let r4 = Rect::from_min_size(Pos2::new(r3.right() + 10.0, r1.bottom() + 10.0), egui::vec2(tw, th));

        // 1) 游戏冰箱（点按 = 冻结/解冻；长按 = 冻结完成后自动休眠）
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
            let hold_secs = self.settings.hold_secs() as f32;
            Some(format!("{:.1}s 后休眠", ((1.0 - p) * hold_secs).max(0.0)))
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
            ACCENT,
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
            ACCENT2,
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
        let row_y = (r3.bottom() + 12.0).min(body.bottom() - 42.0);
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
        let sec_line_right = body.right() - if manual { 112.0 } else { 84.0 };
        section_title(&p, body.left() + 1.0, sec_line_right, sec_y, "选择目标");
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

        let track = Rect::from_min_max(
            Pos2::new(list_rect.right() - 9.0, list_rect.top() + 8.0),
            Pos2::new(list_rect.right(), list_rect.bottom() - 8.0),
        );
        // 焦点行仅在焦点变化时滚入可见区域（手动拖动后不抢回）
        if self.list_scroll.focus_changed(SCROLL_FRIDGE, self.nav.current()) {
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
        }
        let scroll_enabled =
            self.fridge_close_confirm.is_none() && !self.sleep_active && self.recording.is_none();
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_FRIDGE,
            view,
            track,
            &mut self.scroll_fridge,
            view_h,
            total_h,
            scroll_enabled,
        );
        self.scroll_fridge = self.scroll_fridge.clamp(0.0, max_scroll);
        let blocked = self.list_scroll.click_blocked(SCROLL_FRIDGE);
        let pointer_pos = ui.ctx().pointer_hover_pos();
        // 交互裁切到列表视口，避免半截滚出视口的行抢到上方控件的点击
        let prev_clip = ui.clip_rect();
        ui.set_clip_rect(prev_clip.intersect(view));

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
                if resp.clicked()
                    && !blocked
                    && pointer_pos.map(|pos| view.contains(pos)).unwrap_or(false)
                {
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
        }
        ui.set_clip_rect(prev_clip);
        scroll_draw(
            &p,
            &self.list_scroll,
            SCROLL_FRIDGE,
            track,
            self.scroll_fridge,
            view_h,
            total_h,
        );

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

        // ---------- 目标帧率卡片（预设随当前屏幕刷新率动态生成：30 起，30–120 每 5 FPS，120 以上每 10 FPS，最高到刷新率） ----------
        let refresh = self.display_hz.max(30);
        let max_fps = (refresh as i32).min(MAX_FPS);
        let presets = fps_presets_for_refresh(refresh);
        let cols = if presets.len() <= 7 {
            presets.len().max(1)
        } else if presets.len() <= 24 {
            7
        } else {
            8
        };
        let rows = (presets.len() + cols - 1) / cols;
        let tile_h = 36.0;
        let row_gap = 6.0;
        let col_gap = if cols >= 8 { 4.0 } else { 6.0 };
        let preset_y = 106.0;
        let presets_h = rows as f32 * tile_h + rows.saturating_sub(1) as f32 * row_gap;
        let fps_card_h = preset_y + presets_h + 12.0;

        let fps_card = Rect::from_min_size(body.min, egui::vec2(cw, fps_card_h));
        panel_card(
            &p,
            fps_card,
            CARD2,
            if active { alpha(ACCENT, 160) } else { BORDER },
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
        if button(ui, &p, &mut self.nav, ids::LIMIT_PLUS, plus, fps < max_fps, BtnKind::Soft, Some("plus"), "") {
            self.pending_actions.push(ids::LIMIT_PLUS);
        }

        let inner_w = cw - 32.0;
        let pw = (inner_w - col_gap * (cols as f32 - 1.0)) / cols as f32;
        for (i, pfps) in presets.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let pr = Rect::from_min_size(
                Pos2::new(
                    fps_card.left() + 16.0 + c as f32 * (pw + col_gap),
                    fps_card.top() + preset_y + r as f32 * (tile_h + row_gap),
                ),
                egui::vec2(pw, tile_h),
            );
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
        } else if let Some(t) = &target {
            match self.limiter.profile_fps_for(&t.exe_path) {
                Some(last) => format!("当前目标「{}」 · 上次 {} FPS", t.display_title(), last),
                None => format!("当前目标「{}」", t.display_title()),
            }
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

    // ============================================================ 设置

    pub fn page_settings(&mut self, ui: &mut Ui, area: Rect) {
        let outer = area;
        let ctx = ui.ctx().clone();
        let rec_ok = self.recording.is_none();
        let cw = outer.width();
        // 设置页整页可滚动（底部「打开数据目录 / 退出工具箱」固定）；适配 720p 等较矮屏幕
        let viewport = Rect::from_min_max(
            outer.min,
            Pos2::new(outer.right(), outer.bottom() - 50.0),
        );
        let view_h = viewport.height();
        // 显示器选择：直接列出每块屏幕的示意图卡片，点击选中（不再单行循环切换）
        const CARD_GAP: f32 = 6.0;
        const THEME_H: f32 = 116.0;
        const OPEN_TOP: f32 = THEME_H + CARD_GAP;
        const OPEN_H: f32 = 120.0;
        const BEH_TOP: f32 = OPEN_TOP + OPEN_H + CARD_GAP;
        const BEH_H: f32 = 150.0;
        const DISP_TOP: f32 = BEH_TOP + BEH_H + CARD_GAP;
        const DISP_HEADER: f32 = 40.0;
        const DISP_CARD_GAP: f32 = 8.0;
        const DISP_PAD: f32 = 8.0;
        let displays = native::list_displays();
        let stored_disp = self.settings.panel_display.trim().to_string();
        let selected_disp = displays
            .iter()
            .position(|d| {
                if stored_disp.is_empty() {
                    d.primary
                } else {
                    d.device.eq_ignore_ascii_case(&stored_disp)
                }
            })
            .or_else(|| displays.iter().position(|d| d.primary))
            .unwrap_or(0);
        let disp_n = displays.len().max(1);
        // 只有一块屏（掌机最常见）：压成单行 48px，不再画一个大示意图卡片白占半屏
        let disp_single = disp_n <= 1;
        let disp_cols = if disp_single { 1 } else { 2 };
        let disp_card_h: f32 = if disp_single { 48.0 } else { 92.0 };
        let disp_rows = (disp_n + disp_cols - 1) / disp_cols;
        let disp_grid_h = disp_rows as f32 * disp_card_h
            + (disp_rows as f32 - 1.0).max(0.0) * DISP_CARD_GAP;
        let disp_h = DISP_HEADER + disp_grid_h + DISP_PAD;
        let pause_top = DISP_TOP + disp_h + CARD_GAP;
        const UPDATE_H: f32 = 112.0;
        let update_top = pause_top + 96.0 + CARD_GAP;
        let ai_top = update_top + UPDATE_H + CARD_GAP;
        const AI_H: f32 = 248.0;
        let cloud_top = ai_top + AI_H + CARD_GAP;
        const CLOUD_H: f32 = 168.0;
        let total_h = cloud_top + CLOUD_H;
        let track = Rect::from_min_max(
            Pos2::new(outer.right() - 6.0, viewport.top() + 2.0),
            Pos2::new(outer.right(), viewport.bottom() - 2.0),
        );
        let scroll_enabled = self.vk_modal.is_none()
            && self.recording.is_none()
            && self.save_game_modal.is_none()
            && self.cloud_login.is_none();
        if self.list_scroll.focus_changed(SCROLL_SETTINGS, self.nav.current()) {
            if let Some(cur) = self.nav.current() {
                let focus_target = match cur {
                    ids::SET_THEME_DEFAULT | ids::SET_THEME_VIDEO => Some((38.0f32, 66.0f32)),
                    ids::SET_HOTKEY_PANEL_KEY | ids::SET_HOTKEY_PANEL_VK => Some((OPEN_TOP + 6.0, 46.0)),
                    ids::SET_HOTKEY_PANEL_PAD => Some((OPEN_TOP + 58.0, 46.0)),
                    ids::SET_ANIMATIONS => Some((BEH_TOP + 4.0, 46.0)),
                    ids::LIMIT_REMEMBER => Some((BEH_TOP + 52.0, 46.0)),
                    ids::SET_AUTOSTART => Some((BEH_TOP + 100.0, 46.0)),
                    _ if ids::display_idx(cur).is_some() => {
                        let i = ids::display_idx(cur).unwrap_or(0).min(disp_n - 1);
                        let row = i / disp_cols;
                        let top = DISP_TOP + DISP_HEADER + row as f32 * (disp_card_h + DISP_CARD_GAP);
                        Some((top, disp_card_h + 8.0))
                    }
                    ids::SET_HOLD_MINUS | ids::SET_HOLD_PLUS => Some((pause_top + 4.0, 46.0)),
                    ids::SET_SLEEP_MINUS | ids::SET_SLEEP_PLUS => Some((pause_top + 49.0, 46.0)),
                    ids::SET_AUTO_UPDATE => Some((update_top + 4.0, 46.0)),
                    ids::SET_UPDATE_ACTION => Some((update_top + 49.0, 46.0)),
                    ids::SET_AI_TEST => Some((ai_top + 190.0, 48.0)),
                    ids::SET_CLOUD_LOGIN | ids::SET_CLOUD_LOGOUT => {
                        Some((cloud_top + 112.0, 46.0))
                    }
                    _ => None,
                };
                if let Some((top, h)) = focus_target {
                    let max_scroll = (total_h - view_h).max(0.0);
                    if top < self.scroll_settings {
                        self.scroll_settings = top;
                    } else if top + h > self.scroll_settings + view_h {
                        self.scroll_settings = top + h - view_h;
                    }
                    self.scroll_settings = self.scroll_settings.clamp(0.0, max_scroll);
                }
            }
        }
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_SETTINGS,
            viewport,
            track,
            &mut self.scroll_settings,
            view_h,
            total_h,
            scroll_enabled,
        );
        let blocked = self.list_scroll.click_blocked(SCROLL_SETTINGS);
        let orig_clip = ui.clip_rect();
        let p_full = ui.painter().clone();
        let clip = orig_clip.intersect(viewport);
        ui.set_clip_rect(clip);
        let p = ui.painter().with_clip_rect(clip);
        // 不画顶部标题行：直接就是主体内容
        let body = outer.translate(egui::vec2(0.0, -self.scroll_settings));

        // ---------- 界面主题：极光（静态）/ 动态背景（程序化自绘极光流） ----------
        let theme_card = Rect::from_min_size(body.min, egui::vec2(cw, THEME_H));
        panel_card(&p, theme_card, CARD2, BORDER);
        let gth = Rect::from_min_size(
            Pos2::new(theme_card.left() + 10.0, theme_card.top() + 7.0),
            egui::vec2(28.0, 28.0),
        );
        p.rect_filled(gth, Rounding::same(9.0), alpha(ACCENT, 30));
        draw_icon(&p, "image", gth.center(), 7.0, ACCENT, 1.9);
        p.text(
            Pos2::new(theme_card.left() + 46.0, theme_card.top() + 16.0),
            Align2::LEFT_CENTER,
            "界面主题",
            bold(12.5),
            TEXT,
        );
        p.text(
            Pos2::new(theme_card.right() - 12.0, theme_card.top() + 16.0),
            Align2::RIGHT_CENTER,
            "选择后立即生效",
            prop(9.2),
            TEXT3,
        );
        {
            let inner_w = cw - 16.0;
            let gap = 8.0;
            let tw = ((inner_w - gap) * 0.5).max(110.0);
            let th = 62.0;
            let tiles_top = theme_card.top() + 38.0;
            let current_video = self.settings.theme_video();
            let opts: [(u64, &str, &str, bool, Color32, Color32, bool); 2] = [
                (ids::SET_THEME_DEFAULT, "极光", "默认深色主题", !current_video, ACCENT, ACCENT_BG, false),
                (ids::SET_THEME_VIDEO, "动态背景", "自绘极光流动", current_video, ACCENT2, ACCENT2_BG, true),
            ];
            for (i, (tid, label, sub, selected, accent, accent_bg, is_video)) in opts.iter().enumerate() {
                let r = Rect::from_min_size(
                    Pos2::new(theme_card.left() + 8.0 + i as f32 * (tw + gap), tiles_top),
                    egui::vec2(tw, th),
                );
                let resp = ui.interact(r, Id::new(*tid), Sense::click());
                let focused = self.nav.register(*tid, r);
                let hovered = resp.hovered() && !blocked;
                let hover_t = anim_bool(ui.ctx(), Id::new(("theme_hover", *tid)), hovered, 0.10);
                let sel_t = anim_bool(ui.ctx(), Id::new(("theme_sel", *tid)), *selected, 0.14);
                let fill = mix(mix(CARD3, CARD_HOVER, hover_t), *accent, 0.18 * sel_t);
                let stroke = mix(
                    mix(BORDER, BORDER_LIGHT, hover_t.max(if focused { 1.0 } else { 0.0 })),
                    *accent,
                    sel_t,
                );
                p.rect(r, Rounding::same(10.0), fill, Stroke::new(1.0_f32, stroke));
                // 左侧缩略预览
                let pv = Rect::from_min_size(
                    Pos2::new(r.left() + 8.0, r.center().y - 21.0),
                    egui::vec2(34.0, 42.0),
                );
                p.rect_filled(pv, Rounding::same(8.0), BG);
                if *is_video {
                    // 动态背景缩略图：深蓝底 + 两条流动光带 + 青/紫/粉光晕 + 星点（对应程序化极光背景）
                    let mut m = egui::Mesh::default();
                    let k = m.vertices.len() as u32;
                    let top = Color32::from_rgb(0x08, 0x16, 0x2C);
                    let bot = Color32::from_rgb(0x05, 0x08, 0x12);
                    m.vertices.push(egui::epaint::Vertex { pos: pv.left_top(), uv: egui::epaint::WHITE_UV, color: top });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.right_top(), uv: egui::epaint::WHITE_UV, color: top });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.left_bottom(), uv: egui::epaint::WHITE_UV, color: bot });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.right_bottom(), uv: egui::epaint::WHITE_UV, color: bot });
                    m.indices.extend_from_slice(&[k, k + 1, k + 2, k + 1, k + 3, k + 2]);
                    p.add(egui::Shape::mesh(m));
                    p.circle_filled(Pos2::new(pv.right() - 5.0, pv.top() + 8.0), 14.0, alpha(ACCENT, 90));
                    p.circle_filled(Pos2::new(pv.left() + 3.0, pv.bottom() - 10.0), 13.0, alpha(ACCENT2, 88));
                    p.circle_filled(Pos2::new(pv.right() - 4.0, pv.bottom() - 4.0), 10.0, alpha(AURORA_PINK, 66));
                    let pts1: Vec<Pos2> = (0..=5)
                        .map(|i| {
                            let f = i as f32 / 5.0;
                            Pos2::new(
                                pv.left() + pv.width() * f,
                                pv.top() + pv.height() * (0.30 + 0.08 * (f * 5.2).sin()),
                            )
                        })
                        .collect();
                    p.add(egui::Shape::line(pts1, Stroke::new(5.5_f32, alpha(ACCENT, 120))));
                    let pts2: Vec<Pos2> = (0..=5)
                        .map(|i| {
                            let f = i as f32 / 5.0;
                            Pos2::new(
                                pv.left() + pv.width() * f,
                                pv.top() + pv.height() * (0.58 + 0.10 * (f * 4.3 + 1.2).sin()),
                            )
                        })
                        .collect();
                    p.add(egui::Shape::line(pts2, Stroke::new(6.5_f32, alpha(ACCENT2, 115))));
                    for &(sx, sy) in &[(0.22f32, 0.14f32), (0.62, 0.10), (0.80, 0.36), (0.34, 0.44), (0.16, 0.72), (0.68, 0.82)] {
                        p.circle_filled(
                            Pos2::new(pv.left() + pv.width() * sx, pv.top() + pv.height() * sy),
                            1.1,
                            alpha(Color32::from_rgb(0xDC, 0xEE, 0xFF), 175),
                        );
                    }
                    p.rect_stroke(pv, Rounding::same(8.0), Stroke::new(1.0_f32, alpha(ACCENT2, 170)));
                } else {
                    // 默认极光主题缩略图：深空渐变 + 青色/紫色光晕 + 卡片线条
                    let mut m = egui::Mesh::default();
                    let k = m.vertices.len() as u32;
                    m.vertices.push(egui::epaint::Vertex { pos: pv.left_top(), uv: egui::epaint::WHITE_UV, color: BG_TOP });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.right_top(), uv: egui::epaint::WHITE_UV, color: BG_TOP });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.left_bottom(), uv: egui::epaint::WHITE_UV, color: BG });
                    m.vertices.push(egui::epaint::Vertex { pos: pv.right_bottom(), uv: egui::epaint::WHITE_UV, color: BG });
                    m.indices.extend_from_slice(&[k, k + 1, k + 2, k + 1, k + 3, k + 2]);
                    p.add(egui::Shape::mesh(m));
                    p.circle_filled(Pos2::new(pv.right() - 4.0, pv.top() + 4.0), 17.0, alpha(ACCENT, 110));
                    p.circle_filled(Pos2::new(pv.left() + 2.0, pv.bottom() - 4.0), 14.0, alpha(ACCENT2, 105));
                    p.rect_stroke(pv, Rounding::same(8.0), Stroke::new(1.0_f32, alpha(ACCENT, 160)));
                    p.circle_filled(Pos2::new(pv.left() + 9.0, pv.top() + 10.0), 3.2, ACCENT);
                    let l1 = Rect::from_min_size(Pos2::new(pv.left() + 7.0, pv.top() + 20.0), egui::vec2(20.0, 3.0));
                    let l2 = Rect::from_min_size(Pos2::new(pv.left() + 7.0, pv.top() + 27.0), egui::vec2(13.0, 3.0));
                    p.rect_filled(l1, Rounding::same(1.5), alpha(TEXT, 190));
                    p.rect_filled(l2, Rounding::same(1.5), alpha(TEXT2, 130));
                }
                // 文字
                p.text(
                    Pos2::new(pv.right() + 10.0, r.center().y - 8.0),
                    Align2::LEFT_CENTER,
                    *label,
                    bold(11.8),
                    if *selected { TEXT } else { mix(TEXT2, TEXT, hover_t) },
                );
                text_elided(
                    &p,
                    Pos2::new(pv.right() + 10.0, r.center().y + 9.5),
                    Align2::LEFT_CENTER,
                    sub,
                    prop(9.2),
                    if *selected { mix(TEXT2, *accent, 0.35) } else { TEXT3 },
                    (r.right() - 26.0 - (pv.right() + 10.0)).max(30.0),
                );
                if sel_t > 0.02 {
                    let a = (sel_t * 255.0) as u8;
                    let badge = Pos2::new(r.right() - 13.0, r.center().y);
                    p.circle_filled(badge, 7.0, alpha(*accent, a));
                    draw_icon(&p, "check", badge, 3.0, alpha(Color32::from_rgb(0x05, 0x12, 0x16), a), 2.0);
                }
                let _ = accent_bg;
                if resp.clicked() && !blocked {
                    self.nav.focus(*tid);
                    self.pending_actions.push(*tid);
                }
                focus_ring(ui, &p, *tid, r, 10.0, focused);
            }
        }

        // ---------- 呼出面板：键盘 + 手柄两套独立快捷键（手柄只保留一套） ----------
        let open_card = Rect::from_min_size(
            Pos2::new(body.left(), body.top() + OPEN_TOP),
            egui::vec2(cw, OPEN_H),
        );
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
            ACCENT,
            ACCENT_BG,
            "呼出面板 · 手柄",
            &self.settings.panel_pad_text(),
            ids::SET_HOTKEY_PANEL_PAD,
            rec_ok,
            None,
        );
        if rec2 {
            self.pending_actions.push(ids::SET_HOTKEY_PANEL_PAD);
        }

        // ---------- 外观与行为：动画 / 自动恢复锁帧 / 开机自启 ----------
        let beh_card = Rect::from_min_size(
            Pos2::new(body.left(), open_card.bottom() + CARD_GAP),
            egui::vec2(cw, BEH_H),
        );
        panel_card(&p, beh_card, CARD2, BORDER);
        let row = |i: usize| {
            Rect::from_min_size(
                Pos2::new(beh_card.left() + 8.0, beh_card.top() + 4.0 + i as f32 * 48.0),
                egui::vec2(cw - 16.0, 44.0),
            )
        };

        // 1) 动画效果
        let g3 = row(0);
        p.rect(g3, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let gi3 = Rect::from_min_size(Pos2::new(g3.left() + 10.0, g3.top() + 7.0), egui::vec2(30.0, 30.0));
        p.rect_filled(gi3, Rounding::same(8.0), BLUE_BG);
        draw_icon(&p, "bolt", gi3.center(), 7.3, BLUE, 1.8);
        p.text(Pos2::new(g3.left() + 48.0, g3.center().y), Align2::LEFT_CENTER, "动画效果", bold(12.5), TEXT);
        let sw3 = Rect::from_min_size(Pos2::new(g3.right() - 8.0 - 54.0, g3.top() + 4.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::SET_ANIMATIONS, sw3, self.settings.animations, true) {
            self.pending_actions.push(ids::SET_ANIMATIONS);
        }

        // 2) 自动恢复锁帧
        let g4 = row(1);
        p.rect(g4, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let gi4 = Rect::from_min_size(Pos2::new(g4.left() + 10.0, g4.top() + 7.0), egui::vec2(30.0, 30.0));
        p.rect_filled(gi4, Rounding::same(8.0), AMBER_BG);
        draw_icon(&p, "clock", gi4.center(), 7.3, AMBER, 1.8);
        p.text(Pos2::new(g4.left() + 48.0, g4.center().y), Align2::LEFT_CENTER, "自动恢复锁帧", bold(12.5), TEXT);
        let sw4 = Rect::from_min_size(Pos2::new(g4.right() - 8.0 - 54.0, g4.top() + 4.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::LIMIT_REMEMBER, sw4, self.settings.limit_remember, true) {
            self.pending_actions.push(ids::LIMIT_REMEMBER);
        }

        // 3) 开机自启（当前用户 Run 注册表项，无需管理员）
        let g5 = row(2);
        p.rect(g5, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let gi5 = Rect::from_min_size(Pos2::new(g5.left() + 10.0, g5.top() + 7.0), egui::vec2(30.0, 30.0));
        p.rect_filled(gi5, Rounding::same(8.0), GREEN_BG);
        draw_icon(&p, "power", gi5.center(), 7.3, GREEN, 1.8);
        p.text(Pos2::new(g5.left() + 48.0, g5.center().y), Align2::LEFT_CENTER, "开机自启", bold(12.5), TEXT);
        let sw5 = Rect::from_min_size(Pos2::new(g5.right() - 8.0 - 54.0, g5.top() + 4.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::SET_AUTOSTART, sw5, self.settings.autostart, true) {
            self.pending_actions.push(ids::SET_AUTOSTART);
        }

        // ---------- 显示屏幕：列出各显示器的示意图卡片，点击直接选择面板所在屏幕 ----------
        let disp_card = Rect::from_min_size(
            Pos2::new(body.left(), beh_card.bottom() + CARD_GAP),
            egui::vec2(cw, disp_h),
        );
        panel_card(&p, disp_card, CARD2, BORDER);
        let gi6 = Rect::from_min_size(
            Pos2::new(disp_card.left() + 10.0, disp_card.top() + 7.0),
            egui::vec2(26.0, 26.0),
        );
        p.rect_filled(gi6, Rounding::same(8.0), PURPLE_BG);
        draw_icon(&p, "window", gi6.center(), 6.4, PURPLE, 1.7);
        p.text(
            Pos2::new(disp_card.left() + 44.0, disp_card.top() + 20.0),
            Align2::LEFT_CENTER,
            "显示屏幕",
            bold(12.5),
            TEXT,
        );

        let grid_top = disp_card.top() + DISP_HEADER;
        let inner_left = disp_card.left() + 8.0;
        let inner_w = cw - 16.0;
        let col_w = if disp_cols == 1 {
            inner_w
        } else {
            ((inner_w - DISP_CARD_GAP) * 0.5).max(120.0)
        };
        if displays.is_empty() {
            p.text(
                Pos2::new(disp_card.center().x, grid_top + disp_card_h * 0.5),
                Align2::CENTER_CENTER,
                "未检测到显示器",
                prop(11.5),
                TEXT2,
            );
        }
        for (i, d) in displays.iter().enumerate() {
            let row = i / disp_cols;
            let col = i % disp_cols;
            let row_count = (displays.len() - row * disp_cols).min(disp_cols);
            let row_w = row_count as f32 * col_w + (row_count as f32 - 1.0) * DISP_CARD_GAP;
            let row_x = inner_left + ((inner_w - row_w) * 0.5).max(0.0);
            let card = Rect::from_min_size(
                Pos2::new(
                    row_x + col as f32 * (col_w + DISP_CARD_GAP),
                    grid_top + row as f32 * (disp_card_h + DISP_CARD_GAP),
                ),
                egui::vec2(col_w, disp_card_h),
            );
            let id = ids::display_card(i);
            let resp = ui.interact(card, Id::new(id), Sense::click());
            let focused = self.nav.register(id, card);
            let hovered = resp.hovered() && !blocked;
            let ptr_in = ui
                .ctx()
                .pointer_interact_pos()
                .map(|pos| viewport.contains(pos))
                .unwrap_or(false);
            if resp.clicked() && !blocked && ptr_in {
                self.nav.focus(id);
                self.pending_actions.push(id);
            }
            let selected = i == selected_disp;
            let hover_t = anim_bool(ui.ctx(), Id::new(("display_hover", i)), hovered, 0.10);
            let sel_t = anim_bool(ui.ctx(), Id::new(("display_sel", i)), selected, 0.16);
            let fill = mix(mix(CARD, CARD_HOVER, hover_t), PURPLE, 0.14 * sel_t);
            let stroke = mix(mix(BORDER, BORDER_LIGHT, hover_t), PURPLE, sel_t);
            p.rect(card, Rounding::same(10.0), fill, Stroke::new(1.0 + 0.5 * sel_t, stroke));

            let name = if d.primary {
                "主屏".to_string()
            } else {
                format!("显示器 {}", i + 1)
            };
            if disp_single {
                // 单屏紧凑行：图标 + 主屏 / 分辨率 + 选中勾
                let ic = Rect::from_min_size(
                    Pos2::new(card.left() + 12.0, card.center().y - 15.0),
                    egui::vec2(30.0, 30.0),
                );
                p.rect_filled(ic, Rounding::same(8.0), mix(CARD3, PURPLE_BG, 0.25 * sel_t));
                draw_icon(&p, "window", ic.center(), 6.4, mix(TEXT2, PURPLE, sel_t), 1.75);
                p.text(
                    Pos2::new(card.left() + 52.0, card.center().y),
                    Align2::LEFT_CENTER,
                    &name,
                    bold(12.2),
                    if selected { TEXT } else { TEXT2 },
                );
                p.text(
                    Pos2::new(card.right() - 38.0, card.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{}×{}", d.width, d.height),
                    prop(10.0),
                    if selected { TEXT2 } else { TEXT3 },
                );
                if sel_t > 0.02 {
                    let a = (sel_t * 255.0) as u8;
                    let badge = Pos2::new(card.right() - 18.0, card.center().y);
                    p.circle_filled(badge, 7.5, alpha(PURPLE, a));
                    draw_icon(&p, "check", badge, 3.2, alpha(Color32::WHITE, a), 1.6);
                }
                focus_ring(ui, &p, id, card, 10.0, focused);
                continue;
            }
            // 显示器示意图：按真实宽高比画屏幕 + 支架
            let ratio = (d.width as f32 / d.height.max(1) as f32).clamp(1.0, 2.8);
            let max_w = (col_w - 36.0).clamp(40.0, 64.0);
            let max_h = 30.0f32;
            let (sw, sh) = if ratio >= max_w / max_h {
                (max_w, max_w / ratio)
            } else {
                (max_h * ratio, max_h)
            };
            let stand_h = 5.0;
            let frame_c = Pos2::new(card.center().x, card.top() + 24.0 - stand_h * 0.5);
            let frame = Rect::from_center_size(frame_c, egui::vec2(sw + 5.0, sh + 5.0));
            p.rect(
                frame,
                Rounding::same(3.0),
                mix(CARD3, PURPLE_BG, 0.25 * sel_t),
                Stroke::new(1.2 + 0.3 * sel_t, mix(BORDER_LIGHT, PURPLE, sel_t)),
            );
            let screen = frame.shrink(2.2);
            p.rect_filled(
                screen,
                Rounding::same(1.4),
                mix(mix(BG_TOP, CARD3, 0.55), PURPLE, 0.18 * sel_t),
            );
            // 屏幕内一点高光，让示意图不显得死板
            let glint = Rect::from_min_size(
                Pos2::new(screen.left() + 2.5, screen.top() + 2.2),
                egui::vec2((screen.width() * 0.34).max(5.0), 1.8),
            );
            p.rect_filled(glint, Rounding::same(0.9), alpha(TEXT, 34));
            let stand_col = mix(BORDER_LIGHT, PURPLE, sel_t);
            let neck = Rect::from_center_size(
                Pos2::new(card.center().x, frame.bottom() + 2.2),
                egui::vec2(7.0, 4.0),
            );
            p.rect_filled(neck, Rounding::same(1.0), alpha(stand_col, 200));
            let base = Rect::from_center_size(
                Pos2::new(card.center().x, frame.bottom() + 4.8),
                egui::vec2(23.0, 2.2),
            );
            p.rect_filled(base, Rounding::same(1.1), alpha(stand_col, 220));

            p.text(
                Pos2::new(card.center().x, card.top() + 62.0),
                Align2::CENTER_CENTER,
                &name,
                bold(11.8),
                if selected { TEXT } else { TEXT2 },
            );
            p.text(
                Pos2::new(card.center().x, card.top() + 77.5),
                Align2::CENTER_CENTER,
                format!("{}×{}", d.width, d.height),
                prop(9.4),
                TEXT3,
            );

            if sel_t > 0.02 {
                let a = (sel_t * 255.0) as u8;
                let badge = Pos2::new(card.right() - 13.0, card.top() + 13.0);
                p.circle_filled(badge, 7.5, alpha(PURPLE, a));
                draw_icon(&p, "check", badge, 3.2, alpha(Color32::WHITE, a), 1.6);
            }
            focus_ring(ui, &p, id, card, 10.0, focused);
        }

        // ---------- 长按与休眠：长按冻结秒数 / 休眠等待秒数 ----------
        let pause_card = Rect::from_min_size(
            Pos2::new(body.left(), disp_card.bottom() + CARD_GAP),
            egui::vec2(cw, 96.0),
        );
        panel_card(&p, pause_card, CARD2, BORDER);
        let prow = |i: usize| {
            Rect::from_min_size(
                Pos2::new(pause_card.left() + 8.0, pause_card.top() + 4.0 + i as f32 * 45.0),
                egui::vec2(cw - 16.0, 42.0),
            )
        };
        let hold_secs = self.settings.hold_secs();
        let wait_secs = self.settings.sleep_wait_secs();
        let pause_rows: [(&str, Color32, Color32, &str, u32, u64, u64, u32, u32); 2] = [
            ("snow", BLUE, BLUE_BG, "长按冻结", hold_secs, ids::SET_HOLD_MINUS, ids::SET_HOLD_PLUS, HOLD_SECS_MIN, HOLD_SECS_MAX),
            ("clock", AMBER, AMBER_BG, "休眠倒计时", wait_secs, ids::SET_SLEEP_MINUS, ids::SET_SLEEP_PLUS, SLEEP_WAIT_MIN, SLEEP_WAIT_MAX),
        ];
        for (i, (icon, color, bg, label, val, minus_id, plus_id, min_v, max_v)) in pause_rows.iter().enumerate() {
            let g = prow(i);
            p.rect(g, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
            let gi = Rect::from_min_size(Pos2::new(g.left() + 10.0, g.top() + 6.0), egui::vec2(30.0, 30.0));
            p.rect_filled(gi, Rounding::same(8.0), *bg);
            draw_icon(&p, icon, gi.center(), 7.3, *color, 1.8);
            p.text(Pos2::new(g.left() + 48.0, g.center().y), Align2::LEFT_CENTER, *label, bold(12.5), TEXT);

            let bsz = 36.0;
            let ctrl_w = bsz * 2.0 + 54.0 + 12.0;
            let start_x = g.right() - 8.0 - ctrl_w;
            let minus = Rect::from_min_size(Pos2::new(start_x, g.center().y - bsz * 0.5), egui::vec2(bsz, bsz));
            let plus = Rect::from_min_size(Pos2::new(g.right() - 8.0 - bsz, g.center().y - bsz * 0.5), egui::vec2(bsz, bsz));
            if button(ui, &p, &mut self.nav, *minus_id, minus, *val > *min_v, BtnKind::Soft, Some("minus"), "") {
                self.pending_actions.push(*minus_id);
            }
            let val_rect = Rect::from_min_max(Pos2::new(minus.right() + 6.0, minus.top()), Pos2::new(plus.left() - 6.0, minus.bottom()));
            p.text(val_rect.center(), Align2::CENTER_CENTER, format!("{} 秒", val), bold(12.5), TEXT);
            if button(ui, &p, &mut self.nav, *plus_id, plus, *val < *max_v, BtnKind::Soft, Some("plus"), "") {
                self.pending_actions.push(*plus_id);
            }
        }

        // ---------- 自动更新 / 软件更新 ----------
        let update_card = Rect::from_min_size(
            Pos2::new(body.left(), pause_card.bottom() + CARD_GAP),
            egui::vec2(cw, UPDATE_H),
        );
        panel_card(&p, update_card, CARD2, BORDER);
        let urow = |i: usize| {
            Rect::from_min_size(
                Pos2::new(update_card.left() + 8.0, update_card.top() + 4.0 + i as f32 * 45.0),
                egui::vec2(cw - 16.0, 42.0),
            )
        };
        // 1) 自动更新开关
        let gu1 = urow(0);
        p.rect(gu1, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let giu1 = Rect::from_min_size(Pos2::new(gu1.left() + 10.0, gu1.top() + 6.0), egui::vec2(30.0, 30.0));
        p.rect_filled(giu1, Rounding::same(8.0), PURPLE_BG);
        draw_icon(&p, "refresh", giu1.center(), 7.3, PURPLE, 1.8);
        p.text(Pos2::new(gu1.left() + 48.0, gu1.center().y), Align2::LEFT_CENTER, "自动更新", bold(12.5), TEXT);
        let swu = Rect::from_min_size(Pos2::new(gu1.right() - 8.0 - 54.0, gu1.top() + 3.0), egui::vec2(54.0, 36.0));
        if toggle(ui, &p, &mut self.nav, ids::SET_AUTO_UPDATE, swu, self.settings.auto_update, true) {
            self.pending_actions.push(ids::SET_AUTO_UPDATE);
        }

        // 2) 软件更新：状态 + 操作按钮（检查更新 / 下载更新 / 重启更新）
        let gu2 = urow(1);
        p.rect(gu2, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let giu2 = Rect::from_min_size(Pos2::new(gu2.left() + 10.0, gu2.top() + 6.0), egui::vec2(30.0, 30.0));
        p.rect_filled(giu2, Rounding::same(8.0), BLUE_BG);
        draw_icon(&p, "download", giu2.center(), 7.3, BLUE, 1.8);

        let up_state = self.updater.state().clone();
        let up_label = self.updater.button_label();
        let up_status = self.updater.status_text();
        let up_busy = self.updater.is_busy();
        let up_rect = Rect::from_min_size(
            Pos2::new(gu2.right() - 8.0 - 104.0, gu2.top() + 6.0),
            egui::vec2(104.0, 32.0),
        );
        p.text(Pos2::new(gu2.left() + 48.0, gu2.top() + 13.0), Align2::LEFT_CENTER, "软件更新", bold(12.2), TEXT);
        text_elided(
            &p,
            Pos2::new(gu2.left() + 48.0, gu2.top() + 30.0),
            Align2::LEFT_CENTER,
            &up_status,
            prop(9.0),
            TEXT2,
            (up_rect.left() - 6.0 - (gu2.left() + 48.0)).max(40.0),
        );
        let (up_kind, up_icon) = match up_state {
            UpdateState::Ready(_) => (BtnKind::Primary, "download"),
            UpdateState::Checking | UpdateState::Downloading(_) => (BtnKind::Soft, "clock"),
            _ => (BtnKind::Soft, "refresh"),
        };
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SET_UPDATE_ACTION,
            up_rect,
            !up_busy,
            up_kind,
            Some(up_icon),
            up_label,
        ) {
            self.pending_actions.push(ids::SET_UPDATE_ACTION);
        }

        // 下载 / 校验进度条
        if let Some(frac) = self.updater.progress() {
            let bar = Rect::from_min_size(
                Pos2::new(update_card.left() + 10.0, update_card.bottom() - 12.0),
                egui::vec2(cw - 20.0, 5.0),
            );
            p.rect_filled(bar, Rounding::same(2.5), alpha(BORDER_LIGHT, 120));
            let frac = frac.clamp(0.0, 1.0);
            if frac > 0.0 {
                let fw = (bar.width() * frac).max(2.5);
                p.rect_filled(
                    Rect::from_min_size(bar.min, egui::vec2(fw, bar.height())),
                    Rounding::same(2.5),
                    BLUE,
                );
            }
            let ptxt = self.updater.progress_text();
            if !ptxt.is_empty() {
                p.text(
                    Pos2::new(bar.right(), bar.top() - 7.0),
                    Align2::RIGHT_CENTER,
                    ptxt,
                    prop(8.2),
                    TEXT3,
                );
            }
        }

        // ---------- AI 模型：OpenAI 兼容接口（用于「存档 → 添加游戏」自动识别存档位置） ----------
        let ai_card = Rect::from_min_size(
            Pos2::new(body.left(), update_card.bottom() + CARD_GAP),
            egui::vec2(cw, AI_H),
        );
        panel_card(&p, ai_card, CARD2, BORDER);
        let gai = Rect::from_min_size(
            Pos2::new(ai_card.left() + 10.0, ai_card.top() + 8.0),
            egui::vec2(28.0, 28.0),
        );
        p.rect_filled(gai, Rounding::same(8.0), PURPLE_BG);
        draw_icon(&p, "cpu", gai.center(), 6.8, PURPLE, 1.8);
        p.text(
            Pos2::new(ai_card.left() + 46.0, ai_card.top() + 16.0),
            Align2::LEFT_CENTER,
            "AI 模型",
            bold(12.5),
            TEXT,
        );
        text_elided(
            &p,
            Pos2::new(ai_card.left() + 46.0, ai_card.top() + 30.0),
            Align2::LEFT_CENTER,
            "OpenAI 兼容接口 · 用于自动识别游戏存档位置",
            prop(9.2),
            TEXT3,
            cw - 58.0,
        );

        let old_url = self.settings.ai_base_url.clone();
        let old_model = self.settings.ai_model.clone();
        let old_key = self.settings.ai_api_key.clone();
        // (id, 标签, 占位提示, 最大字符数, 是否密码框)
        let ai_fields: [(u64, &str, &str, usize, bool); 3] = [
            (132, "API 地址", "https://api.openai.com/v1", 260, false),
            (133, "模型名称", "gpt-4o-mini", 120, false),
            (134, "API Key", "sk-...", 240, true),
        ];
        for (i, (fid, label, hint, max_chars, password)) in ai_fields.iter().enumerate() {
            let row_top = ai_card.top() + 38.0 + i as f32 * 50.0;
            let row = Rect::from_min_size(
                Pos2::new(ai_card.left() + 8.0, row_top),
                egui::vec2(cw - 16.0, 46.0),
            );
            p.rect(row, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
            p.text(
                Pos2::new(row.left() + 10.0, row.center().y),
                Align2::LEFT_CENTER,
                *label,
                prop(10.8),
                TEXT2,
            );
            let input_rect = Rect::from_min_size(
                Pos2::new(row.left() + 80.0, row.top() + 4.0),
                egui::vec2((row.width() - 88.0).max(80.0), 38.0),
            );
            let active_before = self.native_input.active_id() == Some(*fid);
            p.rect(
                input_rect,
                Rounding::same(8.0),
                mix(CARD3, PURPLE_BG, if active_before { 0.25 } else { 0.0 }),
                Stroke::new(1.0_f32, BORDER_LIGHT),
            );
            let value: &mut String = match *fid {
                132 => &mut self.settings.ai_base_url,
                133 => &mut self.settings.ai_model,
                _ => &mut self.settings.ai_api_key,
            };
            let opts = if *password {
                crate::ui::native_input::FieldOpts::password(*max_chars, 11.2)
            } else {
                crate::ui::native_input::FieldOpts::normal(*max_chars, 11.2)
            };
            let inner = input_rect.shrink2(egui::vec2(10.0, 5.0));
            // 原生 EDIT 浮层不会被 egui 裁剪：只在输入框完整位于滚动视口内时启用，
            // 避免滚动到一半时浮层盖住底部固定按钮。
            let fully_visible = input_rect.top() >= viewport.top()
                && input_rect.bottom() <= viewport.bottom();
            let editing = fully_visible
                && self
                    .native_input
                    .field(ui, *fid, input_rect, value, hint, opts);
            if editing {
                p.rect(
                    input_rect,
                    Rounding::same(8.0),
                    Color32::TRANSPARENT,
                    Stroke::new(1.4_f32, PURPLE),
                );
            } else {
                crate::ui::native_input::paint_field_text(
                    &p,
                    inner,
                    value,
                    hint,
                    *password,
                    prop(11.2),
                    if *password && !value.is_empty() { TEXT2 } else { TEXT },
                    TEXT3,
                );
            }
        }
        if self.settings.ai_base_url != old_url
            || self.settings.ai_model != old_model
            || self.settings.ai_api_key != old_key
        {
            self.settings_dirty = true;
        }

        // 状态 + 测试连接按钮
        let srow = Rect::from_min_size(
            Pos2::new(ai_card.left() + 8.0, ai_card.top() + 38.0 + 150.0 + 4.0),
            egui::vec2(cw - 16.0, 44.0),
        );
        p.rect(srow, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, BORDER));
        let cfg_ready = !self.settings.ai_base_url.trim().is_empty()
            && !self.settings.ai_model.trim().is_empty()
            && !self.settings.ai_api_key.trim().is_empty();
        let (status_text, status_color) = if self.ai_test_busy {
            ("正在测试 AI 连接…".to_string(), TEXT2)
        } else if let Some((msg, err)) = &self.ai_test_msg {
            (msg.clone(), if *err { RED } else { GREEN })
        } else if cfg_ready {
            ("已配置，可点击右侧测试连接".to_string(), GREEN)
        } else {
            ("填写后可在添加游戏时让 AI 自动识别存档位置".to_string(), TEXT3)
        };
        let test_btn = Rect::from_min_size(
            Pos2::new(srow.right() - 8.0 - 78.0, srow.top() + 5.0),
            egui::vec2(78.0, 34.0),
        );
        text_elided(
            &p,
            Pos2::new(srow.left() + 10.0, srow.center().y),
            Align2::LEFT_CENTER,
            &status_text,
            prop(9.8),
            status_color,
            (test_btn.left() - 10.0 - (srow.left() + 10.0)).max(30.0),
        );
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::SET_AI_TEST,
            test_btn,
            !self.ai_test_busy,
            BtnKind::Soft,
            Some("refresh"),
            if self.ai_test_busy { "测试中" } else { "测试" },
        ) {
            self.pending_actions.push(ids::SET_AI_TEST);
        }

        // ---------- 云存档：阿里云盘（扫码登录，存档直传云盘） ----------
        let cloud_card = Rect::from_min_size(
            Pos2::new(body.left(), cloud_top),
            egui::vec2(cw, CLOUD_H),
        );
        panel_card(&p, cloud_card, CARD2, BORDER);
        let gcl = Rect::from_min_size(
            Pos2::new(cloud_card.left() + 10.0, cloud_card.top() + 8.0),
            egui::vec2(28.0, 28.0),
        );
        p.rect_filled(gcl, Rounding::same(8.0), BLUE_BG);
        draw_icon(&p, "cloud", gcl.center(), 7.0, BLUE, 1.8);
        p.text(
            Pos2::new(cloud_card.left() + 46.0, cloud_card.top() + 16.0),
            Align2::LEFT_CENTER,
            "云存档（阿里云盘）",
            bold(12.5),
            TEXT,
        );
        text_elided(
            &p,
            Pos2::new(cloud_card.left() + 46.0, cloud_card.top() + 30.0),
            Align2::LEFT_CENTER,
            "扫码登录 · 存档直传你的阿里云盘 · 手动一键同步",
            prop(9.2),
            TEXT3,
            cw - 58.0,
        );
        let cloud_auth = crate::cloud::CloudAuth::from_settings(&self.settings);
        let cloud_logged = cloud_auth.is_logged_in();
        let s_box = Rect::from_min_size(
            Pos2::new(cloud_card.left() + 8.0, cloud_card.top() + 42.0),
            egui::vec2(cw - 16.0, 62.0),
        );
        p.rect(s_box, Rounding::same(9.0), CARD3, Stroke::new(1.0_f32, BORDER));
        p.circle_filled(
            Pos2::new(s_box.left() + 14.0, s_box.top() + 20.0),
            4.5,
            if cloud_logged { GREEN } else { alpha(TEXT3, 170) },
        );
        let (ct, ct_col) = if cloud_logged {
            let name = if cloud_auth.user_name.is_empty() {
                "已登录".to_string()
            } else {
                format!("已登录：{}", cloud_auth.user_name)
            };
            (name, TEXT)
        } else {
            ("未登录阿里云盘".to_string(), TEXT2)
        };
        text_elided(
            &p,
            Pos2::new(s_box.left() + 26.0, s_box.top() + 20.0),
            Align2::LEFT_CENTER,
            &ct,
            bold(11.2),
            ct_col,
            s_box.width() - 36.0,
        );
        let (cs, cs_col) = if cloud_logged {
            ("云端目录：GameToolbox/Saves".to_string(), TEXT3)
        } else {
            ("扫码后自动获取并保存登录令牌，无需填写参数".to_string(), TEXT3)
        };
        text_elided(
            &p,
            Pos2::new(s_box.left() + 26.0, s_box.top() + 42.0),
            Align2::LEFT_CENTER,
            &cs,
            prop(9.2),
            cs_col,
            s_box.width() - 36.0,
        );
        let cb_y = cloud_card.top() + 112.0;
        let cb_h = 40.0f32;
        let cb_gap = 8.0f32;
        if cloud_logged {
            let bw = (cw - 16.0 - cb_gap) * 0.5;
            let logout_b = Rect::from_min_size(
                Pos2::new(cloud_card.left() + 8.0, cb_y),
                egui::vec2(bw, cb_h),
            );
            let login_b = Rect::from_min_size(
                Pos2::new(logout_b.right() + cb_gap, cb_y),
                egui::vec2(bw, cb_h),
            );
            if button(
                ui,
                &p,
                &mut self.nav,
                ids::SET_CLOUD_LOGOUT,
                logout_b,
                true,
                BtnKind::Ghost,
                None,
                "退出登录",
            ) {
                self.pending_actions.push(ids::SET_CLOUD_LOGOUT);
            }
            if button(
                ui,
                &p,
                &mut self.nav,
                ids::SET_CLOUD_LOGIN,
                login_b,
                true,
                BtnKind::Soft,
                Some("refresh"),
                "重新登录",
            ) {
                self.pending_actions.push(ids::SET_CLOUD_LOGIN);
            }
        } else {
            let login_b = Rect::from_min_size(
                Pos2::new(cloud_card.left() + 8.0, cb_y),
                egui::vec2(cw - 16.0, cb_h),
            );
            if button(
                ui,
                &p,
                &mut self.nav,
                ids::SET_CLOUD_LOGIN,
                login_b,
                true,
                BtnKind::Primary,
                Some("cloud"),
                "扫码登录阿里云盘",
            ) {
                self.pending_actions.push(ids::SET_CLOUD_LOGIN);
            }
        }

        // ---------- 恢复裁切，绘制滚动条与固定底部按钮 ----------
        ui.set_clip_rect(orig_clip);
        scroll_draw(
            &p_full,
            &self.list_scroll,
            SCROLL_SETTINGS,
            track,
            self.scroll_settings,
            view_h,
            total_h,
        );
        let btn_y = outer.bottom() - 42.0;

        let bw = (cw - 8.0) / 2.0;
        let open_b = Rect::from_min_size(Pos2::new(outer.left(), btn_y), egui::vec2(bw, 42.0));
        let exit_b = Rect::from_min_size(Pos2::new(open_b.right() + 8.0, btn_y), egui::vec2(bw, 42.0));
        if button(ui, &p_full, &mut self.nav, ids::SET_OPEN_DATA, open_b, true, BtnKind::Ghost, Some("folder"), "打开数据目录") {
            self.pending_actions.push(ids::SET_OPEN_DATA);
        }
        if button(ui, &p_full, &mut self.nav, ids::SET_EXIT, exit_b, true, BtnKind::Ghost, Some("exit"), "退出工具箱") {
            self.pending_actions.push(ids::SET_EXIT);
        }
        if self.vk_modal.is_some() {
            self.draw_vk_modal(ui, &ctx, area);
        }
    }
}
