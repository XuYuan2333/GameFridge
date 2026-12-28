//! 休眠倒计时全屏透明遮罩（独立线程 + Win32 分层窗口 + CPU 光栅）。
//!
//! 流程：App 在“长按冻结”达到设定秒数且冻结成功后调用 [`start_countdown`]；
//! 本模块创建一个覆盖全屏（含任务栏）的 WS_EX_LAYERED | WS_EX_TOPMOST 透明窗口：
//! - 整屏黑色半透明遮罩（alpha 150）
//! - 居中大圆形倒计时（ROG 红进度环 + 中央剩余秒数）
//! - 下方一个“取消”按钮 + 提示文字
//!
//! 任意时刻：点击/触摸屏幕任意位置、按任意键盘键、任意鼠标键、任意手柄键（上升沿，忽略长按冻结时还没松开的 A 键）都会取消。
//! 倒计时（秒数由设置页配置）走完则销毁遮罩并调用 `SetSuspendState` 进入系统睡眠（游戏保持冻结，唤醒即恢复）。
//!
//! 取消 / 睡眠唤醒 / 睡眠失败 会通过 channel 回传 [`SleepOutcome`] 给 App，由 App 恢复热键与宏引擎。
use crate::input;
use crate::native::{self, BOOL, HANDLE, HWND, LPARAM, LRESULT, MSG, WPARAM};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL_FLAG: AtomicBool = AtomicBool::new(false);

/// 倒计时遮罩是否正在进行（宏引擎据此屏蔽触发，避免在遮罩期间的输入误触旧宏）。
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepOutcome {
    /// 用户在倒计时内取消（游戏保持冻结）
    Cancelled,
    /// 系统已从睡眠唤醒
    Sleeping,
    /// 睡眠调用失败
    SleepFailed,
}

/// 启动倒计时遮罩（`countdown_secs` 秒，设置页可调）；`screen` 为要覆盖的显示器全屏矩形（含任务栏）。
/// 重复调用会被忽略（前一个倒计时仍有效）。
pub fn start_countdown(
    ctx: egui::Context,
    tx: Sender<SleepOutcome>,
    countdown_secs: f32,
    screen: native::RECT,
) {
    if ACTIVE.swap(true, Ordering::SeqCst) {
        return;
    }
    CANCEL_FLAG.store(false, Ordering::SeqCst);
    let total = countdown_secs.clamp(1.0, 60.0);
    thread::spawn(move || {
        let outcome = run_overlay(&ctx, &tx, total, screen);
        ACTIVE.store(false, Ordering::SeqCst);
        let _ = tx.send(outcome);
        ctx.request_repaint();
    });
}

// ============================================================ Win32 FFI（本模块自用，避免污染 native.rs）

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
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
#[derive(Clone, Copy, Default)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Luid {
    low: u32,
    high: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LuidAndAttributes {
    luid: Luid,
    attributes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TokenPrivileges {
    count: u32,
    privs: [LuidAndAttributes; 1],
}

type Hdc = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HANDLE;
    fn Sleep(ms: u32);
    fn GetCurrentProcess() -> HANDLE;
    fn CloseHandle(h: HANDLE) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const native::WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HANDLE,
        instance: HANDLE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    fn TranslateMessage(msg: *const MSG) -> BOOL;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn DestroyWindow(h: HWND) -> BOOL;
    fn SetFocus(h: HWND) -> HWND;
    fn GetDC(h: HWND) -> Hdc;
    fn ReleaseDC(h: HWND, hdc: Hdc) -> i32;
    fn UpdateLayeredWindow(
        hwnd: HWND,
        hdc_dst: Hdc,
        ppt_dst: *mut Point,
        psize: *mut Size,
        hdc_src: Hdc,
        ppt_src: *mut Point,
        cr_key: u32,
        pblend: *mut BlendFunction,
        flags: u32,
    ) -> BOOL;
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn SetThreadDpiAwarenessContext(ctx: isize) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn CreateDIBSection(
        hdc: Hdc,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        hsection: HANDLE,
        offset: u32,
    ) -> HANDLE;
    fn SelectObject(hdc: Hdc, obj: HANDLE) -> HANDLE;
    fn DeleteDC(hdc: Hdc) -> BOOL;
    fn DeleteObject(obj: HANDLE) -> BOOL;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: HANDLE, desired_access: u32, token: *mut HANDLE) -> BOOL;
    fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut Luid) -> BOOL;
    fn AdjustTokenPrivileges(
        token: HANDLE,
        disable_all: BOOL,
        new_state: *const TokenPrivileges,
        buf_len: u32,
        prev: *mut c_void,
        ret_len: *mut u32,
    ) -> BOOL;
}

