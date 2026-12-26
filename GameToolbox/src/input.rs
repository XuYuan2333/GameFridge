//! 输入线程：XInput 手柄轮询（带方向键长按连发 + 全局呼出组合键）+ 全局热键隐藏消息窗口。
//! 两个线程都在后台跑，只在有事件时通过 channel 唤醒 UI 重绘 —— 界面空闲时不占 CPU。
use crate::native;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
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

fn raw_bits_from_pad(pad: &XInputGamepad) -> u32 {
    let mut bits = pad.buttons as u32;
    if pad.left_trigger > 128 {
        bits |= 0x0001_0000;
    }
    if pad.right_trigger > 128 {
        bits |= 0x0002_0000;
    }
    bits
}

/// 原始 XInput 按键位 + LT/RT 触发位（0x10000 / 0x20000），供宏磁贴与呼出热键的手柄组合键使用。
/// 不包含左摇杆映射的方向位，避免推摇杆误触发组合键。
pub fn read_pad_raw() -> Option<u32> {
    read_pad().map(|p| raw_bits_from_pad(&p))
}

/// 后台手柄线程最近一次读到的原始按键位（含摇杆方向映射位之外的 XInput 真实按键 + LT/RT）。
/// 供 UI 判断“长按 A 键”何时松开，避免在松开前重复触发普通点击。
static PAD_RAW_NOW: AtomicU32 = AtomicU32::new(0);
pub fn pad_raw_now() -> u32 {
    PAD_RAW_NOW.load(Ordering::Relaxed)
}

