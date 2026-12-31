//! 视觉主题（配色 / 字体 / 自绘图标）与几何焦点导航（手柄 / 方向键）。
use egui::{
    Align2, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Id, Painter, Pos2,
    Rect, Rounding, Shape, Stroke,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

// ---------------- 配色（v0.26「红黑科技 TECH RED」：近黑底 + ROG 红主色 + 冷蓝辅色，极简电竞 HUD） ----------------
pub const BG: Color32 = Color32::from_rgb(0x05, 0x05, 0x08);
pub const BG_TOP: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x12);
pub const SIDEBAR_BG: Color32 = Color32::from_rgb(0x08, 0x08, 0x0D);
pub const TITLEBAR_BG: Color32 = Color32::from_rgb(0x07, 0x07, 0x0B);
pub const CARD: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x13);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x25);
pub const CARD2: Color32 = Color32::from_rgb(0x12, 0x12, 0x18);
pub const CARD3: Color32 = Color32::from_rgb(0x1D, 0x1D, 0x27);
pub const BORDER: Color32 = Color32::from_rgb(0x24, 0x24, 0x2F);
pub const BORDER_LIGHT: Color32 = Color32::from_rgb(0x3B, 0x3B, 0x4A);
pub const FOCUS_BORDER: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x7A);

pub const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF7);
pub const TEXT2: Color32 = Color32::from_rgb(0x9E, 0x9E, 0xAC);
pub const TEXT3: Color32 = Color32::from_rgb(0x66, 0x66, 0x74);

/// 统一圆角 / 间距：极简锐利风格 —— 控件 6，卡片 8，弹窗 12。
pub const RADIUS_CTRL: f32 = 6.0;
pub const RADIUS_CARD: f32 = 8.0;
pub const RADIUS_MODAL: f32 = 12.0;
pub const GAP: f32 = 10.0;

pub const BLUE: Color32 = Color32::from_rgb(0x3D, 0x9B, 0xFF);
pub const BLUE_SOFT: Color32 = Color32::from_rgb(0x16, 0x32, 0x4F);
pub const BLUE_BG: Color32 = Color32::from_rgb(0x0F, 0x25, 0x40);
pub const GREEN: Color32 = Color32::from_rgb(0x2E, 0xE0, 0x8A);
pub const GREEN_BG: Color32 = Color32::from_rgb(0x0D, 0x33, 0x25);
pub const PURPLE: Color32 = Color32::from_rgb(0x8B, 0x7B, 0xFF);
pub const PURPLE_BG: Color32 = Color32::from_rgb(0x1D, 0x1B, 0x3F);
pub const AMBER: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
pub const AMBER_BG: Color32 = Color32::from_rgb(0x36, 0x26, 0x0B);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x3B, 0x4E);
pub const RED_BG: Color32 = Color32::from_rgb(0x3B, 0x10, 0x17);
pub const ROG_RED: Color32 = Color32::from_rgb(0xFF, 0x2D, 0x42);
pub const ROG_RED_BG: Color32 = Color32::from_rgb(0x3A, 0x0F, 0x16);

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

/// 底部导航条底色。
pub fn nav_bg() -> Color32 {
    Color32::from_rgb(0x08, 0x08, 0x0C)
}