#[link(name = "powrprof")]
extern "system" {
    fn SetSuspendState(hibernate: u8, force: u8, disable_wake: u8) -> u8;
}

// ============================================================ 窗口过程

const WS_POPUP: u32 = 0x8000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_POINTERDOWN: u32 = 0x0246;

unsafe extern "system" fn overlay_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // 任意鼠标键 / 触摸 / 指针按下：取消
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_POINTERDOWN => {
            CANCEL_FLAG.store(true, Ordering::SeqCst);
            0
        }
        // 任意键盘键按下：取消
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            CANCEL_FLAG.store(true, Ordering::SeqCst);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ============================================================ 系统睡眠

fn enable_shutdown_privilege() -> bool {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), 0x0028, &mut token) == 0 {
            return false;
        }
        let mut luid = Luid::default();
        let name = native::wide("SeShutdownPrivilege");
        if LookupPrivilegeValueW(ptr::null(), name.as_ptr(), &mut luid) == 0 {
            CloseHandle(token);
            return false;
        }
        let tp = TokenPrivileges {
            count: 1,
            privs: [LuidAndAttributes {
                luid,
                attributes: 0x0000_0002,
            }],
        };
        let ok = AdjustTokenPrivileges(token, 0, &tp, 0, ptr::null_mut(), ptr::null_mut());
        let err = GetLastError();
        CloseHandle(token);
        ok != 0 && err == 0
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

/// 进入系统睡眠（S3 / 现代待机；游戏进程保持冻结，唤醒即可继续）。
/// 若要改成 S4 真休眠（写盘、恢复较慢），把第一个参数改为 1。
fn system_sleep() -> bool {
    let _ = enable_shutdown_privilege();
    unsafe { SetSuspendState(0, 0, 0) != 0 }
}

// ============================================================ 字体与软件光栅

struct Fonts {
    bold: Option<FontVec>,
    regular: Option<FontVec>,
}

impl Fonts {
    fn load() -> Self {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        let dir = format!("{}\\Fonts\\", windir);
        let load = |names: &[&str]| -> Option<FontVec> {
            for n in names {
                if let Ok(bytes) = std::fs::read(format!("{}{}", dir, n)) {
                    if let Ok(f) = FontVec::try_from_vec_and_index(bytes, 0) {
                        return Some(f);
                    }
                }
            }
            None
        };
        let bold = load(&["msyhbd.ttc", "msyhbd.ttf", "simhei.ttf"]);
        let regular = load(&["msyh.ttc", "msyh.ttf", "simhei.ttf"]);
        Fonts { bold, regular }
    }

    fn bold_font(&self) -> Option<&FontVec> {
        self.bold.as_ref().or(self.regular.as_ref())
    }

    fn regular_font(&self) -> Option<&FontVec> {
        self.regular.as_ref().or(self.bold.as_ref())
    }
}

/// 在 premultiplied BGRA 缓冲上以 source-over 混合一个像素。
#[inline]
fn blend_px(buf: &mut [u32], idx: usize, r: u32, g: u32, b: u32, a: u32) {
    if a == 0 {
        return;
    }
    let dst = buf[idx];
    let da = (dst >> 24) & 0xFF;
    let inv = 255 - a;
    let sr = (r * a + 127) / 255;
    let sg = (g * a + 127) / 255;
    let sb = (b * a + 127) / 255;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let or = (sr + (dr * inv + 127) / 255).min(255);
    let og = (sg + (dg * inv + 127) / 255).min(255);
    let ob = (sb + (db * inv + 127) / 255).min(255);
    let oa = (a + (da * inv + 127) / 255).min(255);
    buf[idx] = ob | (og << 8) | (or << 16) | (oa << 24);
}

