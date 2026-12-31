//! 自研 CPU 光栅渲染器（v5.0）：替代 eframe + glow(OpenGL)。
//!
//! 输入是 egui 的裁剪网格（`ClippedPrimitive`）。这里用纯 CPU 把三角形画进一块 32bpp
//! top-down DIB，再 `BitBlt` 到窗口；完全不创建 OpenGL 上下文，也不加载 GPU 驱动，
//! 因此省掉 AMD 驱动 30–80MB 的显存/用户态内存，同时只保留一份 u8 字模图集。
//!
//! 为了尽量接近原 GPU 画面：
//! - 顶点色为预乘 sRGBA，按 egui_glow 同样的 gamma 空间插值、`ONE, ONE_MINUS_SRC_ALPHA` 混合；
//! - 字模图集按 egui 的 0.55 gamma 由 f32 覆盖度转成 u8，线性（双线性）采样；
//! - 裁剪矩形按 egui_glow 的 round+clamp 规则转成像素矩形；
//! - 轴对齐纯色/渐变三角形走无纹理快速路径，文字三角形才走采样。

use egui::epaint::textures::TexturesDelta;
use egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive};
use egui::TextureId;
use std::collections::HashMap;

const BG_PACKED: u32 = 0xFF0A_0B0E; // 与主题底色 BG 一致，避免未覆盖像素出现花屏

#[derive(Default)]
pub struct Renderer {
    textures: HashMap<TextureId, Tex>,
    #[cfg(windows)]
    surface: Option<win::Surface>,
}

enum Tex {
    /// 字模图集：仅存 u8 覆盖率（1 字节/像素），采样后当预乘白色使用。
    Alpha { w: usize, h: usize, px: Vec<u8> },
    /// 普通 RGBA 图片（当前界面没有用到，保留以兼容 egui 的 ImageDelta）。
    Color { w: usize, h: usize, px: Vec<[u8; 4]> },
}

impl Renderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 在绘制前应用纹理增量（全量替换或局部补丁）。
    pub fn apply_deltas(&mut self, delta: &TexturesDelta) {
        for (id, d) in &delta.set {
            self.set_texture(*id, d);
        }
    }

    /// 在绘制后释放纹理。
    pub fn free_textures(&mut self, free: &[TextureId]) {
        for id in free {
            self.textures.remove(id);
        }
    }

    fn set_texture(&mut self, id: TextureId, d: &egui::epaint::ImageDelta) {
        match &d.image {
            ImageData::Font(img) => {
                let [w, h] = img.size;
                if w == 0 || h == 0 || img.pixels.len() < w * h {
                    return;
                }
                if let Some([ox, oy]) = d.pos {
                    let Some(Tex::Alpha { w: tw, h: th, px }) = self.textures.get_mut(&id) else {
                        return;
                    };
                    if ox + w > *tw || oy + h > *th {
                        return;
                    }
                    for row in 0..h {
                        let src = &img.pixels[row * w..(row + 1) * w];
                        let dst = &mut px[(oy + row) * *tw + ox..(oy + row) * *tw + ox + w];
                        for (o, &c) in dst.iter_mut().zip(src.iter()) {
                            *o = coverage_to_u8(c);
                        }
                    }
                } else {
                    // 先移除旧图集再分配新图集，降低图集扩容瞬间的峰值内存。
                    self.textures.remove(&id);
                    let mut px = Vec::with_capacity(w * h);
                    px.extend(img.pixels[..w * h].iter().copied().map(coverage_to_u8));
                    self.textures.insert(id, Tex::Alpha { w, h, px });
                }
            }
            ImageData::Color(img) => {
                let [w, h] = img.size;
                if w == 0 || h == 0 || img.pixels.len() < w * h {
                    return;
                }
                if let Some([ox, oy]) = d.pos {
                    let Some(Tex::Color { w: tw, h: th, px }) = self.textures.get_mut(&id) else {
                        return;
                    };
                    if ox + w > *tw || oy + h > *th {
                        return;
                    }
                    for row in 0..h {
                        for col in 0..w {
                            px[(oy + row) * *tw + ox + col] = img.pixels[row * w + col].to_array();
                        }
                    }
                } else {
                    self.textures.remove(&id);
                    let mut px = Vec::with_capacity(w * h);
                    for &c in &img.pixels[..w * h] {
                        px.push(c.to_array());
                    }
                    self.textures.insert(id, Tex::Color { w, h, px });
                }
            }
        }
    }

    /// 把一帧 egui 网格光栅化并贴到窗口。`w/h` 为窗口客户区物理像素，`ppp` 为物理像素/逻辑点。
    pub fn paint(
        &mut self,
        hwnd: isize,
        w: u32,
        h: u32,
        primitives: &[ClippedPrimitive],
        ppp: f32,
        bg: Option<&crate::bgvideo::Frame>,
    ) {
        if w == 0 || h == 0 || ppp <= 0.0 || !ppp.is_finite() {
            return;
        }
        #[cfg(windows)]
        {
            let need_new = match &self.surface {
                Some(s) => s.w != w || s.h != h,
                None => true,
            };
            if need_new {
                self.surface = None; // 先释放旧 DIB
                self.surface = win::Surface::new(w, h);
            }
            let Some(surface) = self.surface.as_mut() else {
                return;
            };
            let pixels = surface.pixels();
            rasterize_into(pixels, w as i32, h as i32, primitives, ppp, &self.textures, bg);
            surface.present(hwnd as *mut std::ffi::c_void);
        }
        #[cfg(not(windows))]
        {
            let _ = (hwnd, primitives, ppp, bg);
        }
    }
}

