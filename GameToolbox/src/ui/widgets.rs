//! 通用自绘控件：按钮 / 磁贴 / 滑条 / 胶囊标签 / 开关 / 滚动条（ROG Command Center 风格）。
use super::theme::{self, *};
use egui::{Align2, Color32, Id, Painter, Pos2, Rect, Rounding, Sense, Stroke, Ui};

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

    let (base_fill, fg, border) = match kind {
        BtnKind::Primary => (ROG_RED, Color32::from_rgb(0xFF, 0xF6, 0xF7), Color32::TRANSPARENT),
        BtnKind::Success => (GREEN, Color32::from_rgb(0x05, 0x14, 0x0E), Color32::TRANSPARENT),
        BtnKind::Purple => (PURPLE, Color32::from_rgb(0x0D, 0x0A, 0x1F), Color32::TRANSPARENT),
        BtnKind::Soft => (CARD3, TEXT, BORDER_LIGHT),
        BtnKind::Ghost => (CARD2, TEXT, BORDER),
        BtnKind::Amber => (AMBER, Color32::from_rgb(0x1B, 0x12, 0x02), Color32::TRANSPARENT),
        BtnKind::Danger => (
            mix(CARD2, ROG_RED, 0.28),
            Color32::from_rgb(0xFF, 0xF1, 0xF2),
            alpha(ROG_RED, 175),
        ),
    };
    let hover_t = anim_bool(ui.ctx(), Id::new(("btn_hover", id)), hovered, 0.10);
    let press_t = anim_bool(
        ui.ctx(),
        Id::new(("btn_press", id)),
        enabled && resp.is_pointer_button_down_on(),
        0.07,
    );
    // 按下时轻微内缩 + 悬停颜色渐变：纯几何 / 混色，开销忽略不计
    let dr = rect.shrink(press_t * 1.1);
    let fill = match kind {
        BtnKind::Soft | BtnKind::Ghost => mix(base_fill, CARD_HOVER, hover_t),
        _ => mix(base_fill, Color32::WHITE, 0.14 * hover_t),
    };
    let (fill, fg, border) = if enabled {
        (fill, fg, border)
    } else {
        (alpha(fill, 70), alpha(fg, 110), alpha(border, 90))
    };
    let radius = 9.0;
    p.rect(dr, Rounding::same(radius), fill, Stroke::new(1.0_f32, border));

    let font = theme::bold(14.0);
    let label_galley = p.layout_no_wrap(label.to_string(), font.clone(), fg);
    let tw = label_galley.size().x;
    let th = label_galley.size().y;
    let icon_sz = if icon.is_some() { 10.5 } else { 0.0 };
    let gap = if icon.is_some() { 8.0 } else { 0.0 };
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

