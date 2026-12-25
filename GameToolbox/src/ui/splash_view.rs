//! 启动提示动画（v4.8）：改为直接在主 eframe 窗口里用 egui 绘制，不再另开 Win32 分层窗口 / 后台线程。
//! 这样启动动画和主面板共用同一套 per-monitor DPI 缩放窗口与字体，150% / 200% 缩放下尺寸与位置都正确，
//! 且由 egui 主循环计时，到点由主窗口收回屏外，不会再出现「全屏且不消失」。
use crate::ui::theme::mix;
use egui::{Align2, Color32, FontFamily, FontId, Pos2, Rect, Rounding, Stroke, Ui};
use std::sync::Arc;

/// 卡片逻辑尺寸（与 v4.1 的 360×76 卡片一致，egui 会按 DPI 自动换算成物理像素）。
pub const WIDTH: f32 = 360.0;
pub const HEIGHT: f32 = 76.0;
/// 距屏幕右下角工作区的逻辑边距。
pub const MARGIN: f32 = 22.0;

pub const FADE_IN_MS: f32 = 220.0;
pub const HOLD_END_MS: f32 = 1680.0;
pub const TOTAL_MS: f32 = 2050.0;

fn fade(c: Color32, a: f32) -> Color32 {
    let a = (c.a() as f32 * a.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// 按已播放毫秒数绘制启动卡片（淡入 → 停留 → 淡出，底部红色进度条）。
pub fn draw(ui: &mut Ui, t_ms: f32) {
    let full = ui.max_rect();
    let p = ui.painter().clone();
    let alpha = if t_ms < FADE_IN_MS {
        t_ms / FADE_IN_MS
    } else if t_ms < HOLD_END_MS {
        1.0
    } else {
        ((TOTAL_MS - t_ms) / (TOTAL_MS - HOLD_END_MS)).clamp(0.0, 1.0)
    };
    if alpha <= 0.0 {
        return;
    }

    let red = Color32::from_rgb(0xFF, 0x2D, 0x3A);
    let white = Color32::from_rgb(0xF2, 0xF5, 0xF8);
    let grey = Color32::from_rgb(0x9A, 0xA1, 0xAB);

    // 圆角卡片底 + 细描边（v4.8 不透明窗口：淡入淡出用底色 → 卡片色的过渡表现）
    let card_bg = Color32::from_rgb(0x14, 0x16, 0x1B);
    let base_bg = Color32::from_rgb(0x0A, 0x0B, 0x0E);
    p.rect(
        full,
        Rounding::same(14.0),
        mix(base_bg, card_bg, alpha),
        Stroke::new(1.0, fade(Color32::from_rgb(0x3A, 0x3D, 0x44), alpha)),
    );

    // 左侧 ROG 红图标块 + 白色双斜杠标记
    let ic = 40.0;
    let ix = full.left() + 16.0;
    let iy = full.top() + (full.height() - ic) / 2.0;
    p.rect_filled(
        Rect::from_min_size(Pos2::new(ix, iy), egui::vec2(ic, ic)),
        Rounding::same(10.0),
        fade(red, alpha),
    );
    let mx = ix + 12.0;
    let my = iy + 10.0;
    p.rect_filled(
        Rect::from_min_size(Pos2::new(mx, my), egui::vec2(6.0, 20.0)),
        Rounding::ZERO,
        fade(white, alpha),
    );
    p.rect_filled(
        Rect::from_min_size(Pos2::new(mx + 11.0, my), egui::vec2(6.0, 13.0)),
        Rounding::ZERO,
        fade(white, alpha),
    );

    // 文案（固定字号，不乘主界面的 1.2× 全局字体缩放）
    let tx = ix + ic + 12.0;
    p.text(
        Pos2::new(tx, full.top() + 27.0),
        Align2::LEFT_CENTER,
        "掌机拓展工具箱 已启动",
        FontId::new(21.0, FontFamily::Name(Arc::from("bold"))),
        fade(white, alpha),
    );
    p.text(
        Pos2::new(tx, full.top() + 51.0),
        Align2::LEFT_CENTER,
        "已驻留系统托盘 · 点击图标展开右侧面板",
        FontId::new(11.0, FontFamily::Proportional),
        fade(grey, alpha),
    );

    // 底部红色进度条（内缩 16，避免方角盖住卡片圆角）
    let prog = (t_ms / TOTAL_MS).clamp(0.0, 1.0);
    let bar_l = full.left() + 16.0;
    let bar_r = full.right() - 16.0;
    let bar_t = full.bottom() - 8.0;
    let bar_b = bar_t + 3.0;
    p.rect_filled(
        Rect::from_min_max(Pos2::new(bar_l, bar_t), Pos2::new(bar_r, bar_b)),
        Rounding::same(1.5),
        fade(Color32::from_rgb(0x2A, 0x2D, 0x33), alpha),
    );
    let pw = (bar_r - bar_l) * prog;
    if pw > 0.5 {
        p.rect_filled(
            Rect::from_min_max(Pos2::new(bar_l, bar_t), Pos2::new(bar_l + pw, bar_b)),
            Rounding::same(1.5),
            fade(red, alpha),
        );
    }
}