/// 动态背景主题是否启用：卡片 / 导航据此略微半透明，让自绘极光背景透出来一点。
static VIDEO_BG_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_video_bg_active(on: bool) {
    VIDEO_BG_ACTIVE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn video_bg_active() -> bool {
    VIDEO_BG_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 动态背景模式下的底层遮罩：视频已由渲染器铺在最底层，这里叠加半透明暗色 scrim
/// + 左上 ROG 红光晕 + 底部压暗，保证文字可读同时还能看到背景的流动。
pub fn panel_background_video(p: &Painter, rect: Rect) {
    use egui::epaint::{Vertex, WHITE_UV};
    // 整体暗色蒙版（约 52% 遮罩）：压住视频亮度保证文字可读，同时保留画面的流动感
    p.rect_filled(rect, Rounding::ZERO, alpha(BG, 132));
    // 顶部略亮一点，露出更多画面；底部渐变压暗衔接导航
    let mut mesh = egui::Mesh::default();
    let i0 = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: alpha(BG_TOP, 18) });
    mesh.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: alpha(BG_TOP, 18) });
    mesh.vertices.push(Vertex { pos: rect.left_bottom(), uv: WHITE_UV, color: alpha(BG, 178) });
    mesh.vertices.push(Vertex { pos: rect.right_bottom(), uv: WHITE_UV, color: alpha(BG, 178) });
    mesh.indices.extend_from_slice(&[i0, i0 + 1, i0 + 2, i0 + 1, i0 + 3, i0 + 2]);
    p.add(Shape::mesh(mesh));
    // 左上 ROG 红光晕，延续默认主题的视觉标志
    let c = Pos2::new(rect.left() + 30.0, rect.top() + 2.0);
    p.circle_filled(c, 170.0, alpha(ROG_RED, 20));
    p.circle_filled(c, 84.0, alpha(ROG_RED, 26));
    // 左侧细分隔线
    p.line_segment(
        [Pos2::new(rect.left() + 0.5, rect.top()), Pos2::new(rect.left() + 0.5, rect.bottom())],
        Stroke::new(1.0_f32, alpha(BORDER_LIGHT, 110)),
    );
}

#[inline]
fn ellipse_pt(c: Pos2, a: f32, b: f32, rot: f32, phi: f32) -> Pos2 {
    let (cp, sp) = phi.sin_cos();
    let x = a * cp;
    let y = b * sp;
    let (cr, sr) = rot.sin_cos();
    Pos2::new(c.x + x * cr - y * sr, c.y + x * sr + y * cr)
}

#[allow(clippy::too_many_arguments)]
fn ellipse_line(
    p: &Painter,
    c: Pos2,
    a: f32,
    b: f32,
    rot: f32,
    phi0: f32,
    phi1: f32,
    n: usize,
    width: f32,
    color: Color32,
) {
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let phi = phi0 + (phi1 - phi0) * (i as f32 / n as f32);
        pts.push(ellipse_pt(c, a, b, rot, phi));
    }
    p.add(Shape::line(pts, Stroke::new(width, color)));
}