/// Command Center 风格功能磁贴：图标居中 + 标题 +（可选）副标题；active 时用 accent 色描边高亮。
/// 返回是否被点击。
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
    let base = mix(mix(CARD2, CARD_HOVER, hover_t), accent, 0.10 * active_t);
    let (fill, border) = if enabled {
        let b_hover = mix(BORDER, BORDER_LIGHT, hover_t.max(active_t * 0.6));
        (base, alpha(mix(b_hover, accent, active_t), 190))
    } else {
        (alpha(CARD2, 120), alpha(BORDER, 120))
    };
    let radius = 9.0;
    p.rect(dr, Rounding::same(radius), fill, Stroke::new(1.0_f32, border));
    if active_t > 0.01 {
        // 底部强调条（随激活状态展开）
        let bw = (dr.width() - 28.0) * (0.35 + 0.65 * active_t);
        let bar = Rect::from_min_size(
            Pos2::new(dr.center().x - bw / 2.0, dr.bottom() - 3.0),
            egui::vec2(bw, 3.0),
        );
        p.rect_filled(bar, Rounding::same(1.5), alpha(accent, (255.0 * active_t) as u8));
    }

    let ic_color = if !enabled {
        alpha(TEXT3, 140)
    } else {
        mix(mix(TEXT2, TEXT, hover_t), accent, active_t)
    };
    let label_color = if enabled { TEXT } else { alpha(TEXT2, 120) };
    let sub_color = if enabled { TEXT3 } else { alpha(TEXT3, 120) };
    let icon_size = if dr.height() >= 88.0 { 16.5 } else { 13.5 };
    let cx = dr.center().x;
    let has_sub = sub.is_some();
    let icon_cy = if has_sub {
        dr.top() + dr.height() * 0.34
    } else {
        dr.top() + dr.height() * 0.40
    };
    draw_icon(p, icon, Pos2::new(cx, icon_cy), icon_size, ic_color, 2.1);
    let label_y = dr.top() + dr.height() * if has_sub { 0.64 } else { 0.72 };
    p.text(Pos2::new(cx, label_y), Align2::CENTER_CENTER, label, bold(13.5), label_color);
    if let Some(s) = sub {
        text_elided(
            p,
            Pos2::new(cx, label_y + 23.0),
            Align2::CENTER_CENTER,
            s,
            prop(10.5),
            sub_color,
            rect.width() - 14.0,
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
        Pos2::new(rect.left() + 2.0, cy - 3.0),
        Pos2::new(rect.right() - 2.0, cy + 3.0),
    );
    p.rect_filled(track, Rounding::same(3.0), CARD3);
    let fill = Rect::from_min_max(track.min, Pos2::new(track.left() + track.width() * t, track.bottom()));
    p.rect_filled(fill, Rounding::same(3.0), if enabled { accent } else { alpha(accent, 110) });
    // 刻度点
    for i in 0..=10 {
        let x = rect.left() + 2.0 + (rect.width() - 4.0) * i as f32 / 10.0;
        p.circle_filled(Pos2::new(x, cy), 1.2, alpha(TEXT3, 110));
    }
    let kx = rect.left() + 2.0 + (rect.width() - 4.0) * t;
    let hovered = enabled && (resp.hovered() || resp.dragged());
    let r = if hovered { 11.0 } else { 9.0 };
    p.circle_filled(Pos2::new(kx, cy), r + 3.0, alpha(accent, 70));
    p.circle_filled(Pos2::new(kx, cy), r, Color32::from_rgb(0xF5, 0xF8, 0xFC));
    p.circle_stroke(Pos2::new(kx, cy), r, Stroke::new(1.5_f32, accent));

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
    let track_fill = mix(CARD3, ROG_RED, t);
    let track_fill = mix(track_fill, Color32::WHITE, 0.08 * hover_t);
    let track_fill = if enabled { track_fill } else { alpha(track_fill, 110) };
    p.rect_filled(track, Rounding::same(track_h / 2.0), track_fill);
    let knob_r = 10.0;
    let kx = track.left() + track_h / 2.0 + t * (track_w - track_h);
    p.circle_filled(Pos2::new(kx, track.center().y), knob_r, Color32::from_rgb(0xF4, 0xF8, 0xFF));
    focus_ring(ui, p, id, rect, 8.0, focused);
    clicked
}

/// 细滚动条（右侧），仅作视觉提示，不处理交互。
pub fn scrollbar(p: &Painter, track: Rect, offset: f32, view_h: f32, total_h: f32) {
    if total_h <= view_h + 0.5 {
        return;
    }
    let w = 5.0;
    let x = track.right() - w;
    let bar = Rect::from_min_max(
        Pos2::new(x, track.top()),
        Pos2::new(x + w, track.bottom()),
    );
    p.rect_filled(bar, Rounding::same(w / 2.0), alpha(BORDER, 120));
    let frac = (view_h / total_h).clamp(0.08, 1.0);
    let h = (track.height() * frac).max(24.0);
    let max_scroll = (total_h - view_h).max(1.0);
    let y = track.top() + (track.height() - h) * (offset / max_scroll).clamp(0.0, 1.0);
    let thumb = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + w, y + h));
    p.rect_filled(thumb, Rounding::same(w / 2.0), alpha(FOCUS_BORDER, 170));
}