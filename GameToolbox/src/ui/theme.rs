//! 视觉主题（配色 / 字体 / 自绘图标）与几何焦点导航（手柄 / 方向键）。
use egui::{
    Align2, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Id, Painter, Pos2,
    Rect, Rounding, Shape, Stroke,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

// ---------------- 配色（ROG Ally Command Center 风格：深黑底 + ROG 红点缀 + 冷青高亮） ----------------
pub const BG: Color32 = Color32::from_rgb(0x0A, 0x0B, 0x0E);
pub const BG_TOP: Color32 = Color32::from_rgb(0x17, 0x1A, 0x21);
pub const SIDEBAR_BG: Color32 = Color32::from_rgb(0x0D, 0x0F, 0x13);
pub const TITLEBAR_BG: Color32 = Color32::from_rgb(0x0C, 0x0E, 0x12);
// 卡片 / 边框 / 状态底色带半透明（预乘 sRGBA）：在毛玻璃背景上透出系统模糊，关闭毛玻璃时叠在纯色底上几乎无差别。
pub const CARD: Color32 = Color32::from_rgba_premultiplied(0x0D, 0x10, 0x14, 150);
pub const CARD_HOVER: Color32 = Color32::from_rgba_premultiplied(0x16, 0x19, 0x20, 166);
pub const CARD2: Color32 = Color32::from_rgba_premultiplied(0x12, 0x15, 0x1B, 152);
pub const CARD3: Color32 = Color32::from_rgba_premultiplied(0x1D, 0x22, 0x2A, 172);
pub const BORDER: Color32 = Color32::from_rgba_premultiplied(0x21, 0x26, 0x2F, 205);
pub const BORDER_LIGHT: Color32 = Color32::from_rgba_premultiplied(0x33, 0x3A, 0x47, 230);
pub const FOCUS_BORDER: Color32 = Color32::from_rgb(0x9B, 0xDC, 0xFF);

pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF5, 0xF9);
pub const TEXT2: Color32 = Color32::from_rgb(0xA3, 0xAA, 0xB6);
pub const TEXT3: Color32 = Color32::from_rgb(0x6B, 0x72, 0x80);

pub const BLUE: Color32 = Color32::from_rgb(0x35, 0xB6, 0xFF);
pub const BLUE_SOFT: Color32 = Color32::from_rgba_premultiplied(0x13, 0x38, 0x4C, 220);
pub const BLUE_BG: Color32 = Color32::from_rgba_premultiplied(0x0D, 0x26, 0x34, 205);
pub const GREEN: Color32 = Color32::from_rgb(0x35, 0xD0, 0x7F);
pub const GREEN_BG: Color32 = Color32::from_rgba_premultiplied(0x0C, 0x2D, 0x20, 205);
pub const PURPLE: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);
pub const PURPLE_BG: Color32 = Color32::from_rgba_premultiplied(0x21, 0x18, 0x3E, 205);
pub const AMBER: Color32 = Color32::from_rgb(0xF5, 0xB9, 0x42);
pub const AMBER_BG: Color32 = Color32::from_rgba_premultiplied(0x32, 0x25, 0x0D, 205);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x5E);
pub const RED_BG: Color32 = Color32::from_rgba_premultiplied(0x35, 0x10, 0x17, 205);
pub const ROG_RED: Color32 = Color32::from_rgb(0xE6, 0x24, 0x3C);
pub const ROG_RED_BG: Color32 = Color32::from_rgba_premultiplied(0x34, 0x0D, 0x15, 205);

