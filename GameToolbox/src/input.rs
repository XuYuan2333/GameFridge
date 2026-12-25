//! 输入线程：XInput 手柄轮询（60ms，带方向键长按连发）+ 全局热键隐藏消息窗口。
//! 两个线程都在后台跑，只在有事件时通过 channel 唤醒 UI 重绘 —— 界面空闲时不占 CPU。
use crate::native;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

// ============================================================ 手柄

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadAction {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    Start,
    Back,
    LB,
    RB,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn xinput_api() -> Option<XInputGetStateFn> {
    static API: OnceLock<Option<usize>> = OnceLock::new();
    let p = API.get_or_init(|| {
        for dll in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll"] {
            unsafe {
                let h = native::LoadLibraryW(native::wide(dll).as_ptr());
                if h.is_null() {
                    continue;
                }
                let f = native::GetProcAddress(h, native::wide_bytes_pub("XInputGetState").as_ptr());
                if !f.is_null() {
                    return Some(f as usize);
                }
            }
        }
        None
    });
    p.map(|addr| unsafe { std::mem::transmute::<usize, XInputGetStateFn>(addr) })
}

fn read_pad() -> Option<XInputGamepad> {
    let f = xinput_api()?;
    for i in 0..4u32 {
        let mut st = XInputState::default();
        if unsafe { f(i, &mut st) } == 0 {
            return Some(st.gamepad);
        }
    }
    None
}

const PAD_ACTIONS: [(PadAction, u16, bool); 12] = [
    (PadAction::Up, 0x0001, true),
    (PadAction::Down, 0x0002, true),
    (PadAction::Left, 0x0004, true),
    (PadAction::Right, 0x0008, true),
    (PadAction::A, 0x1000, false),
    (PadAction::B, 0x2000, false),
    (PadAction::X, 0x4000, false),
    (PadAction::Y, 0x8000, false),
    (PadAction::LB, 0x0100, true),
    (PadAction::RB, 0x0200, true),
    (PadAction::Start, 0x0010, false),
    (PadAction::Back, 0x0020, false),
];

fn pad_bits(pad: &XInputGamepad) -> u16 {
    let mut bits = pad.buttons;
    const STICK_DEAD: i16 = 20000;
    if pad.thumb_ly > STICK_DEAD {
        bits |= 0x0001;
    } else if pad.thumb_ly < -STICK_DEAD {
        bits |= 0x0002;
    }
    if pad.thumb_lx < -STICK_DEAD {
        bits |= 0x0004;
    } else if pad.thumb_lx > STICK_DEAD {
        bits |= 0x0008;
    }
    bits
}

/// 后台手柄轮询线程：按下立即发事件；方向键 / LB / RB 长按 380ms 后每 120ms 连发。
pub fn spawn_pad_thread(ctx: egui::Context, tx: mpsc::Sender<PadAction>) {
    thread::spawn(move || {
        let mut prev_bits: u16 = 0;
        let mut next_repeat = [Instant::now(); 12];
        loop {
            let raw = read_pad().map(|p| pad_bits(&p)).unwrap_or(0);
            let now = Instant::now();
            let mut any_pressed = false;
            for (i, (action, bit, repeatable)) in PAD_ACTIONS.iter().enumerate() {
                let down = raw & bit != 0;
                let was = prev_bits & bit != 0;
                if down {
                    any_pressed = true;
                    if !was {
                        let _ = tx.send(*action);
                        next_repeat[i] = now + Duration::from_millis(380);
                        let _ = ctx.request_repaint();
                    } else if *repeatable && now >= next_repeat[i] {
                        let _ = tx.send(*action);
                        next_repeat[i] = now + Duration::from_millis(120);
                        let _ = ctx.request_repaint();
                    }
                }
            }
            prev_bits = raw;
            thread::sleep(Duration::from_millis(if any_pressed { 30 } else { 100 }));
        }
    });
}

// ============================================================ 全局热键

#[derive(Clone, Copy, Debug)]
pub struct HotkeyCfg {
    pub freeze_mods: u32,
    pub freeze_key: u32,
    pub limit_mods: u32,
    pub limit_key: u32,
    pub suspended: bool,
}

pub type SharedHotkeyCfg = Arc<Mutex<HotkeyCfg>>;