/// 动态主题背景「轨道核心 Orbital Core」（参考用户提供的竖屏环轨视频的视觉构成，
/// 改为零纹理零帧缓冲的程序化自绘）：深空星点 + 倾斜吸积盘 + 橙红能量核心 + 6 条缓慢进动的
/// 发光椭圆轨道（青 / 紫 / 粉 / 冰蓝），每环带一段沿轨道运行的亮弧与能量珠；
/// 运动周期取 10s（与参考视频时长一致，首尾无缝）。每帧仅数十条折线与少量圆，12fps 节流重绘。
pub fn panel_background_animated(p: &Painter, rect: Rect, t: f32) {
    use egui::epaint::{Vertex, WHITE_UV};
    let w = rect.width();
    let h = rect.height();
    let t10 = (t / 10.0) * std::f32::consts::TAU;

    // 1) 深空底色：暗紫黑 → 纯黑
    let mut mesh = egui::Mesh::default();
    mesh.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: Color32::from_rgb(0x0A, 0x08, 0x14) });
    mesh.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: Color32::from_rgb(0x0A, 0x08, 0x14) });
    mesh.vertices.push(Vertex { pos: rect.left_bottom(), uv: WHITE_UV, color: Color32::from_rgb(0x02, 0x02, 0x06) });
    mesh.vertices.push(Vertex { pos: rect.right_bottom(), uv: WHITE_UV, color: Color32::from_rgb(0x02, 0x02, 0x06) });
    mesh.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(Shape::mesh(mesh));

    // 2) 淡淡的紫 / 蓝星云
    p.circle_filled(Pos2::new(rect.left() + w * 0.12, rect.top() + h * 0.14), 190.0, alpha(Color32::from_rgb(0x5A, 0x2B, 0x8C), 15));
    p.circle_filled(Pos2::new(rect.right() - 24.0, rect.top() + h * 0.38), 170.0, alpha(Color32::from_rgb(0x1E, 0x4C, 0x9E), 12));

    // 3) 星点（确定性伪随机分布，52 颗，各自呼吸闪烁）
    for i in 0..52u32 {
        let hx = ((i.wrapping_mul(2654435761)) & 0xFFFF) as f32 / 65535.0;
        let hy = ((i.wrapping_mul(2246822519)) & 0xFFFF) as f32 / 65535.0;
        let rr = 0.7 + ((i * 7) % 13) as f32 / 13.0 * 1.15;
        let ph = i as f32 * 1.37;
        let tw = 0.5 + 0.5 * (t10 * 3.0 + ph).sin();
        let a = (36.0 + 165.0 * tw) as u8;
        let col = if i % 7 == 0 {
            Color32::from_rgb(0xFF, 0xD9, 0xCC)
        } else if i % 5 == 0 {
            Color32::from_rgb(0xC9, 0xDB, 0xFF)
        } else {
            Color32::from_rgb(0xF2, 0xF2, 0xFF)
        };
        p.circle_filled(Pos2::new(rect.left() + w * hx, rect.top() + h * hy), rr, alpha(col, a));
    }

    // 核心（能量奇点）位于面板中下部，与参考视频一致
    let c = Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.54);
    let pulse = 1.0 + 0.045 * (t10 * 2.0).sin();

    // 4) 轨道参数表：(a/w, 扁率, 初始倾角, 进动幅度, 进动方向, 颜色, 亮弧长度, 亮弧方向, 中心偏移x, 中心偏移y)
    const RINGS: [(f32, f32, f32, f32, f32, (u8, u8, u8), f32, f32, f32, f32); 6] = [
        (1.06, 0.44, -0.34, 0.16, 1.0, (0x8E, 0x7B, 0xFF), 2.0, 1.0, 0.00, 0.00),
        (0.88, 0.32, 0.30, 0.18, -1.0, (0x6F, 0xE8, 0xFF), 1.5, -1.0, 0.02, 0.01),
        (0.74, 0.52, -0.98, 0.14, 1.0, (0xB9, 0xA6, 0xFF), 1.4, 1.0, -0.02, 0.02),
        (0.60, 0.40, 0.86, 0.20, -1.0, (0xFF, 0x7A, 0xD9), 1.2, -1.0, 0.01, -0.01),
        (0.46, 0.58, -0.16, 0.12, 1.0, (0x9B, 0xD7, 0xFF), 1.0, 1.0, -0.01, 0.01),
        (0.33, 0.36, 1.30, 0.16, -1.0, (0xFF, 0x8A, 0xA8), 0.9, -1.0, 0.00, 0.00),
    ];
    let ring_geom = |i: usize| -> (Pos2, f32, f32, f32, Color32, f32, f32) {
        let (ak, ecc, r0, ramp, rdir, rgb, arc_len, arc_dir, ox, oy) = RINGS[i];
        let phase = t10 * rdir + i as f32 * 0.7;
        let rot = r0 + ramp * phase.sin();
        let cc = Pos2::new(c.x + w * ox, c.y + h * oy);
        let a = w * ak;
        let b = a * ecc;
        (
            cc,
            a,
            b,
            rot,
            Color32::from_rgb(rgb.0, rgb.1, rgb.2),
            arc_len,
            arc_dir,
        )
    };

    // 5) 六条轨道本体（远环略暗、近环更亮；细亮线 + 宽淡光晕）
    for i in 0..RINGS.len() {
        let (cc, a, b, rot, col, _arc_len, _arc_dir) = ring_geom(i);
        let dim = if i < 2 { 62 } else { 105 };
        ellipse_line(p, cc, a, b, rot, 0.0, std::f32::consts::TAU, 44, 7.5, alpha(col, 22));
        ellipse_line(p, cc, a, b, rot, 0.0, std::f32::consts::TAU, 44, 1.5, alpha(col, dim));
    }

    // 6) 倾斜吸积盘（多层扁平椭圆叠加出由暗红到橙金的热盘层次）
    let disk_rot = -0.36 + 0.045 * t10.sin();
    let disk_cc = Pos2::new(c.x, c.y + h * 0.004);
    ellipse_line(p, disk_cc, w * 0.56, w * 0.56 * 0.20, disk_rot, 0.0, std::f32::consts::TAU, 40, 30.0, alpha(Color32::from_rgb(0x50, 0x10, 0x30), 28));
    ellipse_line(p, disk_cc, w * 0.44, w * 0.44 * 0.21, disk_rot, 0.0, std::f32::consts::TAU, 40, 20.0, alpha(Color32::from_rgb(0x7E, 0x18, 0x36), 44));
    ellipse_line(p, disk_cc, w * 0.32, w * 0.32 * 0.23, disk_rot, 0.0, std::f32::consts::TAU, 36, 13.0, alpha(Color32::from_rgb(0xBE, 0x2C, 0x3C), 62));
    ellipse_line(p, disk_cc, w * 0.21, w * 0.21 * 0.26, disk_rot, 0.0, std::f32::consts::TAU, 32, 9.0, alpha(Color32::from_rgb(0xFF, 0x56, 0x34), 78));
    ellipse_line(p, disk_cc, w * 0.12, w * 0.12 * 0.30, disk_rot, 0.0, std::f32::consts::TAU, 26, 7.0, alpha(Color32::from_rgb(0xFF, 0x97, 0x5A), 95));

    // 7) 能量核心：橙红多层圆光 + 高热白芯（带轻微呼吸脉动）
    p.circle_filled(c, 80.0 * pulse, alpha(Color32::from_rgb(0xFF, 0x28, 0x20), 18));
    p.circle_filled(c, 48.0 * pulse, alpha(Color32::from_rgb(0xFF, 0x45, 0x28), 30));
    p.circle_filled(c, 27.0 * pulse, alpha(Color32::from_rgb(0xFF, 0x6B, 0x34), 54));
    p.circle_filled(c, 14.5 * pulse, alpha(Color32::from_rgb(0xFF, 0xA2, 0x64), 112));
    p.circle_filled(c, 6.5 * pulse, alpha(Color32::from_rgb(0xFF, 0xEE, 0xD6), 205));

    // 8) 每条轨道上运行的一段亮弧 + 能量珠（10s 绕行一周，首尾无缝）
    for i in 0..RINGS.len() {
        let (cc, a, b, rot, col, arc_len, arc_dir) = ring_geom(i);
        let phi0 = i as f32 * 1.1 + arc_dir * t10;
        let phi1 = phi0 + arc_dir * arc_len;
        ellipse_line(p, cc, a, b, rot, phi0, phi1, 12, 9.5, alpha(col, 52));
        ellipse_line(p, cc, a, b, rot, phi0, phi1, 12, 2.3, alpha(col, 235));
        let bead = ellipse_pt(cc, a, b, rot, phi0);
        let hot = mix(col, Color32::from_rgb(0xFF, 0xFF, 0xFF), 0.65);
        p.circle_filled(bead, 8.5, alpha(col, 68));
        p.circle_filled(bead, 3.0, alpha(hot, 235));
    }

    // 9) 前景少量星尘（压在轨道之上，增加空间层次）
    for i in 0..10u32 {
        let hx = ((i.wrapping_mul(1103515245) ^ 0x9E37) & 0xFFFF) as f32 / 65535.0;
        let hy = ((i.wrapping_mul(22695477) ^ 0x51ED) & 0xFFFF) as f32 / 65535.0;
        let tw = 0.5 + 0.5 * (t10 * 2.0 + i as f32 * 2.1).sin();
        p.circle_filled(
            Pos2::new(rect.left() + w * hx, rect.top() + h * hy),
            1.0 + (i % 3) as f32 * 0.35,
            alpha(Color32::from_rgb(0xFF, 0xE8, 0xE0), (60.0 + 140.0 * tw) as u8),
        );
    }

    // 10) 顶部压暗（保证标题栏文字可读）+ 底部渐变压暗（衔接导航条）
    let mut mesh_t = egui::Mesh::default();
    mesh_t.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: alpha(BG, 150) });
    mesh_t.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: alpha(BG, 150) });
    mesh_t.vertices.push(Vertex { pos: Pos2::new(rect.left(), rect.top() + 72.0), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh_t.vertices.push(Vertex { pos: Pos2::new(rect.right(), rect.top() + 72.0), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh_t.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(Shape::mesh(mesh_t));

    let mut mesh_b = egui::Mesh::default();
    let bh = 170.0_f32.min(h);
    mesh_b.vertices.push(Vertex { pos: Pos2::new(rect.left(), rect.bottom() - bh), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh_b.vertices.push(Vertex { pos: Pos2::new(rect.right(), rect.bottom() - bh), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh_b.vertices.push(Vertex { pos: Pos2::new(rect.left(), rect.bottom()), uv: WHITE_UV, color: alpha(BG, 200) });
    mesh_b.vertices.push(Vertex { pos: Pos2::new(rect.right(), rect.bottom()), uv: WHITE_UV, color: alpha(BG, 200) });
    mesh_b.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(Shape::mesh(mesh_b));
}

/// 提示条停留时长：错误信息更长（方便看清具体报错），成功/普通提示短一些。
pub fn toast_lifetime(error: bool) -> Duration {
    Duration::from_millis(if error { 6200 } else { 2800 })
}

/// 默认主题背景：近黑底 + 极淡科技网格线（36px 间距、低透明度，仅 30 余条线）+ 左上 ROG 红光晕 + 顶部红色激光短线。
/// 纯线条与色块，无模糊无纹理，静态主题只在界面重绘时顺带绘制，开销可忽略。
pub fn panel_background(p: &Painter, rect: Rect) {
    use egui::epaint::{Vertex, WHITE_UV};
    // 近黑垂直渐变
    let mut mesh = egui::Mesh::default();
    mesh.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: BG_TOP });
    mesh.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: BG_TOP });
    mesh.vertices.push(Vertex { pos: rect.left_bottom(), uv: WHITE_UV, color: BG });
    mesh.vertices.push(Vertex { pos: rect.right_bottom(), uv: WHITE_UV, color: BG });
    mesh.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(Shape::mesh(mesh));

    // 极淡科技网格（主网格 36px，每 3 条略亮一点，做出层次）
    let step = 36.0_f32;
    let grid = alpha(Color32::from_rgb(0xFF, 0xFF, 0xFF), 5);
    let grid_major = alpha(Color32::from_rgb(0xFF, 0xFF, 0xFF), 10);
    let mut i = 0i32;
    let mut x = rect.left() + step;
    while x < rect.right() - 1.0 {
        p.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0_f32, if i % 3 == 0 { grid_major } else { grid }),
        );
        x += step;
        i += 1;
    }
    i = 0;
    let mut y = rect.top() + step;
    while y < rect.bottom() - 1.0 {
        p.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            Stroke::new(1.0_f32, if i % 3 == 0 { grid_major } else { grid }),
        );
        y += step;
        i += 1;
    }

    // 左上 ROG 红色光晕（两层同心低透明度圆）
    let c = Pos2::new(rect.left() + 8.0, rect.top() + 0.0);
    p.circle_filled(c, 150.0, alpha(ROG_RED, 7));
    p.circle_filled(c, 68.0, alpha(ROG_RED, 12));
    // 左上红色斜向细光线，强化赛道 / 科技感
    p.line_segment(
        [Pos2::new(rect.left() + 34.0, rect.top()), Pos2::new(rect.left() + 74.0, rect.top() + 70.0)],
        Stroke::new(1.0_f32, alpha(ROG_RED, 36)),
    );
    p.line_segment(
        [Pos2::new(rect.left() + 58.0, rect.top()), Pos2::new(rect.left() + 110.0, rect.top() + 96.0)],
        Stroke::new(1.0_f32, alpha(ROG_RED, 22)),
    );

    // 底部渐变压暗
    let mut mesh2 = egui::Mesh::default();
    let bh = 140.0_f32.min(rect.height());
    mesh2.vertices.push(Vertex { pos: Pos2::new(rect.left(), rect.bottom() - bh), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh2.vertices.push(Vertex { pos: Pos2::new(rect.right(), rect.bottom() - bh), uv: WHITE_UV, color: Color32::TRANSPARENT });
    mesh2.vertices.push(Vertex { pos: Pos2::new(rect.left(), rect.bottom()), uv: WHITE_UV, color: Color32::from_rgb(0x03, 0x03, 0x05) });
    mesh2.vertices.push(Vertex { pos: Pos2::new(rect.right(), rect.bottom()), uv: WHITE_UV, color: Color32::from_rgb(0x03, 0x03, 0x05) });
    mesh2.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(Shape::mesh(mesh2));

    // 顶部左侧红色激光短线（品牌科技感）
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.top() + 0.5),
            Pos2::new(rect.left() + (rect.width() * 0.42).min(150.0), rect.top() + 0.5),
        ],
        Stroke::new(1.6_f32, alpha(ROG_RED, 210)),
    );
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

