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

/// 原始 XInput 按键位 + LT/RT 触发位（0x10000 / 0x20000），供宏磁贴的手柄组合键触发使用。
/// 不包含左摇杆映射的方向位，避免推摇杆误触发组合键。
pub fn read_pad_raw() -> Option<u32> {
    let pad = read_pad()?;
    let mut bits = pad.buttons as u32;
    if pad.left_trigger > 128 {
        bits |= 0x0001_0000;
    }
    if pad.right_trigger > 128 {
        bits |= 0x0002_0000;
    }
    Some(bits)
}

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

// ============================================================ 全局热键 + 托盘图标

#[derive(Clone, Debug)]
pub struct HotkeyCfg {
    pub freeze_mods: u32,
    pub freeze_key: u32,
    pub limit_mods: u32,
    pub limit_key: u32,
    pub suspended: bool,
    /// 宏磁贴的全局键盘快捷键： (macro_id, mods, vk)
    pub macros: Vec<(u64, u32, u32)>,
}

pub type SharedHotkeyCfg = Arc<Mutex<HotkeyCfg>>;

#[derive(Clone, Debug)]
pub enum HotkeyEvent {
    Freeze,
    Limit,
    RegisterFailed { freeze: bool },
    /// 宏磁贴的键盘快捷键被触发
    Macro(u64),
    /// 宏磁贴的快捷键注册失败（被占用或重复）
    MacroRegisterFailed { id: u64 },
    /// 后台 Raw Input 键盘事件（虚拟键码，仅按下沿）：供联动控制中心、面板无焦点时做键盘导航
    PanelKey(u32),
}

/// 托盘图标事件：左键切换右侧面板，右键菜单显示/退出。
#[derive(Clone, Copy, Debug)]
pub enum TrayEvent {
    Toggle,
    Exit,
}

struct HotkeyGlobals {
    ctx: egui::Context,
    tx: mpsc::Sender<HotkeyEvent>,
    tray_tx: mpsc::Sender<TrayEvent>,
    cfg: SharedHotkeyCfg,
}

const WM_TRAY: u32 = 0x8002;
const TRAY_ID: u32 = 1;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;

unsafe fn send_tray(ev: TrayEvent) {
    if let Some(g) = HOTKEY_GLOBALS.get() {
        let _ = g.tray_tx.send(ev);
        let _ = g.ctx.request_repaint();
    }
}