/// 调整透明度（保持原色）。Color32 内部是预乘 sRGBA，半透明色需先反预乘再重新预乘。
pub fn alpha(c: Color32, a: u8) -> Color32 {
    if c.a() == 255 {
        return Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
    }
    if a == 0 {
        return Color32::TRANSPARENT;
    }
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// 在两色之间插值（含 alpha；不透明色走快速路径）。
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    if a.a() == 255 && b.a() == 255 {
        return Color32::from_rgb(
            (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
            (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
            (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
        );
    }
    let [ar, ag, ab, aa] = a.to_srgba_unmultiplied();
    let [br, bg, bb, ba] = b.to_srgba_unmultiplied();
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(l(ar, br), l(ag, bg), l(ab, bb), l(aa, ba))
}

// ---------------- 毛玻璃（原生 DWM Acrylic） ----------------
/// 面板背景不透明度（0..1000，1.0 = 完全不透明）；由设置页「透明度」实时调节。
static GLASS_ENABLED: AtomicBool = AtomicBool::new(true);
static GLASS_OPACITY: AtomicU32 = AtomicU32::new(650);

pub fn set_glass(enabled: bool, opacity: f32) {
    GLASS_ENABLED.store(enabled, Ordering::Relaxed);
    GLASS_OPACITY.store((opacity.clamp(0.0, 1.0) * 1000.0).round() as u32, Ordering::Relaxed);
}

pub fn glass_enabled() -> bool {
    GLASS_ENABLED.load(Ordering::Relaxed)
}

pub fn glass_opacity() -> f32 {
    GLASS_OPACITY.load(Ordering::Relaxed) as f32 / 1000.0
}

/// 底部导航条底色：毛玻璃开启时略带透明，关闭时纯色。
pub fn nav_bg() -> Color32 {
    let base = Color32::from_rgb(0x0B, 0x0D, 0x10);
    if glass_enabled() {
        let a = (150.0 + 80.0 * glass_opacity()).round().clamp(0.0, 255.0) as u8;
        alpha(base, a)
    } else {
        base
    }
}

/// 面板背景：上浅下深的深色渐变 + 左上角极淡的 ROG 红光晕。
/// 毛玻璃开启时整块背景带透明度（透出 DWM 原生 Acrylic 模糊）；关闭时完全不透明。
pub fn panel_background(p: &Painter, rect: Rect) {
    use egui::epaint::{Vertex, WHITE_UV};
    let a = if glass_enabled() {
        (glass_opacity() * 255.0).round().clamp(0.0, 255.0) as u8
    } else {
        255
    };
    let top = alpha(BG_TOP, a);
    let bottom = alpha(BG, a);
    let mut mesh = egui::Mesh::default();
    let i0 = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: top });
    mesh.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: top });
    mesh.vertices.push(Vertex { pos: rect.left_bottom(), uv: WHITE_UV, color: bottom });
    mesh.vertices.push(Vertex { pos: rect.right_bottom(), uv: WHITE_UV, color: bottom });
    mesh.indices.extend_from_slice(&[i0, i0 + 1, i0 + 2, i0 + 1, i0 + 3, i0 + 2]);
    p.add(Shape::mesh(mesh));
    // 顶部 ROG 红色光晕（几层同心低透明度圆叠出柔和过渡，无模糊特效）
    let c = Pos2::new(rect.left() + 34.0, rect.top() + 2.0);
    p.circle_filled(c, 210.0, alpha(ROG_RED, 7));
    p.circle_filled(c, 150.0, alpha(ROG_RED, 8));
    p.circle_filled(c, 90.0, alpha(ROG_RED, 10));
    // 左侧玻璃边缘高光细线，让面板与背后的游戏画面分界更干净
    if glass_enabled() {
        p.line_segment(
            [Pos2::new(rect.left() + 0.5, rect.top()), Pos2::new(rect.left() + 0.5, rect.bottom())],
            Stroke::new(1.0_f32, alpha(BORDER_LIGHT, 130)),
        );
    }
}

/// 顶部细分隔线（ROG 控制中心卡片分隔）。
pub fn hairline(p: &Painter, x0: f32, x1: f32, y: f32) {
    p.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], Stroke::new(1.0_f32, alpha(BORDER, 200)));
}

// ---------------- 字体 ----------------

/// 全局字体放大系数（v4.3）：掌机小屏上原始字号偏小，统一放大到 1.2×；
/// 所有字号都走 `prop` / `bold`，因此各页面的布局数值按「基准字号 × 1.2」预留空间即可。
pub const FONT_SCALE: f32 = 1.2;

/// 动画总开关（设置页同步）：关闭后 hover / 切换 / 弹窗 / 显隐全部瞬间完成，进一步降低占用。
static ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_animations(on: bool) {
    ANIMATIONS_ENABLED.store(on, Ordering::Relaxed);
}

pub fn animations_enabled() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}

/// 带开关的 bool 动画：关闭动画时直接返回目标值，不申请重绘。
pub fn anim_bool(ctx: &Context, id: Id, target: bool, secs: f32) -> f32 {
    if animations_enabled() {
        ctx.animate_bool_with_time(id, target, secs)
    } else if target {
        1.0
    } else {
        0.0
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x)
}