/// 把 egui 网格画进 `sw × sh` 的 32bpp 不透明像素缓冲（0xAARRGGBB）。
fn rasterize_into(
    pixels: &mut [u32],
    sw: i32,
    sh: i32,
    primitives: &[ClippedPrimitive],
    ppp: f32,
    textures: &HashMap<TextureId, Tex>,
    bg: Option<&crate::bgvideo::Frame>,
) {
    if let Some(frame) = bg {
        if !fill_background_video(pixels, sw as usize, sh as usize, frame) {
            pixels.fill(BG_PACKED);
        }
    } else {
        pixels.fill(BG_PACKED);
    }
    for cp in primitives {
        let Primitive::Mesh(mesh) = &cp.primitive else {
            continue;
        };
        if mesh.indices.len() < 3 {
            continue;
        }
        // 与 egui_glow 的 set_clip_rect 一致：round 后 clamp。
        let mut cx0 = (cp.clip_rect.min.x * ppp).round() as i32;
        let mut cy0 = (cp.clip_rect.min.y * ppp).round() as i32;
        let mut cx1 = (cp.clip_rect.max.x * ppp).round() as i32;
        let mut cy1 = (cp.clip_rect.max.y * ppp).round() as i32;
        cx0 = cx0.clamp(0, sw);
        cy0 = cy0.clamp(0, sh);
        cx1 = cx1.clamp(cx0, sw);
        cy1 = cy1.clamp(cy0, sh);
        if cx1 <= cx0 || cy1 <= cy0 {
            continue;
        }
        let clip = [cx0, cy0, cx1, cy1];
        let tex = textures.get(&mesh.texture_id);
        raster_mesh(pixels, sw, clip, mesh, ppp, tex);
    }
}

