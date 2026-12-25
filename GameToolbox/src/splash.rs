//! 启动提示动画：右下角淡入一张「掌机拓展工具箱 已启动」卡片，约 2 秒后淡出消失，随后只剩托盘图标。
//! 纯 Win32 分层窗口 + GDI 绘制，不抢焦点、不占任务栏、鼠标可穿透，与 egui 主循环互不阻塞。
use crate::native;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

type HDC = *mut c_void;
type HFONT = *mut c_void;
type HBRUSH = *mut c_void;
type HPEN = *mut c_void;
type HGDIOBJ = *mut c_void;
type HRGN = *mut c_void;

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    f_erase: i32,
    rc_paint: native::RECT,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

static SW: AtomicUsize = AtomicUsize::new(0);
static SH: AtomicUsize = AtomicUsize::new(0);
static SS: AtomicUsize = AtomicUsize::new(0);
static PROG: AtomicUsize = AtomicUsize::new(0);

const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_NCHITTEST: u32 = 0x0084;

const WS_POPUP: u32 = 0x8000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const LWA_ALPHA: u32 = 0x0000_0002;
const TRANSPARENT: i32 = 1;
const HOLLOW_BRUSH: i32 = 5;

#[inline]
fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[link(name = "user32")]
extern "system" {
    fn BeginPaint(hwnd: native::HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hwnd: native::HWND, ps: *const PAINTSTRUCT) -> i32;
    fn GetClientRect(hwnd: native::HWND, rc: *mut native::RECT) -> i32;
    fn FillRect(hdc: HDC, rc: *const native::RECT, brush: HBRUSH) -> i32;
    fn GetStockObject(index: i32) -> HGDIOBJ;
    fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(obj: HGDIOBJ) -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn TextOutW(hdc: HDC, x: i32, y: i32, s: *const u16, len: i32) -> i32;
    fn GetDpiForSystem() -> u32;
    fn SetLayeredWindowAttributes(hwnd: native::HWND, key: u32, alpha: u8, flags: u32) -> i32;
    fn SetWindowRgn(hwnd: native::HWND, rgn: HRGN, redraw: i32) -> i32;
    fn InvalidateRect(hwnd: native::HWND, rc: *const native::RECT, erase: i32) -> i32;
    fn UpdateWindow(hwnd: native::HWND) -> i32;
    fn PeekMessageW(msg: *mut native::MSG, hwnd: native::HWND, min: u32, max: u32, remove: u32) -> i32;
    fn DestroyWindow(hwnd: native::HWND) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: u32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> HFONT;
    fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> HRGN;
    fn RoundRect(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
    fn GetModuleHandleW(name: *const u16) -> native::HANDLE;
    fn Sleep(ms: u32);
}

unsafe fn draw(hdc: HDC, hwnd: native::HWND) {
    let w = SW.load(Ordering::Relaxed) as i32;
    let h = SH.load(Ordering::Relaxed) as i32;
    let s = SS.load(Ordering::Relaxed) as f32 / 1000.0;
    if w <= 0 || h <= 0 {
        return;
    }
    let px = |v: f32| (v * s).round() as i32;

    let mut rc = native::RECT::default();
    GetClientRect(hwnd, &mut rc);

    // 卡片底色
    let bg = CreateSolidBrush(rgb(0x14, 0x16, 0x1B));
    FillRect(hdc, &rc, bg);
    DeleteObject(bg as HGDIOBJ);

    // 细描边圆角卡片
    let radius = px(14.0);
    let border_pen = CreatePen(0, (1.0 * s).max(1.0) as i32, rgb(0x3A, 0x3D, 0x44));
    let hollow = GetStockObject(HOLLOW_BRUSH) as HBRUSH;
    let old_pen = SelectObject(hdc, border_pen as HGDIOBJ);
    let old_brush = SelectObject(hdc, hollow as HGDIOBJ);
    RoundRect(hdc, 0, 0, w, h, radius * 2, radius * 2);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    DeleteObject(border_pen as HGDIOBJ);

    // 左侧 ROG 红图标块
    let ic = px(40.0);
    let ix = px(16.0);
    let iy = (h - ic) / 2;
    let red_pen = CreatePen(0, (1.0 * s).max(1.0) as i32, rgb(0xFF, 0x2D, 0x3A));
    let red_brush = CreateSolidBrush(rgb(0xFF, 0x2D, 0x3A));
    let op = SelectObject(hdc, red_pen as HGDIOBJ);
    let ob = SelectObject(hdc, red_brush as HGDIOBJ);
    RoundRect(hdc, ix, iy, ix + ic, iy + ic, px(10.0) * 2, px(10.0) * 2);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    DeleteObject(red_pen as HGDIOBJ);
    DeleteObject(red_brush as HGDIOBJ);

    // 图标内白色闪电形标记（两段斜杠拼成的 ROG 风格小图案）
    let white_brush = CreateSolidBrush(rgb(0xF2, 0xF5, 0xF8));
    let mark_x = ix + px(12.0);
    let mark_y = iy + px(10.0);
    let b1 = native::RECT {
        left: mark_x,
        top: mark_y,
        right: mark_x + px(6.0),
        bottom: mark_y + px(20.0),
    };
    FillRect(hdc, &b1, white_brush);
    let b2 = native::RECT {
        left: mark_x + px(11.0),
        top: mark_y,
        right: mark_x + px(17.0),
        bottom: mark_y + px(13.0),
    };
    FillRect(hdc, &b2, white_brush);
    DeleteObject(white_brush as HGDIOBJ);

    SetBkMode(hdc, TRANSPARENT);
    let face = native::wide("Microsoft YaHei UI");

    // 主标题
    let title = native::wide("掌机拓展工具箱 已启动");
    let f_title = CreateFontW(
        -px(21.0),
        0,
        0,
        0,
        700,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face.as_ptr(),
    );
    let old_font = SelectObject(hdc, f_title as HGDIOBJ);
    SetTextColor(hdc, rgb(0xF2, 0xF5, 0xF8));
    TextOutW(hdc, px(68.0), px(15.0), title.as_ptr(), title.len() as i32 - 1);

    // 副标题
    let sub = native::wide("已驻留系统托盘 · 点击图标展开右侧面板");
    let f_sub = CreateFontW(
        -px(11.0),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face.as_ptr(),
    );
    SelectObject(hdc, f_sub as HGDIOBJ);
    SetTextColor(hdc, rgb(0x9A, 0xA1, 0xAB));
    TextOutW(hdc, px(68.0), px(46.0), sub.as_ptr(), sub.len() as i32 - 1);
    SelectObject(hdc, old_font);
    DeleteObject(f_title as HGDIOBJ);
    DeleteObject(f_sub as HGDIOBJ);

    // 底部 ROG 红进度条（启动动画）
    let prog = PROG.load(Ordering::Relaxed) as i32;
    let pw = (w as f32 * (prog as f32 / 1000.0).clamp(0.0, 1.0)).round() as i32;
    if pw > 0 {
        let bar = native::RECT {
            left: 0,
            top: h - px(3.0),
            right: pw,
            bottom: h,
        };
        let rb = CreateSolidBrush(rgb(0xFF, 0x2D, 0x3A));
        FillRect(hdc, &bar, rb);
        DeleteObject(rb as HGDIOBJ);
    }
}

unsafe extern "system" fn splash_wnd_proc(
    hwnd: native::HWND,
    msg: u32,
    wp: native::WPARAM,
    lp: native::LPARAM,
) -> native::LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => -1, // 鼠标穿透
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                draw(hdc, hwnd);
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => native::DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 在后台线程播放一次启动提示动画（约 2.05 秒）。
pub fn spawn() {
    thread::spawn(|| unsafe {
        let dpi = GetDpiForSystem();
        let dpi = if dpi == 0 { 96 } else { dpi };
        let scale = (dpi as f32 / 96.0).clamp(1.0, 3.0);
        let s = (scale * 1000.0) as usize;
        let w = (360.0 * scale).round() as usize;
        let h = (76.0 * scale).round() as usize;
        SW.store(w, Ordering::Relaxed);
        SH.store(h, Ordering::Relaxed);
        SS.store(s, Ordering::Relaxed);

        let hinst = GetModuleHandleW(ptr::null());
        let class = native::wide("GameToolboxSplashWnd");
        let wc = native::WNDCLASSEXW {
            cb_size: std::mem::size_of::<native::WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(splash_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: ptr::null_mut(),
            h_cursor: ptr::null_mut(),
            hbr_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        let _ = native::RegisterClassExW(&wc);

        let wa = native::work_area();
        let margin = (22.0 * scale).round() as i32;
        let x = (wa.right - margin - w as i32).max(wa.left);
        let y = (wa.bottom - margin - h as i32).max(wa.top);
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let hwnd = native::CreateWindowExW(
            ex,
            class.as_ptr(),
            native::wide("掌机拓展工具箱 已启动").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w as i32,
            h as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        let r = (14.0 * scale).round() as i32;
        let rgn = CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, r * 2, r * 2);
        if !rgn.is_null() {
            SetWindowRgn(hwnd, rgn, 1);
        }
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);

        const FADE_IN: f32 = 220.0;
        const HOLD_END: f32 = 1680.0;
        const TOTAL: f32 = 2050.0;

        let start = GetTickCount64();
        loop {
            let t = GetTickCount64().saturating_sub(start) as f32;
            if t >= TOTAL {
                break;
            }
            let alpha = if t < FADE_IN {
                (t / FADE_IN * 255.0) as u8
            } else if t < HOLD_END {
                255
            } else {
                (((TOTAL - t) / (TOTAL - HOLD_END)) * 255.0).clamp(0.0, 255.0) as u8
            };
            let prog = ((t / TOTAL) * 1000.0) as usize;
            PROG.store(prog, Ordering::Relaxed);
            SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
            InvalidateRect(hwnd, ptr::null(), 0);
            UpdateWindow(hwnd);

            let mut msg: native::MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) > 0 {
                let _ = native::TranslateMessage(&msg);
                let _ = native::DispatchMessageW(&msg);
            }
            Sleep(15);
        }
        DestroyWindow(hwnd);
    });
}