pub fn ease_in_out(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

pub fn prop(size: f32) -> FontId {
    FontId::new(size * FONT_SCALE, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size * FONT_SCALE, FontFamily::Name(Arc::from("bold")))
}

/// 从系统字体目录加载微软雅黑常规 + 粗体，挂到 Proportional 与自定义 "bold" 家族。
pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let font_dir = format!("{}\\Fonts", win_dir);
    let regular = std::fs::read(format!("{}\\msyh.ttc", font_dir))
        .or_else(|_| std::fs::read(format!("{}\\msyh.ttf", font_dir)))
        .or_else(|_| std::fs::read(format!("{}\\simhei.ttf", font_dir)))
        .ok();
    let bold_bytes = std::fs::read(format!("{}\\msyhbd.ttc", font_dir))
        .or_else(|_| std::fs::read(format!("{}\\msyhbd.ttf", font_dir)))
        .ok();

    let fallback: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let has_reg = if let Some(bytes) = regular {
        let mut fd = FontData::from_owned(bytes);
        fd.index = 0;
        fonts.font_data.insert("yahei".to_owned(), fd);
        true
    } else {
        false
    };
    let has_bold = if let Some(bytes) = bold_bytes {
        let mut fd = FontData::from_owned(bytes);
        fd.index = 0;
        fonts.font_data.insert("yahei_bold".to_owned(), fd);
        true
    } else {
        false
    };

    if has_reg {
        let mut fam = vec!["yahei".to_owned()];
        fam.extend(fallback.clone());
        fonts.families.insert(FontFamily::Proportional, fam);
        let mut bfam = Vec::new();
        if has_bold {
            bfam.push("yahei_bold".to_owned());
        }
        bfam.push("yahei".to_owned());
        bfam.extend(fallback);
        fonts
            .families
            .insert(FontFamily::Name(Arc::from("bold")), bfam);
    }
    ctx.set_fonts(fonts);

    ctx.style_mut(|style| {
        use egui::{TextStyle, Visuals};
        let mut v = Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = Color32::TRANSPARENT;
        v.selection.bg_fill = alpha(BLUE, 110);
        v.selection.stroke = Stroke::new(1.0_f32, FOCUS_BORDER);
        v.widgets.noninteractive.bg_stroke = Stroke::NONE;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.active.bg_stroke = Stroke::NONE;
        style.visuals = v;
        style.text_styles.insert(TextStyle::Body, prop(15.0));
        style.text_styles.insert(TextStyle::Button, prop(15.0));
        style.text_styles.insert(TextStyle::Small, prop(12.0));
        style.spacing.item_spacing = egui::vec2(0.0, 0.0);
        style.spacing.button_padding = egui::vec2(0.0, 0.0);
    });
}

// ---------------- 文本 ----------------

pub fn text(p: &Painter, anchor: Pos2, align: Align2, s: &str, font: FontId, color: Color32) {
    p.text(anchor, align, s, font, color);
}