/// 把一帧视频按 cover 方式（等比放大铺满、居中裁切）双线性缩放到整个窗口背景。
/// 颜色通道与 DIB 一致（0xFFRRGGBB），每帧仅 1 次全屏写入；x 方向采样坐标预计算。
fn fill_background_video(dst: &mut [u32], sw: usize, sh: usize, f: &crate::bgvideo::Frame) -> bool {
    if f.w == 0 || f.h == 0 || f.pixels.len() < f.w * f.h || dst.len() < sw * sh || sw == 0 || sh == 0 {
        return false;
    }
    let fw = f.w as f32;
    let fh = f.h as f32;
    let dw = sw as f32;
    let dh = sh as f32;
    let scale = (dw / fw).max(dh / fh);
    let view_w = dw / scale;
    let view_h = dh / scale;
    let off_x = (fw - view_w) * 0.5;
    let off_y = (fh - view_h) * 0.5;
    let max_x = (f.w - 1) as f32;
    let max_y = (f.h - 1) as f32;
    // x 采样坐标（x0, x1, 小数权重 0..256）
    let mut xs: Vec<(usize, usize, u32)> = Vec::with_capacity(sw);
    for x in 0..sw {
        let sx = (off_x + (x as f32 + 0.5) / scale - 0.5).clamp(0.0, max_x);
        let x0 = sx.floor() as usize;
        let x1 = (x0 + 1).min(f.w - 1);
        let fx8 = ((sx - x0 as f32) * 256.0) as u32;
        xs.push((x0, x1, fx8.clamp(0, 256)));
    }
    for y in 0..sh {
        let sy = (off_y + (y as f32 + 0.5) / scale - 0.5).clamp(0.0, max_y);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(f.h - 1);
        let fy8 = (((sy - y0 as f32) * 256.0) as u32).clamp(0, 256);
        let iy0 = 256 - fy8;
        let row0 = &f.pixels[y0 * f.w..(y0 + 1) * f.w];
        let row1 = &f.pixels[y1 * f.w..(y1 + 1) * f.w];
        let out = &mut dst[y * sw..(y + 1) * sw];
        for (x, &(x0, x1, fx8)) in xs.iter().enumerate() {
            let ix0 = 256 - fx8;
            let w00 = ix0 * iy0;
            let w01 = fx8 * iy0;
            let w10 = ix0 * fy8;
            let w11 = fx8 * fy8;
            let p00 = row0[x0];
            let p01 = row0[x1];
            let p10 = row1[x0];
            let p11 = row1[x1];
            let mut c = 0u32;
            for shift in [16u32, 8, 0] {
                let a = (p00 >> shift) & 0xFF;
                let b = (p01 >> shift) & 0xFF;
                let d = (p10 >> shift) & 0xFF;
                let e = (p11 >> shift) & 0xFF;
                let v = (a * w00 + b * w01 + d * w10 + e * w11 + 32768) >> 16;
                c |= v.min(255) << shift;
            }
            out[x] = 0xFF00_0000 | c;
        }
    }
    true
}

#[inline(always)]
fn coverage_to_u8(c: f32) -> u8 {
    if c <= 0.0 {
        0
    } else {
        // 与 epaint::FontImage::srgba_pixels 默认 gamma=0.55 一致。
        let a = c.clamp(0.0, 1.0).powf(0.55) * 255.0 + 0.5;
        a.clamp(0.0, 255.0) as u8
    }
}

#[derive(Clone, Copy)]
struct V {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
    c: [f32; 4],
}

fn raster_mesh(pixels: &mut [u32], sw: i32, clip: [i32; 4], mesh: &Mesh, ppp: f32, tex: Option<&Tex>) {
    let n = mesh.vertices.len();
    for tri in mesh.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n || i1 >= n || i2 >= n {
            continue;
        }
        let mk = |v: &egui::epaint::Vertex| -> V {
            let a = v.color.to_array();
            V {
                x: v.pos.x * ppp,
                y: v.pos.y * ppp,
                u: v.uv.x,
                v: v.uv.y,
                c: [a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32],
            }
        };
        let a = mk(&mesh.vertices[i0]);
        let b = mk(&mesh.vertices[i1]);
        let c = mk(&mesh.vertices[i2]);
        raster_tri(pixels, sw, clip, a, b, c, tex);
    }
}

#[inline(always)]
fn edge_ok(e: f32, dx: f32, dy: f32) -> bool {
    // 左上填充规则：共享边只归其中一个三角形，避免半透明大矩形在斜线处重复混合。
    e > 0.0 || (e == 0.0 && (dy < 0.0 || (dy == 0.0 && dx > 0.0)))
}

#[inline(always)]
fn pack(r: u32, g: u32, b: u32) -> u32 {
    0xFF00_0000 | (r.min(255) << 16) | (g.min(255) << 8) | b.min(255)
}

#[inline(always)]
fn to_u8(x: f32) -> u32 {
    if x <= 0.0 {
        0
    } else if x >= 255.0 {
        255
    } else {
        (x + 0.5) as u32
    }
}

/// 预乘 sRGBA 源像素（0..255）over 目标像素（不透明）。
#[inline(always)]
fn blend_over(dst: u32, sr: f32, sg: f32, sb: f32, sa: f32) -> u32 {
    let r = to_u8(sr);
    let g = to_u8(sg);
    let b = to_u8(sb);
    let ia = to_u8(sa);
    if ia == 0 {
        return dst;
    }
    if ia >= 255 {
        return pack(r, g, b);
    }
    let inv = 255 - ia;
    let dr = ((dst >> 16) & 0xFF) as u32;
    let dg = ((dst >> 8) & 0xFF) as u32;
    let db = (dst & 0xFF) as u32;
    pack(
        r + (dr * inv + 127) / 255,
        g + (dg * inv + 127) / 255,
        b + (db * inv + 127) / 255,
    )
}