fn fill_circle(buf: &mut [u32], w: i32, h: i32, cx: f32, cy: f32, r: f32, color: (u32, u32, u32), alpha: u8) {
    let x0 = ((cx - r - 1.0).floor() as i32).max(0);
    let x1 = ((cx + r + 1.0).ceil() as i32).min(w - 1);
    let y0 = ((cy - r - 1.0).floor() as i32).max(0);
    let y1 = ((cy + r + 1.0).ceil() as i32).min(h - 1);
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = ((alpha as f32) * cov).round() as u32;
                blend_px(buf, (y * w + x) as usize, color.0, color.1, color.2, a);
            }
        }
    }
}

/// 环形轨道 / 进度弧。角度以正上方为 0、顺时针为正（弧度）。`arc_len = None` 表示整圆。
fn stroke_ring(
    buf: &mut [u32],
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    color: (u32, u32, u32),
    alpha: u8,
    arc_len: Option<f32>,
) {
    let outer = radius + thickness * 0.5 + 1.0;
    let x0 = ((cx - outer).floor() as i32).max(0);
    let x1 = ((cx + outer).ceil() as i32).min(w - 1);
    let y0 = ((cy - outer).floor() as i32).max(0);
    let y1 = ((cy + outer).ceil() as i32).min(h - 1);
    let half = thickness * 0.5;
    let two_pi = std::f32::consts::PI * 2.0;
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring = (half + 0.5 - (dist - radius).abs()).clamp(0.0, 1.0);
            if ring <= 0.0 {
                continue;
            }
            let mut a = ring;
            if let Some(len) = arc_len {
                if len <= 0.0001 {
                    continue;
                }
                if len < two_pi - 0.002 {
                    let mut ang = dx.atan2(-dy);
                    if ang < 0.0 {
                        ang += two_pi;
                    }
                    if ang >= len {
                        continue;
                    }
                    // 弧尾 1px 抗锯齿渐隐
                    a *= ((len - ang) * radius).clamp(0.0, 1.0);
                    if a <= 0.0 {
                        continue;
                    }
                }
            }
            let alpha = ((alpha as f32) * a).round() as u32;
            blend_px(buf, (y * w + x) as usize, color.0, color.1, color.2, alpha);
        }
    }
}

/// 圆角矩形（中心 + 半宽半高）。`stroke` 为 0 表示实心，>0 表示描边（用 thickness 像素宽的环）。
fn round_rect(
    buf: &mut [u32],
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
    hw: f32,
    hh: f32,
    radius: f32,
    color: (u32, u32, u32),
    alpha: u8,
    stroke: f32,
) {
    let x0 = ((cx - hw - 1.0).floor() as i32).max(0);
    let x1 = ((cx + hw + 1.0).ceil() as i32).min(w - 1);
    let y0 = ((cy - hh - 1.0).floor() as i32).max(0);
    let y1 = ((cy + hh + 1.0).ceil() as i32).min(h - 1);
    let r = radius.min(hw).min(hh);
    for y in y0..=y1 {
        let py = (y as f32 + 0.5 - cy).abs();
        for x in x0..=x1 {
            let px = (x as f32 + 0.5 - cx).abs();
            let qx = (px - (hw - r)).max(0.0);
            let qy = (py - (hh - r)).max(0.0);
            let d = (qx * qx + qy * qy).sqrt() + (px - (hw - r)).max(py - (hh - r)).min(0.0) - r;
            let cov = if stroke <= 0.0 {
                (0.5 - d).clamp(0.0, 1.0)
            } else {
                // 内缩 stroke 的描边：|d + stroke/2| <= stroke/2
                let half = stroke * 0.5;
                (half + 0.5 - (d + half).abs()).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                let a = ((alpha as f32) * cov).round() as u32;
                blend_px(buf, (y * w + x) as usize, color.0, color.1, color.2, a);
            }
        }
    }
}