/// 读取 4 个 XInput 槽位的原始按键位（没有接通的手柄为 0）。休眠遮罩用它判断“任意新手柄按键”取消休眠。
pub fn read_all_pads_raw() -> [u32; 4] {
    let mut out = [0u32; 4];
    if let Some(f) = xinput_api() {
        for i in 0..4u32 {
            let mut st = XInputState::default();
            if unsafe { f(i, &mut st) } == 0 {
                out[i as usize] = raw_bits_from_pad(&st.gamepad);
            }
        }
    }
    out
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
/// 同时检测全局呼出组合键（默认 LB+RB+菜单，或用户自定义），命中时发送 TogglePanel 并吞掉该轮面板导航。
pub fn spawn_pad_thread(
    ctx: egui::Context,
    tx: mpsc::Sender<PadAction>,
    hk_tx: mpsc::Sender<HotkeyEvent>,
    hotkey_cfg: SharedHotkeyCfg,
) {
    thread::spawn(move || {
        let mut prev_bits: u16 = 0;
        let mut prev_raw: u32 = 0;
        let mut next_repeat = [Instant::now(); 12];
        let mut suppress_until = Instant::now();
        loop {
            // 面板打开期间为手柄独占 DLL 续心跳（60–100ms 一次，远小于 900ms 超时）
            crate::padblock::heartbeat_if_active();
            let pad_opt = read_pad();
            let raw = pad_opt.as_ref().map(pad_bits).unwrap_or(0);
            let raw_bits = pad_opt.as_ref().map(raw_bits_from_pad).unwrap_or(0);
            PAD_RAW_NOW.store(raw_bits, Ordering::Relaxed);
            let now = Instant::now();

            // ---- 呼出组合键（全局生效，不受面板焦点影响） ----
            let (suspended, m1) = hotkey_cfg
                .lock()
                .ok()
                .map(|c| (c.suspended, c.panel_pad_mask))
                .unwrap_or((true, 0));
            let mut combo_hit = false;
            if !suspended && m1 != 0 && (raw_bits & m1) == m1 && (prev_raw & m1) != m1 {
                combo_hit = true;
            }
            if combo_hit {
                let _ = hk_tx.send(HotkeyEvent::TogglePanel);
                let _ = ctx.request_repaint();
                suppress_until = now + Duration::from_millis(320);
            }
            prev_raw = raw_bits;

            // ---- 面板导航事件 ----
            let suppress = now < suppress_until;
            let mut any_pressed = false;
            for (i, (action, bit, repeatable)) in PAD_ACTIONS.iter().enumerate() {
                let down = raw & bit != 0;
                let was = prev_bits & bit != 0;
                if down {
                    any_pressed = true;
                    if !was {
                        if !suppress {
                            let _ = tx.send(*action);
                            let _ = ctx.request_repaint();
                        }
                        next_repeat[i] = now + Duration::from_millis(380);
                    } else if *repeatable && now >= next_repeat[i] {
                        if !suppress {
                            let _ = tx.send(*action);
                            let _ = ctx.request_repaint();
                        }
                        next_repeat[i] = now + Duration::from_millis(120);
                    }
                }
            }
            prev_bits = raw;
            let idle_ms = if !suspended && m1 != 0 { 60 } else { 100 };
            thread::sleep(Duration::from_millis(if any_pressed { 30 } else { idle_ms }));
        }
    });
}

// ============================================================ 全局热键 + 托盘图标

#[derive(Clone, Debug)]
pub struct HotkeyCfg {
    /// 呼出 / 收起面板的全局键盘快捷键
    pub panel_mods: u32,
    pub panel_key: u32,
    /// 呼出 / 收起面板的手柄组合键（只保留这一套）
    pub panel_pad_mask: u32,
    pub suspended: bool,
    /// 宏磁贴的全局键盘快捷键： (macro_id, mods, vk)
    pub macros: Vec<(u64, u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyKind {
    Panel,
}

pub type SharedHotkeyCfg = Arc<Mutex<HotkeyCfg>>;

#[derive(Clone, Debug)]
pub enum HotkeyEvent {
    /// 全局呼出 / 收起面板（键盘全局热键或手柄组合键）
    TogglePanel,
    RegisterFailed(HotkeyKind),
    /// 宏磁贴的键盘快捷键被触发
    Macro(u64),
    /// 宏磁贴的快捷键注册失败（被占用或重复）
    MacroRegisterFailed { id: u64 },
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

const HOTKEY_ID_PANEL: i32 = 3;
const HOTKEY_ID_MACRO_BASE: i32 = 100;

// ---- 无修饰键的单一快捷键（Insert / Delete / 方向键 / F12 等）----
// Windows RegisterHotKey 只允许「修饰键组合」或裸 F1–F24（F12 还被调试器保留），
// 因此无修饰键统一走低级键盘钩子：按键事件驱动、不轮询，同样只匹配精确的修饰键状态。
const WH_KEYBOARD_LL: i32 = 13;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const LLKHF_LOWER_IL_INJECTED: u32 = 0x0002;
const LLKHF_INJECTED: u32 = 0x0010;

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    dw_extra_info: usize,
}

static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
static HOOK_READY: AtomicBool = AtomicBool::new(false);
/// 每个 VK 的按下状态位：命中并吞掉的按键在 keyup 时清掉，同时吞掉 keyup 和长按重复。
static HOOK_SWALLOWED: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn hook_bit(vk: u32) -> Option<(usize, u64)> {
    if vk < 256 {
        Some(((vk / 64) as usize, 1u64 << (vk % 64)))
    } else {
        None
    }
}

fn current_mods_down() -> u32 {
    let down = |vk: i32| (unsafe { native::GetAsyncKeyState(vk) } as u16 & 0x8000) != 0;
    let mut m = 0u32;
    if down(0x11) {
        m |= crate::store::MOD_CONTROL;
    }
    if down(0x12) {
        m |= crate::store::MOD_ALT;
    }
    if down(0x10) {
        m |= crate::store::MOD_SHIFT;
    }
    if down(0x5B) || down(0x5C) {
        m |= crate::store::MOD_WIN;
    }
    m
}

fn bare_hotkey_event(cfg: &HotkeyCfg, vk: u32) -> Option<HotkeyEvent> {
    if cfg.panel_key != 0 && cfg.panel_key == vk && cfg.panel_mods == 0 {
        return Some(HotkeyEvent::TogglePanel);
    }
    cfg.macros
        .iter()
        .find(|(_, mods, key)| *mods == 0 && *key == vk)
        .map(|(mid, _, _)| HotkeyEvent::Macro(*mid))
}

fn pass_through(code: i32, wp: native::WPARAM, lp: native::LPARAM) -> native::LRESULT {
    let hhk = HOOK_HANDLE.load(Ordering::Relaxed) as native::HANDLE;
    unsafe { native::CallNextHookEx(hhk, code, wp, lp) }
}

unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wp: native::WPARAM,
    lp: native::LPARAM,
) -> native::LRESULT {
    if code < 0 || lp == 0 {
        return pass_through(code, wp, lp);
    }
    let kb = &*(lp as *const KbdLlHookStruct);
    // 忽略驱动/宏动作 SendInput 注入的按键，避免宏动作再次触发快捷键
    if kb.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0 {
        return pass_through(code, wp, lp);
    }
    let Some((word, bit)) = hook_bit(kb.vk_code) else {
        return pass_through(code, wp, lp);
    };
    let msg = wp as u32;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if is_up {
        if HOOK_SWALLOWED[word].fetch_and(!bit, Ordering::Relaxed) & bit != 0 {
            return 1;
        }
        return pass_through(code, wp, lp);
    }
    if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
        return pass_through(code, wp, lp);
    }
    // 长按自动重复：按下状态已置位则继续吞掉，不重复触发
    if HOOK_SWALLOWED[word].load(Ordering::Relaxed) & bit != 0 {
        return 1;
    }
    let Some(g) = HOTKEY_GLOBALS.get() else {
        return pass_through(code, wp, lp);
    };
    // 无修饰键快捷键：仅当没有任何 Ctrl / Alt / Shift / Win 时匹配
    if current_mods_down() != 0 {
        return pass_through(code, wp, lp);
    }
    let ev = {
        let Ok(cfg) = g.cfg.lock() else {
            return pass_through(code, wp, lp);
        };
        if cfg.suspended {
            None
        } else {
            bare_hotkey_event(&cfg, kb.vk_code)
        }
    };
    if let Some(ev) = ev {
        HOOK_SWALLOWED[word].fetch_or(bit, Ordering::Relaxed);
        let _ = g.tx.send(ev);
        let _ = g.ctx.request_repaint();
        1
    } else {
        pass_through(code, wp, lp)
    }
}

fn is_fkey(vk: u32) -> bool {
    (0x70..=0x87).contains(&vk)
}

unsafe fn apply_hotkeys(hwnd: native::HWND) {
    let Some(g) = HOTKEY_GLOBALS.get() else { return };
    native::UnregisterHotKey(hwnd, HOTKEY_ID_PANEL);
    for slot in 0..64 {
        native::UnregisterHotKey(hwnd, HOTKEY_ID_MACRO_BASE + slot);
    }
    let cfg = g.cfg.lock().unwrap().clone();
    if cfg.suspended {
        return;
    }
    let hook_ok = HOOK_READY.load(Ordering::Relaxed);
    // 有修饰键的组合键用 RegisterHotKey；无修饰键的按键在低级钩子可用时交给钩子，
    // 只有钩子安装失败时才退回 RegisterHotKey 的裸 F1–F24 能力。
    let native_eligible = |mods: u32, vk: u32| mods != 0 || (!hook_ok && is_fkey(vk));
    if cfg.panel_key != 0 {
        if native_eligible(cfg.panel_mods, cfg.panel_key) {
            let ok_p = native::RegisterHotKey(
                hwnd,
                HOTKEY_ID_PANEL,
                cfg.panel_mods | native::MOD_NOREPEAT,
                cfg.panel_key,
            ) != 0;
            if !ok_p {
                let _ = g.tx.send(HotkeyEvent::RegisterFailed(HotkeyKind::Panel));
                let _ = g.ctx.request_repaint();
            }
        } else if cfg.panel_mods == 0 && !hook_ok {
            let _ = g.tx.send(HotkeyEvent::RegisterFailed(HotkeyKind::Panel));
            let _ = g.ctx.request_repaint();
        }
    }
    for (slot, (mid, mods, vk)) in cfg.macros.iter().take(64).enumerate() {
        if *vk == 0 {
            continue;
        }
        if native_eligible(*mods, *vk) {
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
        } else if *mods == 0 && !hook_ok {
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
                    HOTKEY_ID_PANEL => Some(HotkeyEvent::TogglePanel),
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
        let hook = native::SetWindowsHookExW(WH_KEYBOARD_LL, keyboard_hook_proc, hinst, 0);
        HOOK_HANDLE.store(hook as isize, Ordering::SeqCst);
        HOOK_READY.store(!hook.is_null(), Ordering::SeqCst);
        apply_hotkeys(hwnd);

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