unsafe fn show_tray_menu(hwnd: native::HWND) {
    let menu = native::CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    native::AppendMenuW(menu, native::MF_STRING, 1, native::wide("显示 / 隐藏右侧工具箱").as_ptr());
    native::AppendMenuW(menu, native::MF_STRING, 2, native::wide("退出掌机拓展工具箱").as_ptr());
    let mut pt = native::POINT::default();
    native::GetCursorPos(&mut pt);
    native::SetForegroundWindow(hwnd);
    native::TrackPopupMenu(
        menu,
        native::TPM_RIGHTBUTTON | native::TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    native::PostMessageW(hwnd, native::WM_NULL, 0, 0);
    native::DestroyMenu(menu);
}

static HOTKEY_GLOBALS: OnceLock<HotkeyGlobals> = OnceLock::new();

const HOTKEY_ID_FREEZE: i32 = 1;
const HOTKEY_ID_LIMIT: i32 = 2;
const HOTKEY_ID_MACRO_BASE: i32 = 100;

unsafe fn apply_hotkeys(hwnd: native::HWND) {
    let Some(g) = HOTKEY_GLOBALS.get() else { return };
    native::UnregisterHotKey(hwnd, HOTKEY_ID_FREEZE);
    native::UnregisterHotKey(hwnd, HOTKEY_ID_LIMIT);
    for slot in 0..64 {
        native::UnregisterHotKey(hwnd, HOTKEY_ID_MACRO_BASE + slot);
    }
    let cfg = g.cfg.lock().unwrap().clone();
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
    for (slot, (mid, mods, vk)) in cfg.macros.iter().take(64).enumerate() {
        if *vk == 0 {
            continue;
        }
        let ok = native::RegisterHotKey(
            hwnd,
            HOTKEY_ID_MACRO_BASE + slot as i32,
            *mods | native::MOD_NOREPEAT,
            *vk,
        ) != 0;
        if !ok {
            let _ = g.tx.send(HotkeyEvent::MacroRegisterFailed { id: *mid });
            let _ = g.ctx.request_repaint();
        }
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
                let wid = wp as i32;
                let ev = match wid {
                    HOTKEY_ID_FREEZE => Some(HotkeyEvent::Freeze),
                    HOTKEY_ID_LIMIT => Some(HotkeyEvent::Limit),
                    _ if (HOTKEY_ID_MACRO_BASE..HOTKEY_ID_MACRO_BASE + 64).contains(&wid) => {
                        let idx = (wid - HOTKEY_ID_MACRO_BASE) as usize;
                        let mid = g
                            .cfg
                            .lock()
                            .ok()
                            .and_then(|c| c.macros.get(idx).map(|m| m.0));
                        mid.map(HotkeyEvent::Macro)
                    }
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
        native::WM_INPUT => {
            // 背景键盘输入（RIDEV_INPUTSINK）：即使 ROG 控制中心占据前台、面板没有焦点，也能用方向键 / Enter / Esc 操作面板。
            if let Some(g) = HOTKEY_GLOBALS.get() {
                let mut buf = [0u8; 128];
                let mut size = buf.len() as u32;
                let n = native::GetRawInputData(
                    lp as native::HANDLE,
                    native::RID_INPUT,
                    buf.as_mut_ptr() as *mut c_void,
                    &mut size,
                    std::mem::size_of::<native::RAWINPUTHEADER>() as u32,
                );
                let hdr_sz = std::mem::size_of::<native::RAWINPUTHEADER>();
                let kb_sz = std::mem::size_of::<native::RAWKEYBOARD>();
                if n != u32::MAX && (size as usize) >= hdr_sz + kb_sz {
                    let hdr = &*(buf.as_ptr() as *const native::RAWINPUTHEADER);
                    if hdr.dw_type == native::RIM_TYPEKEYBOARD {
                        let kb = &*(buf.as_ptr().add(hdr_sz) as *const native::RAWKEYBOARD);
                        let vk = kb.vkey as u32;
                        let is_break = kb.flags & 0x0001 != 0;
                        if !is_break && vk != 0 && vk != 0xFF {
                            let _ = g.tx.send(HotkeyEvent::PanelKey(vk));
                            let _ = g.ctx.request_repaint();
                        }
                    }
                }
            }
            0
        }
        WM_TRAY => {
            let ev = (lp as u32) & 0xFFFF;
            if ev == WM_LBUTTONUP || ev == native::NIN_SELECT {
                send_tray(TrayEvent::Toggle);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            }
            0
        }
        native::WM_DESTROY => {
            let mut nid = native::NOTIFYICONDATAW::default();
            nid.hwnd = hwnd;
            nid.u_id = TRAY_ID;
            native::Shell_NotifyIconW(native::NIM_DELETE, &mut nid);
            native::PostQuitMessage(0);
            0
        }
        native::WM_COMMAND => {
            match (wp & 0xFFFF) as u32 {
                1 => send_tray(TrayEvent::Toggle),
                2 => send_tray(TrayEvent::Exit),
                _ => {}
            }
            0
        }
        _ => native::DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 创建隐藏消息窗口并注册热键。返回 hwnd 槽（用于之后 PostMessage 重载配置）。
pub fn spawn_hotkey_thread(
    ctx: egui::Context,
    tx: mpsc::Sender<HotkeyEvent>,
    tray_tx: mpsc::Sender<TrayEvent>,
    cfg: SharedHotkeyCfg,
) -> Arc<AtomicIsize> {
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let slot = hwnd_slot.clone();
    thread::spawn(move || unsafe {
        let _ = HOTKEY_GLOBALS.set(HotkeyGlobals { ctx, tx, tray_tx, cfg });
        let hinst = native::GetModuleHandleW(std::ptr::null());
        let class_name = native::wide("GameToolboxTrayWnd");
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
        // 隐藏的顶层窗口（不是 HWND_MESSAGE，托盘图标回调与右键菜单更可靠）
        let hwnd = native::CreateWindowExW(
            native::WS_EX_TOOLWINDOW as u32,
            class_name.as_ptr(),
            native::wide("GameToolboxTrayWnd").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        slot.store(hwnd as isize, Ordering::SeqCst);
        apply_hotkeys(hwnd);

        // 注册后台键盘 Raw Input（输入即接收，不需要窗口焦点；仅用于联动控制中心时的面板导航）
        let rid = native::RAWINPUTDEVICE {
            us_usage_page: 0x01,
            us_usage: 0x06,
            dw_flags: native::RIDEV_INPUTSINK,
            hwnd_target: hwnd,
        };
        native::RegisterRawInputDevices(
            &rid,
            1,
            std::mem::size_of::<native::RAWINPUTDEVICE>() as u32,
        );

        // ---- 托盘图标 ----
        let icon = crate::appicon::icon_data();
        let hicon = native::create_icon_from_rgba(&icon.rgba, icon.width, icon.height);
        let mut nid = native::NOTIFYICONDATAW::default();
        nid.hwnd = hwnd;
        nid.u_id = TRAY_ID;
        nid.u_flags = native::NIF_MESSAGE | native::NIF_ICON | native::NIF_TIP;
        nid.u_callback_message = WM_TRAY;
        nid.h_icon = hicon;
        let tip: Vec<u16> = "掌机拓展工具箱 · 左键展开右侧面板".encode_utf16().collect();
        for (i, c) in tip.into_iter().take(127).enumerate() {
            nid.sz_tip[i] = c;
        }
        native::Shell_NotifyIconW(native::NIM_ADD, &mut nid);

        // ---- 启动提示：系统托盘气泡「掌机拓展工具箱 已启动」 ----
        nid.u_flags = native::NIF_INFO;
        nid.h_icon = std::ptr::null_mut();
        let title: Vec<u16> = "掌机拓展工具箱 已启动".encode_utf16().collect();
        nid.sz_info_title = [0; 64];
        for (i, c) in title.into_iter().take(63).enumerate() {
            nid.sz_info_title[i] = c;
        }
        let info: Vec<u16> = "已驻留系统托盘 · 点击托盘图标展开右侧面板".encode_utf16().collect();
        nid.sz_info = [0; 256];
        for (i, c) in info.into_iter().take(255).enumerate() {
            nid.sz_info[i] = c;
        }
        nid.dw_info_flags = native::NIIF_INFO;
        native::Shell_NotifyIconW(native::NIM_MODIFY, &mut nid);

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