#[inline(always)]
fn sample_alpha(px: &[u8], w: usize, h: usize, u: f32, v: f32) -> f32 {
    let fx = u * w as f32 - 0.5;
    let fy = v * h as f32 - 0.5;
    if !fx.is_finite() || !fy.is_finite() {
        return 0.0;
    }
    let x0f = fx.floor();
    let y0f = fy.floor();
    let tx = fx - x0f;
    let ty = fy - y0f;
    let xi = x0f as i32;
    let yi = y0f as i32;
    let x0 = xi.clamp(0, w as i32 - 1) as usize;
    let x1 = (xi + 1).clamp(0, w as i32 - 1) as usize;
    let y0 = yi.clamp(0, h as i32 - 1) as usize;
    let y1 = (yi + 1).clamp(0, h as i32 - 1) as usize;
    let row0 = y0 * w;
    let row1 = y1 * w;
    let a00 = px[row0 + x0] as f32;
    let a10 = px[row0 + x1] as f32;
    let a01 = px[row1 + x0] as f32;
    let a11 = px[row1 + x1] as f32;
    let top = a00 + (a10 - a00) * tx;
    let bot = a01 + (a11 - a01) * tx;
    (top + (bot - top) * ty) * (1.0 / 255.0)
}

#[inline(always)]
fn sample_rgba(px: &[[u8; 4]], w: usize, h: usize, u: f32, v: f32) -> [f32; 4] {
    let fx = u * w as f32 - 0.5;
    let fy = v * h as f32 - 0.5;
    if !fx.is_finite() || !fy.is_finite() {
        return [0.0; 4];
    }
    let x0f = fx.floor();
    let y0f = fy.floor();
    let tx = fx - x0f;
    let ty = fy - y0f;
    let xi = x0f as i32;
    let yi = y0f as i32;
    let x0 = xi.clamp(0, w as i32 - 1) as usize;
    let x1 = (xi + 1).clamp(0, w as i32 - 1) as usize;
    let y0 = yi.clamp(0, h as i32 - 1) as usize;
    let y1 = (yi + 1).clamp(0, h as i32 - 1) as usize;
    let p00 = px[y0 * w + x0];
    let p10 = px[y0 * w + x1];
    let p01 = px[y1 * w + x0];
    let p11 = px[y1 * w + x1];
    let mut out = [0.0f32; 4];
    for ch in 0..4 {
        let a = p00[ch] as f32;
        let top = a + (p10[ch] as f32 - a) * tx;
        let b = p01[ch] as f32;
        let bot = b + (p11[ch] as f32 - b) * tx;
        out[ch] = (top + (bot - top) * ty) * (1.0 / 255.0);
    }
    out
}

#[inline(always)]
fn sample_tex(tex: Option<&Tex>, u: f32, v: f32) -> [f32; 4] {
    match tex {
        None => [1.0, 1.0, 1.0, 1.0],
        Some(Tex::Alpha { w, h, px }) => {
            let a = sample_alpha(px, *w, *h, u, v);
            [a, a, a, a]
        }
        Some(Tex::Color { w, h, px }) => sample_rgba(px, *w, *h, u, v),
    }
}

