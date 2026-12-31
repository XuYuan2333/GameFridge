//! 通用自绘控件：按钮 / 磁贴 / 滑条 / 胶囊标签 / 开关 / 滚动条（ROG Command Center 风格）。
use super::theme::{self, *};
use egui::{Align2, Color32, Id, Painter, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Success,
    Purple,
    Soft,
    Ghost,
    Amber,
    Danger,
}

/// 圆角按钮（自绘背景 + 图标 + 文字 + 焦点环）。返回是否被点击。
pub fn button(
    ui: &Ui,
    p: &Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    enabled: bool,
    kind: BtnKind,
    icon: Option<&str>,
    label: &str,
) -> bool {
    let resp = ui.interact(
        rect,
        Id::new(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let focused = if enabled { nav.register(id, rect) } else { false };
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked();
    if clicked {
        nav.focus(id);
    }

    let (base_fill, base_fg, mut border) = match kind {
        BtnKind::Primary => (ACCENT, Color32::from_rgb(0x04, 0x16, 0x14), Color32::TRANSPARENT),
        BtnKind::Success => (GREEN, Color32::from_rgb(0x04, 0x18, 0x0F), Color32::TRANSPARENT),
        BtnKind::Purple => (ACCENT2, Color32::from_rgb(0x0B, 0x0A, 0x28), Color32::TRANSPARENT),
        BtnKind::Soft => (CARD3, TEXT, BORDER_LIGHT),
        BtnKind::Ghost => (CARD2, TEXT, alpha(BORDER_LIGHT, 170)),
        BtnKind::Amber => (AMBER, Color32::from_rgb(0x1C, 0x12, 0x02), Color32::TRANSPARENT),
        BtnKind::Danger => (
            mix(CARD2, RED, 0.22),
            Color32::from_rgb(0xFF, 0xE6, 0xEB),
            alpha(RED, 175),
        ),
    };
    let fg = base_fg;
    let hover_t = anim_bool(ui.ctx(), Id::new(("btn_hover", id)), hovered, 0.10);
    let press_t = anim_bool(
        ui.ctx(),
        Id::new(("btn_press", id)),
        enabled && resp.is_pointer_button_down_on(),
        0.07,
    );
    // 按下时轻微内缩 + 悬停颜色变化：纯几何 / 混色，开销忽略不计
    let dr = rect.shrink(press_t * 1.4);
    let fill = match kind {
        BtnKind::Soft => mix(base_fill, CARD_HOVER, hover_t),
        BtnKind::Ghost => mix(base_fill, ACCENT_BG, 0.55 * hover_t),
        BtnKind::Danger => mix(base_fill, RED, 0.16 * hover_t),
        _ => mix(base_fill, Color32::WHITE, 0.16 * hover_t),
    };
    if matches!(kind, BtnKind::Ghost | BtnKind::Soft | BtnKind::Danger) && hover_t > 0.01 {
        border = mix(border, ACCENT, 0.55 * hover_t);
    }
    let (fill, fg, border) = if enabled {
        (fill, fg, border)
    } else {
        (alpha(fill, 70), alpha(fg, 110), alpha(border, 90))
    };
    // 胶囊圆角：高度一半（上限 14），比旧版 10px 更圆润现代
    let radius = (dr.height() * 0.5).min(14.0);
    p.rect(dr, Rounding::same(radius), fill, Stroke::new(1.0_f32, border));
    // 实心按钮顶部一条极淡高光，增加一点微立体感
    if matches!(kind, BtnKind::Primary | BtnKind::Success | BtnKind::Purple | BtnKind::Amber) && enabled {
        p.line_segment(
            [
                Pos2::new(dr.left() + radius, dr.top() + 1.0),
                Pos2::new(dr.right() - radius, dr.top() + 1.0),
            ],
            Stroke::new(1.0_f32, alpha(Color32::WHITE, 70)),
        );
    }

    // 窄按钮（如磁贴页三列并排）自动降一档字号，避免文字贴边或溢出
    let (mut font, mut icon_sz, mut gap) = (theme::bold(14.0), if icon.is_some() { 10.5 } else { 0.0 }, if icon.is_some() { 8.0 } else { 0.0 });
    let probe = p.layout_no_wrap(label.to_string(), font.clone(), fg).size().x;
    if icon_sz * 2.0 + gap + probe > dr.width() - 14.0 && !label.is_empty() {
        font = theme::bold(11.6);
        if icon.is_some() {
            icon_sz = 8.8;
            gap = 6.0;
        }
    }
    let label_galley = p.layout_no_wrap(label.to_string(), font.clone(), fg);
    let tw = label_galley.size().x;
    let th = label_galley.size().y;
    let total = icon_sz * 2.0 + gap + tw;
    let start_x = dr.center().x - total / 2.0;
    let cy = dr.center().y;
    if let Some(ic) = icon {
        if !label.is_empty() {
            draw_icon(p, ic, Pos2::new(start_x + icon_sz, cy), icon_sz, fg, 1.9);
        } else {
            draw_icon(p, ic, dr.center(), 11.0, fg, 2.0);
        }
    }
    if !label.is_empty() {
        p.text(
            Pos2::new(start_x + icon_sz * 2.0 + gap, cy - th / 2.0 + 0.5),
            Align2::LEFT_TOP,
            label,
            font,
            fg,
        );
    }

    focus_ring(ui, p, id, rect, radius, focused);
    clicked
}

/// 功能卡片（控制台快捷操作）：横向布局 —— 左侧圆角图标块 + 标题/副标题 + 右侧状态点/箭头；
/// active 时用 accent 色描边与图标块高亮。返回是否被点击。
#[allow(clippy::too_many_arguments)]
pub fn tile(
    ui: &Ui,
    p: &Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    enabled: bool,
    icon: &str,
    label: &str,
    sub: Option<&str>,
    accent: Color32,
    active: bool,
) -> bool {
    let resp = ui.interact(
        rect,
        Id::new(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let focused = if enabled { nav.register(id, rect) } else { false };
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked();
    if clicked {
        nav.focus(id);
    }

    let hover_t = anim_bool(ui.ctx(), Id::new(("tile_hover", id)), hovered, 0.10);
    let active_t = anim_bool(ui.ctx(), Id::new(("tile_active", id)), active, 0.16);
    let press_t = anim_bool(
        ui.ctx(),
        Id::new(("tile_press", id)),
        enabled && resp.is_pointer_button_down_on(),
        0.07,
    );
    let dr = rect.shrink(press_t * 1.4);
    let base = mix(mix(CARD2, CARD_HOVER, hover_t), accent, 0.09 * active_t);
    let (fill, border) = if enabled {
        let b = mix(BORDER, BORDER_LIGHT, hover_t.max(active_t * 0.6));
        let fill = if video_bg_active() { alpha(base, 230) } else { base };
        (fill, alpha(mix(b, accent, active_t * 0.85), 200))
    } else {
        (alpha(CARD2, 110), alpha(BORDER, 110))
    };
    let radius = RADIUS_CARD;
    p.rect(dr, Rounding::same(radius), fill, Stroke::new(1.0_f32, border));
    // 顶部内高光
    p.line_segment(
        [
            Pos2::new(dr.left() + radius, dr.top() + 0.8),
            Pos2::new(dr.right() - radius, dr.top() + 0.8),
        ],
        Stroke::new(1.0_f32, alpha(Color32::WHITE, (8.0 + 10.0 * hover_t.max(active_t)) as u8)),
    );
    if active_t > 0.01 {
        // 左侧强调竖条（随激活展开）
        let bh = (dr.height() - 26.0).max(8.0) * (0.45 + 0.55 * active_t);
        let bar = Rect::from_min_size(
            Pos2::new(dr.left() + 1.5, dr.center().y - bh / 2.0),
            egui::vec2(3.0, bh),
        );
        p.rect_filled(bar, Rounding::same(1.5), alpha(accent, (255.0 * active_t) as u8));
    }

    // 左侧图标块
    let plate_h = (dr.height() - 40.0).clamp(28.0, 34.0);
    let plate = Rect::from_min_size(
        Pos2::new(dr.left() + 12.0, dr.center().y - plate_h / 2.0),
        egui::vec2(plate_h, plate_h),
    );
    let plate_fill = if enabled {
        alpha(mix(mix(accent, accent, 0.0), Color32::BLACK, 0.15), (26.0 + 26.0 * active_t + 12.0 * hover_t) as u8)
    } else {
        alpha(CARD3, 130)
    };
    p.rect_filled(plate, Rounding::same(10.0), plate_fill);
    let ic_color = if !enabled {
        alpha(TEXT3, 150)
    } else {
        mix(mix(accent, TEXT, 0.28 * hover_t), accent, 0.55 * active_t)
    };
    draw_icon(p, icon, plate.center(), 8.6, ic_color, 1.9);

    // 文案（左对齐）
    let text_left = plate.right() + 9.0;
    let right_reserve = 22.0;
    let text_w = (dr.right() - right_reserve - text_left).max(24.0);
    let label_color = if enabled { TEXT } else { alpha(TEXT2, 120) };
    let sub_color = if enabled { TEXT3 } else { alpha(TEXT3, 110) };
    let has_sub = sub.is_some();
    let label_y = if has_sub { dr.center().y - 8.5 } else { dr.center().y };
    text_elided(p, Pos2::new(text_left, label_y), Align2::LEFT_CENTER, label, bold(12.5), label_color, text_w);
    if let Some(s) = sub {
        text_elided(p, Pos2::new(text_left, dr.center().y + 10.0), Align2::LEFT_CENTER, s, prop(9.2), sub_color, text_w);
    }

    // 右侧状态：激活时发光圆点，否则淡箭头（表示可进入）
    if active_t > 0.01 {
        let dot = Pos2::new(dr.right() - 14.0, dr.center().y);
        p.circle_filled(dot, 7.0, alpha(accent, (46.0 * active_t) as u8));
        p.circle_filled(dot, 3.2, alpha(accent, (255.0 * active_t) as u8));
    } else if enabled {
        draw_icon(
            p,
            "chevron_right",
            Pos2::new(dr.right() - 13.0, dr.center().y),
            4.4,
            alpha(TEXT3, 190),
            1.8,
        );
    }
    focus_ring(ui, p, id, rect, radius, focused);
    clicked
}

/// 水平滑条（触屏 / 鼠标拖动），返回新的 0..1 比例（未交互返回 None）。
pub fn slider(ui: &Ui, p: &Painter, rect: Rect, value: f32, accent: Color32, enabled: bool) -> Option<f32> {
    let resp = ui.interact(
        rect,
        Id::new(("slider", rect.left() as i32, rect.top() as i32)),
        if enabled { Sense::click_and_drag() } else { Sense::hover() },
    );
    let t = value.clamp(0.0, 1.0);
    let cy = rect.center().y;
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 2.0, cy - 2.5),
        Pos2::new(rect.right() - 2.0, cy + 2.5),
    );
    p.rect_filled(track, Rounding::same(2.5), alpha(CARD3, 230));
    let fill = Rect::from_min_max(track.min, Pos2::new(track.left() + track.width() * t, track.bottom()));
    p.rect_filled(fill, Rounding::same(2.5), if enabled { accent } else { alpha(accent, 110) });
    let kx = rect.left() + 2.0 + (rect.width() - 4.0) * t;
    let hovered = enabled && (resp.hovered() || resp.dragged());
    let r = if hovered { 10.5 } else { 8.5 };
    p.circle_filled(Pos2::new(kx, cy), r + 5.0, alpha(accent, if hovered { 64 } else { 40 }));
    p.circle_filled(Pos2::new(kx, cy), r, Color32::from_rgb(0xF6, 0xFA, 0xFF));
    p.circle_filled(Pos2::new(kx, cy), r * 0.42, accent);

    if !enabled {
        return None;
    }
    let pos = if resp.dragged() || resp.clicked() {
        resp.interact_pointer_pos()
    } else {
        None
    };
    pos.map(|pt| ((pt.x - (rect.left() + 2.0)) / (rect.width() - 4.0)).clamp(0.0, 1.0))
}

/// 胶囊标签：pos 为锚点（按 align），返回占用宽度。
pub fn pill(
    p: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    bg: Color32,
    fg: Color32,
    font_size: f32,
) -> f32 {
    let font = theme::bold(font_size);
    let g = p.layout_no_wrap(text.to_string(), font.clone(), fg);
    let w = g.size().x + 16.0;
    let h = g.size().y + 6.0;
    let r = align.anchor_size(pos, egui::vec2(w, h));
    p.rect_filled(r, Rounding::same(h / 2.0), bg);
    p.text(
        Pos2::new(r.center().x, r.center().y + 0.5),
        Align2::CENTER_CENTER,
        text,
        font,
        fg,
    );
    w
}

/// 开关：返回是否被点击（调用方自行翻转状态）。
pub fn toggle(
    ui: &Ui,
    p: &Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    on: bool,
    enabled: bool,
) -> bool {
    let resp = ui.interact(
        rect,
        Id::new(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let focused = if enabled { nav.register(id, rect) } else { false };
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked();
    if clicked {
        nav.focus(id);
    }
    let t = anim_bool(ui.ctx(), Id::new(("toggle_anim", id)), on, 0.12);
    let hover_t = anim_bool(ui.ctx(), Id::new(("toggle_hover", id)), hovered, 0.10);
    let track_w = 48.0;
    let track_h = 26.0;
    let track = Rect::from_center_size(rect.center(), egui::vec2(track_w, track_h));
    let track_fill = mix(CARD3, ACCENT, t);
    let track_fill = mix(track_fill, Color32::WHITE, 0.10 * hover_t);
    let track_fill = if enabled { track_fill } else { alpha(track_fill, 100) };
    p.rect_filled(track, Rounding::same(track_h / 2.0), track_fill);
    p.rect(track, Rounding::same(track_h / 2.0), Color32::TRANSPARENT, Stroke::new(1.0_f32, alpha(mix(BORDER_LIGHT, ACCENT, t), 130)));
    let knob_r = 9.5;
    let kx = track.left() + track_h / 2.0 + t * (track_w - track_h);
    p.circle_filled(Pos2::new(kx, track.center().y), knob_r, Color32::from_rgb(0xF4, 0xF8, 0xFF));
    focus_ring(ui, p, id, rect, 8.0, focused);
    clicked
}

// ============================================================ 列表滚动（触屏 / 鼠标拖动 + 惯性 + 滚动条拖动）

/// 各页面列表滚动 id（用于区分手势 / 惯性归属与焦点记录）
pub const SCROLL_FRIDGE: u32 = 1;
pub const SCROLL_MACRO: u32 = 2;
pub const SCROLL_PROCESS: u32 = 3;
pub const SCROLL_SETTINGS: u32 = 4;
pub const SCROLL_SAVES: u32 = 5;

struct ScrollGesture {
    id: u32,
    origin_y: f32,
    last_y: f32,
    last_t: Instant,
    moved: bool,
    vel: f32,
    suppress_click: bool,
}

struct ScrollInertia {
    id: u32,
    vel: f32,
    last_t: Instant,
}

struct ThumbDrag {
    id: u32,
    grab: f32,
    top: f32,
    height: f32,
    thumb_h: f32,
}

/// 列表滚动手势状态：各页面共用一份，按 scroll id 区分当前拖动 / 惯性归属。
pub struct ListScroll {
    gesture: Option<ScrollGesture>,
    inertia: Option<ScrollInertia>,
    thumb: Option<ThumbDrag>,
    block_click: Option<(u32, Instant)>,
    focus_seen: [u64; 8],
}

impl ListScroll {
    pub fn new() -> Self {
        Self {
            gesture: None,
            inertia: None,
            thumb: None,
            block_click: None,
            focus_seen: [u64::MAX; 8],
        }
    }

    pub fn is_animating(&self) -> bool {
        self.inertia.is_some() || self.thumb.is_some()
    }

    /// 拖动手势进行中 / 刚结束：屏蔽列表行点击，防止拖动松手误触。
    pub fn click_blocked(&self, id: u32) -> bool {
        if let Some(g) = &self.gesture {
            if g.id == id && (g.moved || g.suppress_click) {
                return true;
            }
        }
        if self.thumb.as_ref().map(|t| t.id == id).unwrap_or(false) {
            return true;
        }
        self.block_click
            .map(|(bid, at)| bid == id && at.elapsed() < Duration::from_millis(120))
            .unwrap_or(false)
    }

    /// 仅在焦点控件变化时返回 true（键盘 / 手柄移动焦点时把目标行滚入可见区域；
    /// 用户手动拖动列表后不会因为焦点仍在旧行而被拉回）。
    pub fn focus_changed(&mut self, id: u32, focus: Option<u64>) -> bool {
        let i = id as usize % self.focus_seen.len();
        let v = focus.unwrap_or(0);
        let changed = self.focus_seen[i] != v;
        self.focus_seen[i] = v;
        changed
    }

    pub fn cancel_for(&mut self, id: u32) {
        if self.gesture.as_ref().map(|g| g.id == id).unwrap_or(false) {
            self.gesture = None;
        }
        if self.thumb.as_ref().map(|t| t.id == id).unwrap_or(false) {
            self.thumb = None;
        }
        if self.inertia.as_ref().map(|i| i.id == id).unwrap_or(false) {
            self.inertia = None;
        }
        if self.block_click.map(|(bid, _)| bid == id).unwrap_or(false) {
            self.block_click = None;
        }
    }

    pub fn cancel_all(&mut self) {
        self.gesture = None;
        self.inertia = None;
        self.thumb = None;
        self.block_click = None;
    }
}

impl Default for ListScroll {
    fn default() -> Self {
        Self::new()
    }
}

/// 滚动条几何：返回 (可视轨道, 滑块, 最大滚动值)。
fn scrollbar_metrics(track: Rect, offset: f32, view_h: f32, total_h: f32) -> Option<(Rect, Rect, f32)> {
    if total_h <= view_h + 0.5 || track.height() <= 2.0 {
        return None;
    }
    let w = 5.0;
    let x = track.right() - w;
    let bar = Rect::from_min_max(Pos2::new(x, track.top()), Pos2::new(x + w, track.bottom()));
    let frac = (view_h / total_h).clamp(0.08, 1.0);
    let h = (track.height() * frac).max(24.0).min(track.height());
    let max_scroll = (total_h - view_h).max(1.0);
    let y = track.top() + (track.height() - h) * (offset / max_scroll).clamp(0.0, 1.0);
    let thumb = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + w, y + h));
    Some((bar, thumb, max_scroll))
}

/// 每帧在绘制列表行之前调用：处理滚轮、触屏 / 鼠标拖动、松手惯性、滚动条拖动。
/// 支持拖动阈值（8px）避免误触；惯性帧会主动请求 15ms 重绘直到停止。
#[allow(clippy::too_many_arguments)]
pub fn scroll_begin(
    ui: &Ui,
    st: &mut ListScroll,
    id: u32,
    viewport: Rect,
    track: Rect,
    offset: &mut f32,
    view_h: f32,
    total_h: f32,
    enabled: bool,
) {
    let now = Instant::now();
    let max_scroll = (total_h - view_h).max(0.0);
    *offset = offset.clamp(0.0, max_scroll);
    if !enabled || view_h <= 0.5 {
        st.cancel_for(id);
        return;
    }
    let (pressed, down, ptr_pos, wheel) = ui.ctx().input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.smooth_scroll_delta.y,
        )
    });

    // 1) 滚轮（指针在当前列表视口内时生效）
    if let Some(pos) = ptr_pos {
        if viewport.contains(pos) && wheel.abs() > 0.01 && max_scroll > 0.0 {
            if st.gesture.as_ref().map(|g| g.id != id).unwrap_or(true) {
                *offset = (*offset - wheel).clamp(0.0, max_scroll);
                if st.inertia.as_ref().map(|i| i.id == id).unwrap_or(false) {
                    st.inertia = None;
                }
            }
        }
    }

    // 2) 正在拖滚动条滑块
    if let Some(th) = &st.thumb {
        if th.id == id {
            if down {
                if let Some(p) = ptr_pos {
                    let max_top = (th.top + th.height - th.thumb_h).max(th.top);
                    let new_top = (p.y - th.grab).clamp(th.top, max_top);
                    let ratio = (new_top - th.top) / (th.height - th.thumb_h).max(1.0);
                    *offset = (ratio * max_scroll).clamp(0.0, max_scroll);
                }
                st.block_click = Some((id, now));
                return;
            }
            st.thumb = None;
            st.block_click = Some((id, now));
        }
    }

    // 3) 正在拖动列表（从视口内按住开始）
    if let Some(g) = &mut st.gesture {
        if g.id == id {
            if down {
                if let Some(p) = ptr_pos {
                    let dy = p.y - g.last_y;
                    let dt = now.duration_since(g.last_t).as_secs_f32().max(0.001);
                    g.last_y = p.y;
                    g.last_t = now;
                    if !g.moved && (p.y - g.origin_y).abs() >= 8.0 {
                        g.moved = true;
                    }
                    if g.moved && max_scroll > 0.0 {
                        *offset = (*offset - dy).clamp(0.0, max_scroll);
                        let inst = (-dy / dt).clamp(-5000.0, 5000.0);
                        g.vel = if g.vel == 0.0 {
                            inst
                        } else {
                            g.vel * 0.55 + inst * 0.45
                        };
                    } else if g.moved {
                        g.vel = 0.0;
                    }
                }
                if g.moved || g.suppress_click {
                    g.suppress_click = true;
                    st.block_click = Some((id, now));
                }
                return;
            }
            let moved = g.moved;
            let suppress = g.suppress_click;
            let vel = g.vel;
            st.gesture = None;
            if moved || suppress {
                st.block_click = Some((id, now));
            }
            if moved && vel.abs() > 40.0 && max_scroll > 0.0 {
                let can_move = (vel > 0.0 && *offset < max_scroll) || (vel < 0.0 && *offset > 0.0);
                if can_move {
                    st.inertia = Some(ScrollInertia {
                        id,
                        vel: vel.clamp(-5000.0, 5000.0),
                        last_t: now,
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(15));
                }
            }
            return;
        }
    }

    // 4) 松手惯性
    let mut had_inertia_here = false;
    if let Some(iner) = &mut st.inertia {
        if iner.id == id {
            had_inertia_here = true;
            if pressed {
                st.inertia = None;
            } else {
                let dt = now.duration_since(iner.last_t).as_secs_f32().clamp(0.0, 0.05);
                iner.last_t = now;
                let before = *offset;
                *offset = (*offset + iner.vel * dt).clamp(0.0, max_scroll);
                iner.vel *= (-4.2 * dt).exp();
                let hit_edge = (before <= 0.0 && iner.vel < 0.0) || (before >= max_scroll && iner.vel > 0.0);
                let tiny_move = dt > 0.0 && (*offset - before).abs() < 0.02;
                if hit_edge || tiny_move || iner.vel.abs() < 25.0 {
                    st.inertia = None;
                } else {
                    ui.ctx().request_repaint_after(Duration::from_millis(15));
                }
            }
        }
    }

    // 5) 新的按下：先判断滚动条（含 18px 宽的触控热区），再判断列表拖动
    if !pressed {
        return;
    }
    let Some(p) = ptr_pos else { return };
    if let Some((_bar, thumb, _max_s)) = scrollbar_metrics(track, *offset, view_h, total_h) {
        let hit_zone = Rect::from_min_max(
            Pos2::new(track.right() - 18.0, track.top() - 2.0),
            Pos2::new(track.right() + 4.0, track.bottom() + 2.0),
        );
        if hit_zone.contains(p) {
            let grab = if thumb.contains(p) {
                p.y - thumb.top()
            } else {
                thumb.height() * 0.5
            };
            let th = ThumbDrag {
                id,
                grab,
                top: track.top(),
                height: track.height(),
                thumb_h: thumb.height(),
            };
            if !thumb.contains(p) {
                let max_top = (th.top + th.height - th.thumb_h).max(th.top);
                let new_top = (p.y - th.grab).clamp(th.top, max_top);
                let ratio = (new_top - th.top) / (th.height - th.thumb_h).max(1.0);
                *offset = (ratio * max_scroll).clamp(0.0, max_scroll);
            }
            st.thumb = Some(th);
            st.gesture = None;
            st.inertia = None;
            st.block_click = Some((id, now));
            ui.ctx().request_repaint_after(Duration::from_millis(15));
            return;
        }
    }
    if viewport.contains(p) {
        st.gesture = Some(ScrollGesture {
            id,
            origin_y: p.y,
            last_y: p.y,
            last_t: now,
            moved: false,
            vel: 0.0,
            suppress_click: had_inertia_here,
        });
        st.thumb = None;
        st.inertia = None;
        if had_inertia_here {
            // 轻点只是为了让惯性滚动停下：这一下不当成行点击
            st.block_click = Some((id, now));
        } else {
            // 拖动松手后的 120ms 屏蔽只防“同一次手势的松手误触”；
            // 用户已经发起新的按下，说明是新的一次点击，不应被吞掉
            st.block_click = None;
        }
    }
}

/// 绘制滚动条（放在列表内容之后调用）；拖动滑块时加粗高亮。
pub fn scroll_draw(
    p: &Painter,
    st: &ListScroll,
    id: u32,
    track: Rect,
    offset: f32,
    view_h: f32,
    total_h: f32,
) {
    let Some((bar, thumb, _max_s)) = scrollbar_metrics(track, offset, view_h, total_h) else {
        return;
    };
    let active = st.thumb.as_ref().map(|t| t.id == id).unwrap_or(false);
    let w = if active { 7.0 } else { 5.0 };
    let x = track.right() - w;
    let bar = Rect::from_min_max(Pos2::new(x, bar.top()), Pos2::new(x + w, bar.bottom()));
    let thumb = Rect::from_min_max(
        Pos2::new(x, thumb.top()),
        Pos2::new(x + w, thumb.bottom()),
    );
    p.rect_filled(bar, Rounding::same(w / 2.0), alpha(BORDER, if active { 170 } else { 120 }));
    p.rect_filled(
        thumb,
        Rounding::same(w / 2.0),
        if active { ACCENT } else { alpha(ACCENT, 150) },
    );
}