/// 居中绘制一行文字（baseline 由字高估算，视觉居中）。
fn draw_text(
    buf: &mut [u32],
    w: i32,
    h: i32,
    font: &FontVec,
    text: &str,
    px: f32,
    cx: f32,
    cy: f32,
    color: (u32, u32, u32),
    alpha: u8,
) {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let mut total = 0.0f32;
    for ch in text.chars() {
        total += scaled.h_advance(font.glyph_id(ch));
    }
    let mut pen_x = cx - total * 0.5;
    let baseline_y = cy + px * 0.36;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let glyph = id.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline_y));
        if let Some(og) = font.outline_glyph(glyph) {
            let b = og.px_bounds();
            let ox = b.min.x as i32;
            let oy = b.min.y as i32;
            og.draw(|gx, gy, cov| {
                let x = ox + gx as i32;
                let y = oy + gy as i32;
                if x >= 0 && y >= 0 && x < w && y < h {
                    let a = ((cov * alpha as f32).clamp(0.0, 1.0) * 255.0).round() as u32;
                    blend_px(buf, (y * w + x) as usize, color.0, color.1, color.2, a);
                }
            });
        }
        pen_x += scaled.h_advance(id);
    }
}

fn draw_centered_text(
    buf: &mut [u32],
    w: i32,
    h: i32,
    font: Option<&FontVec>,
    text: &str,
    px: f32,
    cx: f32,
    cy: f32,
    color: (u32, u32, u32),
    alpha: u8,
) {
    if let Some(f) = font {
        draw_text(buf, w, h, f, text, px, cx, cy, color, alpha);
    }
}

/// 整帧绘制：全屏压暗 + 中央圆形倒计时 + 取消按钮 + 提示。
fn draw_frame(pixels: &mut [u32], w: i32, h: i32, fonts: &Fonts, remaining: f32, countdown_secs: f32) {
    // 1) 全屏半透明黑底（premultiplied：RGB=0，A=150）
    pixels.fill(150u32 << 24);

    let s = (h as f32 / 1080.0).clamp(0.5, 3.0);
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5 - 18.0 * s;
    let r = 132.0 * s;

    // 2) 圆形底板 + 外圈
    fill_circle(pixels, w, h, cx, cy, r, (0x16, 0x18, 0x1F), 246);
    // 轻微外发光边
    stroke_ring(pixels, w, h, cx, cy, r + 1.5 * s, 1.5 * s, (0x4A, 0x52, 0x63), 130, None);

    // 3) 进度环
    let ring_r = r - 10.5 * s;
    let ring_w = 12.0 * s;
    stroke_ring(pixels, w, h, cx, cy, ring_r, ring_w, (0x2B, 0x30, 0x3B), 255, None);
    let frac = (remaining / countdown_secs.max(1.0)).clamp(0.0, 1.0);
    if frac > 0.0 {
        let arc = std::f32::consts::PI * 2.0 * frac;
        stroke_ring(pixels, w, h, cx, cy, ring_r, ring_w, (0xFF, 0x2D, 0x3A), 255, Some(arc));
    }

    // 4) 中央剩余秒数
    let secs = remaining.ceil().clamp(1.0, countdown_secs.max(1.0)) as i32;
    let num = format!("{}", secs);
    draw_centered_text(
        pixels,
        w,
        h,
        fonts.bold_font(),
        &num,
        122.0 * s,
        cx,
        cy - 2.0 * s,
        (0xF4, 0xF6, 0xFA),
        255,
    );

    // 5) 圆下说明
    draw_centered_text(
        pixels,
        w,
        h,
        fonts.regular_font(),
        "秒后进入休眠",
        18.0 * s,
        cx,
        cy + r + 34.0 * s,
        (0xD2, 0xD7, 0xE2),
        235,
    );

    // 6) 取消按钮
    let btn_cy = cy + r + 106.0 * s;
    let btn_hw = 112.0 * s;
    let btn_hh = 30.0 * s;
    let btn_r = 15.0 * s;
    round_rect(pixels, w, h, cx, btn_cy, btn_hw + 1.5 * s, btn_hh + 1.5 * s, btn_r + 1.5 * s, (0x5E, 0x67, 0x7A), 230, 0.0);
    round_rect(pixels, w, h, cx, btn_cy, btn_hw, btn_hh, btn_r, (0x27, 0x2D, 0x39), 250, 0.0);
    draw_centered_text(
        pixels,
        w,
        h,
        fonts.bold_font(),
        "取消",
        21.0 * s,
        cx,
        btn_cy - 0.5 * s,
        (0xFF, 0xFF, 0xFF),
        255,
    );

    // 7) 底部提示
    draw_centered_text(
        pixels,
        w,
        h,
        fonts.regular_font(),
        "点击屏幕任意位置，或按任意键 / 鼠标键 / 手柄键取消",
        15.0 * s,
        cx,
        cy + r + 168.0 * s,
        (0xB4, 0xBC, 0xCA),
        225,
    );
}

