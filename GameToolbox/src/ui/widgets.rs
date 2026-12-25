//! 通用自绘控件：按钮 / 胶囊标签 / 开关 / 滚动条。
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
        BtnKind::Primary => (BLUE, Color32::from_rgb(0xF7, 0xFA, 0xFF), Color32::TRANSPARENT),
        BtnKind::Success => (GREEN, Color32::from_rgb(0x05, 0x14, 0x0E), Color32::TRANSPARENT),
        BtnKind::Purple => (PURPLE, Color32::from_rgb(0x0D, 0x0A, 0x1F), Color32::TRANSPARENT),
        BtnKind::Soft => (CARD2, TEXT, BORDER_LIGHT),
        BtnKind::Ghost => (CARD, TEXT, BORDER),
        BtnKind::Amber => (AMBER, Color32::from_rgb(0x1B, 0x12, 0x02), Color32::TRANSPARENT),
    };
    let fill = match kind {
        BtnKind::Soft | BtnKind::Ghost => {
            if hovered {
                CARD3
            } else {
                base_fill
            }
        }
        _ => {
            if hovered {
                mix(base_fill, Color32::WHITE, 0.14)
            } else {
                base_fill
            }
        }
    };
    let (fill, fg, border) = if enabled {
        (fill, fg, border)
    } else {
        (alpha(fill, 70), alpha(fg, 110), alpha(border, 90))
    };
    let radius = 10.0;
    p.rect(rect, Rounding::same(radius), fill, Stroke::new(1.0_f32, border));

    let font = theme::bold(14.0);
    let label_galley = p.layout_no_wrap(label.to_string(), font.clone(), fg);
    let tw = label_galley.size().x;
    let th = label_galley.size().y;
    let icon_sz = if icon.is_some() { 9.0 } else { 0.0 };
    let gap = if icon.is_some() { 7.0 } else { 0.0 };
    let total = icon_sz * 2.0 + gap + tw;
    let start_x = rect.center().x - total / 2.0;
    let cy = rect.center().y;
    if let Some(ic) = icon {
        draw_icon(p, ic, Pos2::new(start_x + icon_sz, cy), icon_sz, fg, 1.8);
    }
    p.text(
        Pos2::new(start_x + icon_sz * 2.0 + gap, cy - th / 2.0 + 0.5),
        Align2::LEFT_TOP,
        label,
        font,
        fg,
    );

    focus_ring(ui, p, id, rect, radius, focused);
    clicked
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
    let w = g.size().x + 18.0;
    let h = g.size().y + 7.0;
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
    let t = ui
        .ctx()
        .animate_bool_with_time(Id::new(("toggle_anim", id)), on, 0.12);
    let track_w = 48.0;
    let track_h = 26.0;
    let track = Rect::from_center_size(rect.center(), egui::vec2(track_w, track_h));
    let track_fill = mix(CARD3, BLUE, t);
    let track_fill = if hovered { mix(track_fill, Color32::WHITE, 0.08) } else { track_fill };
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
        Pos2::new(track.right(), track.bottom()),
    );
    p.rect_filled(bar, Rounding::same(w / 2.0), alpha(BORDER, 120));
    let frac = (view_h / total_h).clamp(0.08, 1.0);
    let h = (track.height() * frac).max(24.0);
    let max_scroll = (total_h - view_h).max(1.0);
    let y = track.top() + (track.height() - h) * (offset / max_scroll).clamp(0.0, 1.0);
    let thumb = Rect::from_min_max(Pos2::new(x, y), Pos2::new(track.right(), y + h));
    p.rect_filled(thumb, Rounding::same(w / 2.0), alpha(FOCUS_BORDER, 150));
}