/// 超宽时截断并加省略号。
pub fn elide(p: &Painter, s: &str, font: FontId, max_w: f32) -> String {
    if max_w <= 8.0 {
        return String::new();
    }
    let w = p
        .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
        .size()
        .x;
    if w <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String = chars[..mid].iter().collect::<String>() + "…";
        let cw = p
            .layout_no_wrap(cand, font.clone(), Color32::WHITE)
            .size()
            .x;
        if cw <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

pub fn text_elided(
    p: &Painter,
    anchor: Pos2,
    align: Align2,
    s: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) {
    let e = elide(p, s, font.clone(), max_w);
    p.text(anchor, align, e, font, color);
}

/// 自动换行的多行文本，返回绘制高度。
pub fn text_wrapped(p: &Painter, pos: Pos2, s: &str, font: FontId, color: Color32, max_w: f32) -> f32 {
    let galley = p.layout(s.to_string(), font, color, max_w);
    let h = galley.size().y;
    p.galley(pos, galley, color);
    h
}

// ---------------- 焦点环 ----------------

/// 焦点视觉：外侧柔光环 + 内侧亮描边（不使用任何模糊特效，纯两个圆角矩形描边）。
pub fn focus_ring(ui: &egui::Ui, p: &Painter, id: u64, rect: Rect, radius: f32, focused: bool) {
    let t = anim_bool(ui.ctx(), Id::new(("focus_anim", id)), focused, 0.07);
    if t <= 0.01 {
        return;
    }
    let a = (t * 255.0) as u8;
    p.rect_stroke(
        rect.expand(2.5),
        Rounding::same(radius + 2.5),
        Stroke::new(3.0_f32, alpha(BLUE, (a as f32 * 0.28) as u8)),
    );
    p.rect_stroke(
        rect,
        Rounding::same(radius),
        Stroke::new(1.6_f32, alpha(FOCUS_BORDER, a)),
    );
}

// ---------------- 自绘图标（不用字体图标，任何机器渲染一致） ----------------

fn arc(center: Pos2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let a = a0 + (a1 - a0) * (i as f32 / n as f32);
        pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
    pts
}

pub fn draw_icon(p: &Painter, name: &str, c: Pos2, s: f32, color: Color32, w: f32) {
    let u = s;
    let st = Stroke::new(w, color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * u, c.y + y * u);
    let line = |pts: Vec<Pos2>| {
        p.add(Shape::line(pts, st));
    };
    match name {
        "home" => {
            line(vec![pt(-0.88, -0.05), pt(0.0, -0.88), pt(0.88, -0.05)]);
            line(vec![
                pt(-0.62, -0.03),
                pt(-0.62, 0.78),
                pt(0.62, 0.78),
                pt(0.62, -0.03),
            ]);
            line(vec![pt(-0.16, 0.78), pt(-0.16, 0.3), pt(0.16, 0.3), pt(0.16, 0.78)]);
        }
        "snow" => {
            for k in 0..3 {
                let a = std::f32::consts::PI * (k as f32) / 3.0;
                let (sx, sy) = (a.cos(), -a.sin());
                let (px, py) = (-sy, sx);
                let len = 0.92;
                let a1 = pt(-sx * len, -sy * len);
                let b1 = pt(sx * len, sy * len);
                p.line_segment([a1, b1], st);
                for sign in [-1.0f32, 1.0] {
                    let tip = pt(sign * sx * len, sign * sy * len);
                    let base = pt(sign * sx * len * 0.62, sign * sy * len * 0.62);
                    let branch = 0.26;
                    p.line_segment(
                        [base, Pos2::new(base.x - sx * sign * branch + px * branch, base.y - sy * sign * branch + py * branch)],
                        st,
                    );
                    p.line_segment(
                        [base, Pos2::new(base.x - sx * sign * branch - px * branch, base.y - sy * sign * branch - py * branch)],
                        st,
                    );
                    let _ = tip;
                }
            }
            p.circle_filled(c, w * 0.8, color);
        }
        "gauge" => {
            let cc = pt(0.0, 0.30);
            p.add(Shape::line(arc(cc, 0.86 * u, std::f32::consts::PI, 2.0 * std::f32::consts::PI, 20), st));
            p.line_segment([cc, pt(0.42, -0.36)], st);
            p.circle_filled(cc, w * 1.05, color);
            p.line_segment([pt(-0.55, 0.62), pt(0.55, 0.62)], Stroke::new(w * 0.8, alpha(color, 180)));
        }
        "gear" => {
            p.circle_stroke(c, 0.52 * u, st);
            p.circle_stroke(c, 0.18 * u, Stroke::new(w * 0.85, color));
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::PI / 4.0;
                let (dx, dy) = (a.cos(), a.sin());
                p.line_segment([pt(dx * 0.56, dy * 0.56), pt(dx * 0.88, dy * 0.88)], st);
            }
        }
        "gamepad" => {
            let body = Rect::from_min_max(pt(-0.98, -0.52), pt(0.98, 0.54));
            p.rect_stroke(body, Rounding::same(0.42 * u), st);
            p.line_segment([pt(-0.62, -0.02), pt(-0.26, -0.02)], st);
            p.line_segment([pt(-0.44, -0.22), pt(-0.44, 0.18)], st);
            p.circle_filled(pt(0.36, -0.13), 0.085 * u, color);
            p.circle_filled(pt(0.60, 0.13), 0.085 * u, color);
            // 两侧握把斜线
            p.line_segment([pt(-0.78, 0.42), pt(-0.62, 0.78)], st);
            p.line_segment([pt(0.78, 0.42), pt(0.62, 0.78)], st);
        }
        "refresh" => {
            let a0 = -0.35 * std::f32::consts::PI;
            let a1 = 1.30 * std::f32::consts::PI;
            let pts = arc(c, 0.72 * u, a0, a1, 24);
            let end = *pts.last().unwrap();
            p.add(Shape::line(pts, st));
            let (dx, dy) = (-(end.x - c.x) / (0.72 * u), -(end.y - c.y) / (0.72 * u)); // 反径向
            let ang = 0.55f32;
            for sign in [-1.0f32, 1.0] {
                let (rx, ry) = (
                    dx * ang.cos() - dy * ang.sin() * sign,
                    dx * ang.sin() * sign + dy * ang.cos(),
                );
                p.line_segment([end, Pos2::new(end.x + rx * 0.36 * u, end.y + ry * 0.36 * u)], st);
            }
        }
        "lock" => {
            let body = Rect::from_min_max(pt(-0.62, -0.08), pt(0.62, 0.86));
            p.rect_stroke(body, Rounding::same(0.2 * u), st);
            let cc = pt(0.0, -0.08);
            let pts = arc(cc, 0.36 * u, std::f32::consts::PI, 2.0 * std::f32::consts::PI, 14);
            p.add(Shape::line(pts, st));
            p.line_segment([pt(-0.36, -0.08), pt(-0.36, 0.0)], st);
            p.line_segment([pt(0.36, -0.08), pt(0.36, 0.0)], st);
            p.circle_filled(pt(0.0, 0.36), 0.11 * u, color);
            p.line_segment([pt(0.0, 0.38), pt(0.0, 0.58)], Stroke::new(w, color));
        }
        "unlock" => {
            let body = Rect::from_min_max(pt(-0.62, -0.02), pt(0.62, 0.88));
            p.rect_stroke(body, Rounding::same(0.2 * u), st);
            let pts = arc(pt(0.12, -0.02), 0.36 * u, std::f32::consts::PI * 1.15, std::f32::consts::PI * 2.0, 14);
            p.add(Shape::line(pts, st));
            p.line_segment([pt(0.48, -0.02), pt(0.48, 0.04)], st);
            p.circle_filled(pt(0.0, 0.42), 0.11 * u, color);
        }
        "play" => {
            p.add(Shape::convex_polygon(
                vec![pt(-0.42, -0.66), pt(-0.42, 0.66), pt(0.7, 0.0)],
                color,
                Stroke::NONE,
            ));
        }
        "stop" => {
            p.rect_filled(
                Rect::from_min_max(pt(-0.52, -0.52), pt(0.52, 0.52)),
                Rounding::same(0.16 * u),
                color,
            );
        }
        "chevron_down" => line(vec![pt(-0.5, -0.24), pt(0.0, 0.26), pt(0.5, -0.24)]),
        "chevron_up" => line(vec![pt(-0.5, 0.24), pt(0.0, -0.26), pt(0.5, 0.24)]),
        "chevron_right" => line(vec![pt(-0.24, -0.5), pt(0.26, 0.0), pt(-0.24, 0.5)]),
        "chevron_left" => line(vec![pt(0.24, -0.5), pt(-0.26, 0.0), pt(0.24, 0.5)]),
        "plus" => {
            p.line_segment([pt(-0.55, 0.0), pt(0.55, 0.0)], st);
            p.line_segment([pt(0.0, -0.55), pt(0.0, 0.55)], st);
        }
        "minus" => { p.line_segment([pt(-0.55, 0.0), pt(0.55, 0.0)], st); }
        "folder" => {
            line(vec![
                pt(-0.86, -0.54),
                pt(-0.86, 0.62),
                pt(0.86, 0.62),
                pt(0.86, -0.34),
                pt(-0.12, -0.34),
                pt(-0.34, -0.54),
                pt(-0.86, -0.54),
            ]);
        }
        "power" => {
            let pts = arc(c, 0.72 * u, -std::f32::consts::PI / 2.0 + 0.62, 1.5 * std::f32::consts::PI - 0.62, 22);
            p.add(Shape::line(pts, st));
            p.line_segment([pt(0.0, -0.95), pt(0.0, -0.18)], st);
        }
        "search" => {
            let cc = pt(-0.14, -0.14);
            p.circle_stroke(cc, 0.52 * u, st);
            p.line_segment([pt(0.24, 0.24), pt(0.82, 0.82)], st);
        }
        "info" => {
            p.circle_stroke(c, 0.86 * u, st);
            p.circle_filled(pt(0.0, -0.42), w * 1.1, color);
            p.line_segment([pt(0.0, -0.12), pt(0.0, 0.46)], st);
        }
        "check" => line(vec![pt(-0.72, 0.06), pt(-0.2, 0.56), pt(0.76, -0.5)]),
        "window" => {
            let r = Rect::from_min_max(pt(-0.8, -0.66), pt(0.8, 0.66));
            p.rect_stroke(r, Rounding::same(0.14 * u), st);
            p.line_segment([pt(-0.8, -0.28), pt(0.8, -0.28)], st);
            p.circle_filled(pt(-0.5, -0.47), w * 0.8, color);
            p.circle_filled(pt(-0.22, -0.47), w * 0.8, color);
        }
        "clock" => {
            p.circle_stroke(c, 0.82 * u, st);
            p.line_segment([pt(0.0, -0.45), pt(0.0, 0.02)], st);
            p.line_segment([pt(0.0, 0.02), pt(0.34, 0.22)], st);
        }
        "bolt" => {
            p.add(Shape::convex_polygon(
                vec![
                    pt(0.28, -0.9),
                    pt(-0.55, 0.1),
                    pt(-0.06, 0.1),
                    pt(-0.3, 0.9),
                    pt(0.58, -0.2),
                    pt(0.08, -0.2),
                ],
                color,
                Stroke::NONE,
            ));
        }
        "rog" => {
            // ROG 之眼风格徽标：斜切眼形轮廓 + 中心瞳孔
            line(vec![pt(-0.92, -0.18), pt(0.02, -0.82), pt(0.92, -0.22), pt(0.28, 0.06)]);
            line(vec![pt(0.92, -0.22), pt(0.22, 0.78), pt(-0.14, 0.12), pt(-0.92, -0.18)]);
            p.circle_filled(pt(0.08, -0.2), 0.16 * u, color);
        }
        "exit" => {
            line(vec![pt(-0.62, -0.62), pt(-0.62, 0.62)]);
            line(vec![pt(0.62, -0.62), pt(0.62, 0.62)]);
            line(vec![pt(-0.62, 0.0), pt(0.62, 0.0)]);
            line(vec![pt(0.2, -0.42), pt(0.62, 0.0), pt(0.2, 0.42)]);
        }
        "tune" => {
            line(vec![pt(-0.8, -0.45), pt(0.8, -0.45)]);
            line(vec![pt(-0.8, 0.0), pt(0.8, 0.0)]);
            line(vec![pt(-0.8, 0.45), pt(0.8, 0.45)]);
            p.circle_filled(pt(-0.25, -0.45), 0.17 * u, color);
            p.circle_filled(pt(0.3, 0.0), 0.17 * u, color);
            p.circle_filled(pt(-0.05, 0.45), 0.17 * u, color);
        }
        "close" => {
            p.line_segment([pt(-0.42, -0.42), pt(0.42, 0.42)], st);
            p.line_segment([pt(0.42, -0.42), pt(-0.42, 0.42)], st);
        }
        "min" => { p.line_segment([pt(-0.45, 0.0), pt(0.45, 0.0)], st); }
        "max" => {
            let r = Rect::from_min_max(pt(-0.4, -0.4), pt(0.4, 0.4));
            p.rect_stroke(r, Rounding::same(0.08 * u), st);
        }
        "restore" => {
            let r = Rect::from_min_max(pt(-0.45, -0.2), pt(0.25, 0.45));
            p.rect_stroke(r, Rounding::same(0.08 * u), st);
            line(vec![pt(-0.2, -0.2), pt(-0.2, -0.45), pt(0.45, -0.45), pt(0.45, 0.2), pt(0.25, 0.2)]);
        }
        "dot" => { p.circle_filled(c, 0.42 * u, color); }
        "speaker" => {
            p.add(Shape::convex_polygon(
                vec![pt(-0.8, -0.25), pt(-0.45, -0.25), pt(0.0, -0.65), pt(0.0, 0.65), pt(-0.45, 0.25), pt(-0.8, 0.25)],
                color,
                Stroke::NONE,
            ));
            p.add(Shape::line(arc(c, 0.55 * u, -0.8, 0.8, 8), st));
        }
        _ => {
            p.circle_stroke(c, 0.5 * u, st);
        }
    }
}