// ============================================================ 遮罩主流程

fn key_down_vk(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

fn run_overlay(
    _ctx: &egui::Context,
    _tx: &Sender<SleepOutcome>,
    countdown_secs: f32,
    rect: native::RECT,
) -> SleepOutcome {
    unsafe {
        // 遮罩线程独立做 Per-Monitor V2 感知，全屏矩形与像素尺寸按物理像素计（避免 150% 缩放全屏错位）。
        let _ = SetThreadDpiAwarenessContext(-4);
    }
    let w = (rect.right - rect.left).max(640);
    let h = (rect.bottom - rect.top).max(480);
    let x = rect.left;
    let y = rect.top;

    let fonts = Fonts::load();

    let class_name = native::wide("GameToolboxSleepOverlay");
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let wc = native::WNDCLASSEXW {
        cb_size: std::mem::size_of::<native::WNDCLASSEXW>() as u32,
        style: 0,
        lpfn_wnd_proc: Some(overlay_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: ptr::null_mut(),
        h_cursor: ptr::null_mut(),
        hbr_background: ptr::null_mut(),
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: ptr::null_mut(),
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 && unsafe { GetLastError() } != 1410 {
        // 注册失败（非“类已存在”）：无法显示遮罩，不进入睡眠
        return SleepOutcome::SleepFailed;
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            native::wide("GameToolbox 休眠倒计时").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return SleepOutcome::SleepFailed;
    }

    // 32bpp top-down DIB + 内存 DC，交给 UpdateLayeredWindow 做整屏透明合成
    struct Gdi {
        mem_dc: Hdc,
        bitmap: HANDLE,
        old_obj: HANDLE,
        bits: *mut c_void,
    }
    let gdi = unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w,
                bi_height: -h, // top-down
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
        if !screen_dc.is_null() {
            ReleaseDC(ptr::null_mut(), screen_dc);
        }
        if mem_dc.is_null() || bitmap.is_null() || bits.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !mem_dc.is_null() {
                DeleteDC(mem_dc);
            }
            DestroyWindow(hwnd);
            return SleepOutcome::SleepFailed;
        }
        let old_obj = SelectObject(mem_dc, bitmap);
        Gdi {
            mem_dc,
            bitmap,
            old_obj,
            bits,
        }
    };

    let pixels: &mut [u32] =
        unsafe { std::slice::from_raw_parts_mut(gdi.bits as *mut u32, (w as usize) * (h as usize)) };

    // 先铺第一帧，再置顶并抢前台 + 焦点（键盘取消与遮罩命中都需要）
    draw_frame(pixels, w, h, &fonts, countdown_secs, countdown_secs);
    unsafe {
        let mut dst = Point { x, y };
        let mut size = Size { cx: w, cy: h };
        let mut src = Point { x: 0, y: 0 };
        let mut blend = BlendFunction {
            blend_op: 0, // AC_SRC_OVER
            blend_flags: 0,
            source_constant_alpha: 255,
            alpha_format: 1, // AC_SRC_ALPHA
        };
        UpdateLayeredWindow(
            hwnd,
            ptr::null_mut(),
            &mut dst,
            &mut size,
            gdi.mem_dc,
            &mut src,
            0,
            &mut blend,
            2, // ULW_ALPHA
        );
    }
    native::show_panel_window(hwnd, x, y, w, h, true);
    unsafe {
        let _ = SetFocus(hwnd);
    }

    // 输入基线：遮罩出现时已经按住的键 / 鼠标键 / 手柄键不立即取消（例如长按冻结时还没松开的 A 键或 Enter）
    let mut key_prev = [false; 256];
    for vk in 1..=254u32 {
        key_prev[vk as usize] = key_down_vk(vk as i32);
    }
    let mut pad_prev = input::read_all_pads_raw();

    let start = Instant::now();
    let mut last_draw = Instant::now() - Duration::from_millis(60);
    let mut outcome = SleepOutcome::SleepFailed;
    let mut time_up = false;

    loop {
        // 抽取窗口消息（鼠标 / 触摸 / 键盘按下会在窗口过程里置 CANCEL_FLAG）
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if CANCEL_FLAG.load(Ordering::SeqCst) {
            outcome = SleepOutcome::Cancelled;
            break;
        }

        // 全局异步按键检测：即使遮罩窗口没能拿到焦点，任意新按下的键盘键 / 鼠标键也能取消
        let mut any_key_new = false;
        for vk in 1..=254u32 {
            let down = key_down_vk(vk as i32);
            if down && !key_prev[vk as usize] {
                any_key_new = true;
            }
            key_prev[vk as usize] = down;
        }
        if any_key_new {
            outcome = SleepOutcome::Cancelled;
            break;
        }

        // 手柄：任意槽位任意新按键（上升沿）取消；不含摇杆，避免漂移误取消
        let pads = input::read_all_pads_raw();
        let mut pad_new = false;
        for i in 0..4 {
            if pads[i] & !pad_prev[i] != 0 {
                pad_new = true;
            }
        }
        pad_prev = pads;
        if pad_new {
            outcome = SleepOutcome::Cancelled;
            break;
        }

        let elapsed = start.elapsed().as_secs_f32();
        let remaining = (countdown_secs - elapsed).max(0.0);

        if last_draw.elapsed() >= Duration::from_millis(33) || remaining <= 0.0 {
            draw_frame(pixels, w, h, &fonts, remaining, countdown_secs);
            unsafe {
                let mut dst = Point { x, y };
                let mut size = Size { cx: w, cy: h };
                let mut src = Point { x: 0, y: 0 };
                let mut blend = BlendFunction {
                    blend_op: 0,
                    blend_flags: 0,
                    source_constant_alpha: 255,
                    alpha_format: 1,
                };
                UpdateLayeredWindow(
                    hwnd,
                    ptr::null_mut(),
                    &mut dst,
                    &mut size,
                    gdi.mem_dc,
                    &mut src,
                    0,
                    &mut blend,
                    2,
                );
            }
            last_draw = Instant::now();
        }

        if remaining <= 0.0 {
            time_up = true;
            break;
        }
        unsafe {
            Sleep(8);
        }
    }

    // 收尾：先销毁遮罩窗口，再进入睡眠（否则唤醒后遮罩还在）
    unsafe {
        DestroyWindow(hwnd);
        if !gdi.old_obj.is_null() {
            SelectObject(gdi.mem_dc, gdi.old_obj);
        }
        DeleteObject(gdi.bitmap);
        DeleteDC(gdi.mem_dc);
    }
    if time_up {
        outcome = if system_sleep() {
            SleepOutcome::Sleeping
        } else {
            SleepOutcome::SleepFailed
        };
    }
    outcome
}