/// v5.0 字号档位收敛：界面原有 30+ 个零散字号（8.5/8.6/8.8/9.0/9.2/9.3/9.4/9.5/9.6…），
/// 每个字号在 epaint 里都是一套独立的 FontImpl + 全量汉字栅格，导致字模图集和内存暴涨。
/// 这里把输入字号吸附到 14 个档位（最大偏差约 ±0.5pt，视觉几乎无感）；
/// 实际 FontId 仍乘 FONT_SCALE=1.2，所以最终字号分别是 10.68 / 11.4 / 12.24 / 13.2 / 14.16 /
/// 15.24 / 16.32 / 18.0 / 19.2 / 21.0 / 25.2 / 36.0 / 38.4 / 40.8。
const FONT_SIZE_LADDER: [f32; 14] = [
    8.9, 9.5, 10.2, 11.0, 11.8, 12.7, 13.6, 15.0, 16.0, 17.5, 21.0, 30.0, 32.0, 34.0,
];

#[inline]
fn snap_font_size(size: f32) -> f32 {
    let mut best = FONT_SIZE_LADDER[0];
    let mut best_d = (size - best).abs();
    for &s in &FONT_SIZE_LADDER[1..] {
        let d = (size - s).abs();
        if d < best_d {
            best_d = d;
            best = s;
        }
    }
    best
}

