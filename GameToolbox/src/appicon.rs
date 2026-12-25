//! 运行时生成 64×64 窗口图标（蓝紫渐变圆角方块 + 白色工具箱描边），避免依赖资源文件。

fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let dx = (px - cx).abs() - hx + r;
    let dy = (py - cy).abs() - hy + r;
    let ax = dx.max(0.0);
    let ay = dy.max(0.0);
    ax.hypot(ay) + dx.max(dy).min(0.0) - r
}

fn sample(x: f32, y: f32) -> (f32, f32, f32, f32) {
    // 背景圆角方块
    let bg_d = sd_round_box(x, y, 0.5, 0.5, 0.46, 0.46, 0.20);
    if bg_d > 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    // 渐变 #4C8DFF → #7A5CFF（左上到右下）
    let t = ((x + y) * 0.5).clamp(0.0, 1.0);
    let mut r = 0.298 + (0.478 - 0.298) * t;
    let mut g = 0.553 + (0.361 - 0.553) * t;
    let mut b = 1.0 + (1.0 - 1.0) * t;

    // 白色工具箱主体描边
    let body_out = sd_round_box(x, y, 0.5, 0.60, 0.245, 0.155, 0.055);
    let body_in = sd_round_box(x, y, 0.5, 0.60, 0.175, 0.085, 0.03);
    let body = body_out.max(-body_in);
    // 提手：上半圆环
    let hx = x - 0.5;
    let hy = y - 0.42;
    let rad = hx.hypot(hy);
    let handle = if hy <= 0.02 {
        (rad - 0.105).abs() - 0.027
    } else {
        1.0
    };
    // 中间的锁孔小圆
    let lock = (x - 0.5).hypot(y - 0.60) - 0.052;

    let glyph = body.min(handle).min(lock);
    if glyph < 0.0 {
        r = 0.95;
        g = 0.97;
        b = 1.0;
    }
    (r, g, b, 1.0)
}

pub fn icon_data() -> egui::IconData {
    const W: u32 = 64;
    const H: u32 = 64;
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    let ss = 4;
    for py in 0..H {
        for px in 0..W {
            let mut acc = [0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) / W as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) / H as f32;
                    let (r, g, b, a) = sample(x, y);
                    let w = a;
                    acc[0] += r * w;
                    acc[1] += g * w;
                    acc[2] += b * w;
                    acc[3] += w;
                }
            }
            let n = (ss * ss) as f32;
            let a = acc[3] / n;
            let (r, g, b) = if acc[3] > 0.0 {
                (acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3])
            } else {
                (0.0, 0.0, 0.0)
            };
            rgba.push((r.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((g.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((b.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((a.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    egui::IconData {
        rgba,
        width: W,
        height: H,
    }
}