#[derive(Clone, Debug)]
pub enum HotkeyEvent {
    Freeze,
    Limit,
    RegisterFailed { freeze: bool },
}

struct HotkeyGlobals {
    ctx: egui::Context,
    tx: mpsc::Sender<HotkeyEvent>,
    cfg: SharedHotkeyCfg,
}

static HOTKEY_GLOBALS: OnceLock<HotkeyGlobals> = OnceLock::new();

const HOTKEY_ID_FREEZE: i32 = 1;
const HOTKEY_ID_LIMIT: i32 = 2;

unsafe fn apply_hotkeys(hwnd: native::HWND) {
    let Some(g) = HOTKEY_GLOBALS.get() else { return };
    native::UnregisterHotKey(hwnd, HOTKEY_ID_FREEZE);
    native::UnregisterHotKey(hwnd, HOTKEY_ID_LIMIT);
    let cfg = *g.cfg.lock().unwrap();
    if cfg.suspended {
        return;
    }
    let ok_f = native::RegisterHotKey(
        hwnd,
        HOTKEY_ID_FREEZE,
        cfg.freeze_mods | native::MOD_NOREPEAT,
        cfg.freeze_key,
    ) != 0;
    if !ok_f {
        let _ = g.tx.send(HotkeyEvent::RegisterFailed { freeze: true });
        let _ = g.ctx.request_repaint();
    }
    let ok_l = native::RegisterHotKey(
        hwnd,
        HOTKEY_ID_LIMIT,
        cfg.limit_mods | native::MOD_NOREPEAT,
        cfg.limit_key,
    ) != 0;
    if !ok_l {
        let _ = g.tx.send(HotkeyEvent::RegisterFailed { freeze: false });
        let _ = g.ctx.request_repaint();
    }
}

unsafe extern "system" fn hotkey_wnd_proc(
    hwnd: native::HWND,
    msg: u32,
    wp: native::WPARAM,
    lp: native::LPARAM,
) -> native::LRESULT {
    match msg {
        native::WM_HOTKEY => {
            if let Some(g) = HOTKEY_GLOBALS.get() {
                let ev = match wp as i32 {
                    HOTKEY_ID_FREEZE => Some(HotkeyEvent::Freeze),
                    HOTKEY_ID_LIMIT => Some(HotkeyEvent::Limit),
                    _ => None,
                };
                if let Some(ev) = ev {
                    let _ = g.tx.send(ev);
                    let _ = g.ctx.request_repaint();
                }
            }
            0
        }
        native::WM_APP_RELOAD => {
            apply_hotkeys(hwnd);
            0
        }
        _ => native::DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 创建隐藏消息窗口并注册热键。返回 hwnd 槽（用于之后 PostMessage 重载配置）。
pub fn spawn_hotkey_thread(
    ctx: egui::Context,
    tx: mpsc::Sender<HotkeyEvent>,
    cfg: SharedHotkeyCfg,
) -> Arc<AtomicIsize> {
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let slot = hwnd_slot.clone();
    thread::spawn(move || unsafe {
        let _ = HOTKEY_GLOBALS.set(HotkeyGlobals { ctx, tx, cfg });
        let hinst = native::GetModuleHandleW(std::ptr::null());
        let class_name = native::wide("GameToolboxHotkeyWnd");
        let wc = native::WNDCLASSEXW {
            cb_size: std::mem::size_of::<native::WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(hotkey_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        let _ = native::RegisterClassExW(&wc);
        let hwnd = native::CreateWindowExW(
            0,
            class_name.as_ptr(),
            native::wide("GameToolboxHotkeyWnd").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            -3isize as native::HWND, // HWND_MESSAGE
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        slot.store(hwnd as isize, Ordering::SeqCst);
        apply_hotkeys(hwnd);
        let mut msg = native::MSG::default();
        while native::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            native::TranslateMessage(&msg);
            native::DispatchMessageW(&msg);
        }
    });
    hwnd_slot
}

/// 让热键线程重新读取 SharedHotkeyCfg（录制热键 / 设置变更后调用）。
pub fn reload_hotkeys(hwnd_slot: &Arc<AtomicIsize>) {
    let h = hwnd_slot.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            native::PostMessageW(h as native::HWND, native::WM_APP_RELOAD, 0, 0);
        }
    }
}

pub fn _unused(_: *mut c_void) {}