pub fn prop(size: f32) -> FontId {
    FontId::new(snap_font_size(size) * FONT_SCALE, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(snap_font_size(size) * FONT_SCALE, FontFamily::Name(Arc::from("bold")))
}

/// v5.0 字体 mmap：把系统字体以只读内存映射（file-backed clean pages）方式交给 epaint。
/// `FontData::from_static` 让 epaint / ab_glyph 直接引用映射内存（Cow::Borrowed），
/// 不再 `fs::read` 到堆里、也不再被 `FontVec` 二次 clone；未被用到的字形页不会占用工作集。
/// 映射视图保持到进程退出（进程生命周期内只读且有效），所以可以安全地视作 `'static`。
#[cfg(windows)]
fn map_font_file(path: &str) -> Option<&'static [u8]> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sa: *mut c_void,
            disposition: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn GetFileSize(h: Handle, high: *mut u32) -> u32;
        fn CreateFileMappingW(
            h: Handle,
            sa: *mut c_void,
            protect: u32,
            max_hi: u32,
            max_lo: u32,
            name: *const u16,
        ) -> Handle;
        fn MapViewOfFile(h: Handle, access: u32, off_hi: u32, off_lo: u32, bytes: usize) -> *mut c_void;
        fn CloseHandle(h: Handle) -> i32;
    }

    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let file = CreateFileW(
            wide.as_ptr(),
            0x8000_0000, // GENERIC_READ
            0x0000_0001 | 0x0000_0002, // FILE_SHARE_READ | FILE_SHARE_WRITE
            std::ptr::null_mut(),
            3, // OPEN_EXISTING
            0x80, // FILE_ATTRIBUTE_NORMAL
            std::ptr::null_mut(),
        );
        if file.is_null() || file == INVALID_HANDLE_VALUE {
            return None;
        }
        let size = GetFileSize(file, std::ptr::null_mut());
        if size == 0 || size == u32::MAX {
            CloseHandle(file);
            return None;
        }
        let map = CreateFileMappingW(
            file,
            std::ptr::null_mut(),
            0x02, // PAGE_READONLY
            0,
            0,
            std::ptr::null(),
        );
        if map.is_null() {
            CloseHandle(file);
            return None;
        }
        let view = MapViewOfFile(map, 0x0004 /* FILE_MAP_READ */, 0, 0, 0);
        // 映射视图会持有 section 引用，文件句柄与映射句柄可以立即关闭。
        CloseHandle(map);
        CloseHandle(file);
        if view.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view as *const u8, size as usize))
    }
}