// ---------------- 几何焦点导航 ----------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Default)]
pub struct NavScope {
    pub current: Option<u64>,
    pub preferred: Option<u64>,
    pub items: Vec<(u64, Rect)>,
}

/// 空间（几何）焦点导航：按元素真实位置找方向上最近的控件；支持 scope 栈（弹窗压住页面）。
pub struct Nav {
    scopes: Vec<NavScope>,
    frame_items: Vec<(u64, Rect)>,
}

impl Nav {
    pub fn new() -> Self {
        Self {
            scopes: vec![NavScope::default()],
            frame_items: Vec::new(),
        }
    }

    pub fn current(&self) -> Option<u64> {
        self.scopes.last().and_then(|s| s.current)
    }

    pub fn scope_depth(&self) -> usize {
        self.scopes.len()
    }

    /// 切换页面 / 重置底层焦点：下一帧自动落到第一个可聚焦元素。
    pub fn reset_base(&mut self) {
        self.scopes.truncate(1);
        self.scopes[0].current = None;
        self.scopes[0].preferred = None;
        self.scopes[0].items.clear();
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(NavScope::default());
    }

    pub fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    pub fn focus(&mut self, id: u64) {
        if let Some(s) = self.scopes.last_mut() {
            s.current = Some(id);
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame_items.clear();
    }

    /// 绘制时登记一个可聚焦矩形；返回它当前是否聚焦。
    pub fn register(&mut self, id: u64, rect: Rect) -> bool {
        self.frame_items.push((id, rect));
        self.scopes
            .last()
            .and_then(|s| s.current)
            .map(|c| c == id)
            .unwrap_or(false)
    }

    /// 帧末提交：把本帧登记的控件写回当前 scope；若当前焦点失效则落到 preferred / 第一个控件。
    /// 返回 true 表示焦点发生了变化（需要重绘一次来显示焦点环）。
    pub fn end_frame(&mut self) -> bool {
        let items = std::mem::take(&mut self.frame_items);
        let Some(scope) = self.scopes.last_mut() else {
            return false;
        };
        scope.items = items;
        let valid = scope
            .current
            .map(|c| scope.items.iter().any(|(id, _)| *id == c))
            .unwrap_or(false);
        if valid {
            return false;
        }
        let target = scope
            .preferred
            .take()
            .filter(|p| scope.items.iter().any(|(id, _)| id == p))
            .or_else(|| scope.items.first().map(|(id, _)| *id));
        if scope.current != target {
            scope.current = target;
            true
        } else {
            false
        }
    }

    pub fn navigate(&mut self, dir: NavDir) -> bool {
        let Some(scope) = self.scopes.last_mut() else {
            return false;
        };
        let items = &scope.items;
        let Some(cur_id) = scope.current else {
            if let Some((id, _)) = items.first() {
                scope.current = Some(*id);
                return true;
            }
            return false;
        };
        let Some((_, cr)) = items.iter().find(|(id, _)| *id == cur_id) else {
            scope.current = items.first().map(|(id, _)| *id);
            return true;
        };
        let cc = cr.center();
        let (dx, dy): (f32, f32) = match dir {
            NavDir::Left => (-1.0, 0.0),
            NavDir::Right => (1.0, 0.0),
            NavDir::Up => (0.0, -1.0),
            NavDir::Down => (0.0, 1.0),
        };
        let mut best: Option<(u64, f32)> = None;
        for (id, r) in items.iter() {
            if *id == cur_id {
                continue;
            }
            let c = r.center();
            let vx = c.x - cc.x;
            let vy = c.y - cc.y;
            let primary = vx * dx + vy * dy;
            if primary <= 4.0 {
                continue;
            }
            let cross = if dx != 0.0 { vy.abs() } else { vx.abs() };
            let mut score = primary + cross * 2.4;
            let overlap = if dx != 0.0 {
                r.top() < cr.bottom() - 2.0 && r.bottom() > cr.top() + 2.0
            } else {
                r.left() < cr.right() - 2.0 && r.right() > cr.left() + 2.0
            };
            if overlap {
                score -= 36.0;
            }
            if best.map(|(_, bs)| score < bs).unwrap_or(true) {
                best = Some((*id, score));
            }
        }
        if let Some((id, _)) = best {
            scope.current = Some(id);
            true
        } else {
            false
        }
    }
}