fn raster_tri(
    px: &mut [u32],
    sw: i32,
    clip: [i32; 4],
    a: V,
    mut b: V,
    mut c: V,
    tex: Option<&Tex>,
) {
    let mut area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if !area.is_finite() || area.abs() < 0.01 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    let minx = a.x.min(b.x).min(c.x);
    let maxx = a.x.max(b.x).max(c.x);
    let miny = a.y.min(b.y).min(c.y);
    let maxy = a.y.max(b.y).max(c.y);
    if !minx.is_finite() || !maxx.is_finite() || !miny.is_finite() || !maxy.is_finite() {
        return;
    }
    // 像素中心 (x+0.5, y+0.5) 落在三角形包围盒内的整数坐标范围。
    let mut x0 = (minx - 0.5).ceil() as i32;
    let mut x1 = (maxx - 0.5).floor() as i32;
    let mut y0 = (miny - 0.5).ceil() as i32;
    let mut y1 = (maxy - 0.5).floor() as i32;
    x0 = x0.max(clip[0]);
    x1 = x1.min(clip[2] - 1);
    y0 = y0.max(clip[1]);
    y1 = y1.min(clip[3] - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    let inv = 1.0 / area;

    // E0 = edge(b, c, p) 对应顶点 a 的权重；E1 = edge(c, a, p)；E2 = edge(a, b, p)。
    let dx0 = c.x - b.x;
    let dy0 = c.y - b.y;
    let dx1 = a.x - c.x;
    let dy1 = a.y - c.y;
    let dx2 = b.x - a.x;
    let dy2 = b.y - a.y;

    let sx = x0 as f32 + 0.5;
    let sy = y0 as f32 + 0.5;
    let mut e0_row = dx0 * (sy - b.y) - dy0 * (sx - b.x);
    let mut e1_row = dx1 * (sy - c.y) - dy1 * (sx - c.x);
    let mut e2_row = dx2 * (sy - a.y) - dy2 * (sx - a.x);

    let white = a.u == 0.0 && a.v == 0.0 && b.u == 0.0 && b.v == 0.0 && c.u == 0.0 && c.v == 0.0;
    let solid = a.c == b.c && b.c == c.c;
    let all_opaque = a.c[3] >= 255.0 && b.c[3] >= 255.0 && c.c[3] >= 255.0;

    // 纯色三角形（不逐像素插值颜色）。
    if white && solid {
        let sr = a.c[0];
        let sg = a.c[1];
        let sb = a.c[2];
        let sa = a.c[3];
        if sa <= 0.0 {
            return;
        }
        if sa >= 255.0 {
            let packed = pack(to_u8(sr), to_u8(sg), to_u8(sb));
            for y in y0..=y1 {
                let (mut e0, mut e1, mut e2) = (e0_row, e1_row, e2_row);
                let row = (y as usize) * (sw as usize);
                for x in x0..=x1 {
                    if edge_ok(e0, dx0, dy0) && edge_ok(e1, dx1, dy1) && edge_ok(e2, dx2, dy2) {
                        px[row + x as usize] = packed;
                    }
                    e0 -= dy0;
                    e1 -= dy1;
                    e2 -= dy2;
                }
                e0_row += dx0;
                e1_row += dx1;
                e2_row += dx2;
            }
        } else {
            for y in y0..=y1 {
                let (mut e0, mut e1, mut e2) = (e0_row, e1_row, e2_row);
                let row = (y as usize) * (sw as usize);
                for x in x0..=x1 {
                    if edge_ok(e0, dx0, dy0) && edge_ok(e1, dx1, dy1) && edge_ok(e2, dx2, dy2) {
                        let idx = row + x as usize;
                        px[idx] = blend_over(px[idx], sr, sg, sb, sa);
                    }
                    e0 -= dy0;
                    e1 -= dy1;
                    e2 -= dy2;
                }
                e0_row += dx0;
                e1_row += dx1;
                e2_row += dx2;
            }
        }
        return;
    }

    // 其余情况需要重心权重（渐变或纹理）。
    for y in y0..=y1 {
        let (mut e0, mut e1, mut e2) = (e0_row, e1_row, e2_row);
        let row = (y as usize) * (sw as usize);
        for x in x0..=x1 {
            if edge_ok(e0, dx0, dy0) && edge_ok(e1, dx1, dy1) && edge_ok(e2, dx2, dy2) {
                let wb = e1 * inv;
                let wc = e2 * inv;
                let r = a.c[0] + wb * (b.c[0] - a.c[0]) + wc * (c.c[0] - a.c[0]);
                let g = a.c[1] + wb * (b.c[1] - a.c[1]) + wc * (c.c[1] - a.c[1]);
                let bl = a.c[2] + wb * (b.c[2] - a.c[2]) + wc * (c.c[2] - a.c[2]);
                let al = a.c[3] + wb * (b.c[3] - a.c[3]) + wc * (c.c[3] - a.c[3]);
                let idx = row + x as usize;
                if white {
                    if all_opaque {
                        px[idx] = pack(to_u8(r), to_u8(g), to_u8(bl));
                    } else {
                        px[idx] = blend_over(px[idx], r, g, bl, al);
                    }
                } else {
                    let u = a.u + wb * (b.u - a.u) + wc * (c.u - a.u);
                    let v = a.v + wb * (b.v - a.v) + wc * (c.v - a.v);
                    let f = sample_tex(tex, u, v);
                    px[idx] = blend_over(px[idx], r * f[0], g * f[1], bl * f[2], al * f[3]);
                }
            }
            e0 -= dy0;
            e1 -= dy1;
            e2 -= dy2;
        }
        e0_row += dx0;
        e1_row += dx1;
        e2_row += dx2;
    }
}

// ============================================================ Win32 GDI 呈现

#[cfg(windows)]
mod win {
    use crate::native::{BOOL, HANDLE, HWND};
    use std::ffi::c_void;
    use std::ptr;

    type HDC = *mut c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetDC(h: HWND) -> HDC;
        fn ReleaseDC(h: HWND, hdc: HDC) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: HDC) -> HDC;
        fn CreateDIBSection(
            hdc: HDC,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            hsection: HANDLE,
            offset: u32,
        ) -> HANDLE;
        fn SelectObject(hdc: HDC, obj: HANDLE) -> HANDLE;
        fn BitBlt(
            hdc_dst: HDC,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            hdc_src: HDC,
            x_src: i32,
            y_src: i32,
            rop: u32,
        ) -> BOOL;
        fn DeleteDC(hdc: HDC) -> BOOL;
        fn DeleteObject(obj: HANDLE) -> BOOL;
    }

    pub struct Surface {
        mem_dc: HDC,
        bitmap: HANDLE,
        old_obj: HANDLE,
        bits: *mut c_void,
        pub w: u32,
        pub h: u32,
    }

    impl Surface {
        pub fn new(w: u32, h: u32) -> Option<Self> {
            if w == 0 || h == 0 || w > i32::MAX as u32 || h > i32::MAX as u32 {
                return None;
            }
            unsafe {
                let screen_dc = GetDC(ptr::null_mut());
                let mem_dc = CreateCompatibleDC(screen_dc);
                if !screen_dc.is_null() {
                    ReleaseDC(ptr::null_mut(), screen_dc);
                }
                if mem_dc.is_null() {
                    return None;
                }
                let bmi = BitmapInfo {
                    header: BitmapInfoHeader {
                        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        bi_width: w as i32,
                        bi_height: -(h as i32), // top-down：内存第 0 行就是屏幕最上面一行
                        bi_planes: 1,
                        bi_bit_count: 32,
                        bi_compression: 0, // BI_RGB
                        bi_size_image: 0,
                        bi_x_pels_per_meter: 0,
                        bi_y_pels_per_meter: 0,
                        bi_clr_used: 0,
                        bi_clr_important: 0,
                    },
                    colors: [0],
                };
                let mut bits: *mut c_void = ptr::null_mut();
                let bitmap = CreateDIBSection(mem_dc, &bmi, 0, &mut bits, ptr::null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    if !bitmap.is_null() {
                        DeleteObject(bitmap);
                    }
                    DeleteDC(mem_dc);
                    return None;
                }
                let old_obj = SelectObject(mem_dc, bitmap);
                Some(Self {
                    mem_dc,
                    bitmap,
                    old_obj,
                    bits,
                    w,
                    h,
                })
            }
        }

        pub fn pixels(&mut self) -> &mut [u32] {
            unsafe { std::slice::from_raw_parts_mut(self.bits as *mut u32, (self.w as usize) * (self.h as usize)) }
        }

        pub fn present(&self, hwnd: HWND) {
            if hwnd.is_null() {
                return;
            }
            unsafe {
                let dc = GetDC(hwnd);
                if !dc.is_null() {
                    BitBlt(dc, 0, 0, self.w as i32, self.h as i32, self.mem_dc, 0, 0, 0x00CC_0020);
                    ReleaseDC(hwnd, dc);
                }
            }
        }
    }

    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                if !self.mem_dc.is_null() {
                    if !self.old_obj.is_null() {
                        SelectObject(self.mem_dc, self.old_obj);
                    }
                    DeleteDC(self.mem_dc);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
            }
        }
    }
}