#[cfg(not(windows))]
fn map_font_file(path: &str) -> Option<&'static [u8]> {
    std::fs::read(path)
        .ok()
        .map(|v| &*Box::leak(v.into_boxed_slice()))
}

fn load_font(candidates: &[String]) -> Option<&'static [u8]> {
    for p in candidates {
        if let Some(bytes) = map_font_file(p) {
            return Some(bytes);
        }
    }
    None
}

/// 从系统字体目录映射微软雅黑常规 + 粗体，挂到 Proportional 与自定义 "bold" 家族。
pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let font_dir = format!("{}\\Fonts", win_dir);
    let regular = load_font(&[
        format!("{}\\msyh.ttc", font_dir),
        format!("{}\\msyh.ttf", font_dir),
        format!("{}\\simhei.ttf", font_dir),
    ]);
    let bold_bytes = load_font(&[
        format!("{}\\msyhbd.ttc", font_dir),
        format!("{}\\msyhbd.ttf", font_dir),
    ]);

    let fallback: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let has_reg = if let Some(bytes) = regular {
        let mut fd = FontData::from_static(bytes);
        fd.index = 0;
        fonts.font_data.insert("yahei".to_owned(), fd);
        true
    } else {
        false
    };
    let has_bold = if let Some(bytes) = bold_bytes {
        let mut fd = FontData::from_static(bytes);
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
        Stroke::new(3.0_f32, alpha(ROG_RED, (a as f32 * 0.30) as u8)),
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
        "cloud" => {
            p.circle_filled(pt(-0.36, 0.10), 0.30 * u, color);
            p.circle_filled(pt(0.02, -0.14), 0.42 * u, color);
            p.circle_filled(pt(0.40, 0.12), 0.28 * u, color);
            p.rect_filled(
                Rect::from_min_max(pt(-0.42, 0.16), pt(0.50, 0.42)),
                Rounding::same(0.10 * u),
                color,
            );
        }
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
        "download" => {
            p.line_segment([pt(0.0, -0.82), pt(0.0, 0.24)], st);
            line(vec![pt(-0.42, -0.18), pt(0.0, 0.24), pt(0.42, -0.18)]);
            line(vec![pt(-0.72, 0.56), pt(-0.72, 0.80), pt(0.72, 0.80), pt(0.72, 0.56)]);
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
        "sync" => {
            // 两段相对箭头（存档同步）
            for sign in [-1.0f32, 1.0] {
                let a0 = if sign > 0.0 { -0.15 } else { std::f32::consts::PI - 0.15 };
                let a1 = a0 + 0.95;
                let pts = arc(c, 0.66 * u, a0, a1, 14);
                let end = *pts.last().unwrap();
                let prev = pts[pts.len() - 3];
                let ang = (end.y - prev.y).atan2(end.x - prev.x) + sign * 0.55;
                p.add(Shape::line(pts, st));
                p.line_segment([end, Pos2::new(end.x - ang.cos() * 0.34 * u, end.y - ang.sin() * 0.34 * u)], st);
            }
        }
        "edit" => {
            line(vec![
                pt(-0.72, 0.72),
                pt(-0.56, 0.24),
                pt(0.46, -0.78),
                pt(0.78, -0.46),
                pt(-0.24, 0.56),
                pt(-0.72, 0.72),
            ]);
            p.line_segment([pt(-0.56, 0.24), pt(-0.24, 0.56)], st);
        }
        "trash" => {
            p.line_segment([pt(-0.72, -0.46), pt(0.72, -0.46)], st);
            line(vec![pt(-0.26, -0.46), pt(-0.26, -0.72), pt(0.26, -0.72), pt(0.26, -0.46)]);
            line(vec![pt(-0.52, -0.46), pt(-0.44, 0.74), pt(0.44, 0.74), pt(0.52, -0.46)]);
            p.line_segment([pt(-0.16, -0.16), pt(-0.16, 0.44)], Stroke::new(w * 0.85, color));
            p.line_segment([pt(0.16, -0.16), pt(0.16, 0.44)], Stroke::new(w * 0.85, color));
        }
        "image" => {
            let r = Rect::from_min_max(pt(-0.86, -0.66), pt(0.86, 0.66));
            p.rect_stroke(r, Rounding::same(0.16 * u), st);
            p.circle_filled(pt(-0.38, -0.28), 0.13 * u, color);
            line(vec![pt(-0.74, 0.44), pt(-0.22, -0.04), pt(0.08, 0.24), pt(0.36, 0.02), pt(0.74, 0.44)]);
        }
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
        "cpu" => {
            let body = Rect::from_min_max(pt(-0.55, -0.55), pt(0.55, 0.55));
            p.rect_stroke(body, Rounding::same(0.12 * u), st);
            let inner = Rect::from_min_max(pt(-0.26, -0.26), pt(0.26, 0.26));
            p.rect_filled(inner, Rounding::same(0.06 * u), color);
            for k in [-1.0f32, -0.34, 0.34, 1.0] {
                p.line_segment([pt(k * 0.36, -0.55), pt(k * 0.36, -0.86)], st);
                p.line_segment([pt(k * 0.36, 0.55), pt(k * 0.36, 0.86)], st);
                p.line_segment([pt(-0.55, k * 0.36), pt(-0.86, k * 0.36)], st);
                p.line_segment([pt(0.55, k * 0.36), pt(0.86, k * 0.36)], st);
            }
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
        self.navigate_filtered(dir, |_| true)
    }

    /// 仅在满足 `allow` 的控件之间做方向导航（用于弹窗屏蔽底层页面控件）。
    pub fn navigate_filtered(&mut self, dir: NavDir, allow: impl Fn(u64) -> bool) -> bool {
        let Some(scope) = self.scopes.last_mut() else {
            return false;
        };
        let items = &scope.items;
        if items.is_empty() {
            return false;
        }
        // 当前焦点无效（不在本帧控件内或不在允许范围内）时，落到第一个允许的控件
        let cur_valid = scope
            .current
            .and_then(|c| items.iter().find(|(id, _)| *id == c).map(|(_, r)| (c, *r)))
            .filter(|(c, _)| allow(*c));
        let Some((cur_id, cr)) = cur_valid else {
            let first = items.iter().find(|(id, _)| allow(*id)).map(|(id, _)| *id);
            if scope.current != first {
                scope.current = first;
                return true;
            }
            return false;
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
            if *id == cur_id || !allow(*id) {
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