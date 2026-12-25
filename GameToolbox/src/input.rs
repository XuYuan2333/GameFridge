//! 输入线程：XInput 手柄轮询（带方向键长按连发 + 全局呼出组合键）+ 全局热键隐藏消息窗口。
//! 两个线程都在后台跑，只在有事件时通过 channel 唤醒 UI 重绘 —— 界面空闲时不占 CPU。
use crate::native;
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
/// 同时检测全局呼出组合键（LB+RB / 查看+菜单，或用户自定义），命中时发送 TogglePanel 并吞掉该轮面板导航。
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
            let pad_opt = read_pad();
            let raw = pad_opt.as_ref().map(pad_bits).unwrap_or(0);
            let raw_bits = pad_opt.as_ref().map(raw_bits_from_pad).unwrap_or(0);
            let now = Instant::now();

            // ---- 呼出组合键（全局生效，不受面板焦点影响） ----
            let hot = hotkey_cfg
                .lock()
                .ok()
                .map(|c| (c.suspended, c.panel_pad_mask, c.panel_pad_alt_mask))
                .unwrap_or((true, 0, 0));
            let (suspended, m1, m2) = hot;
            let mut combo_hit = false;
            if !suspended {
                for mask in [m1, m2] {
                    if mask != 0 && (raw_bits & mask) == mask && (prev_raw & mask) != mask {
                        combo_hit = true;
                    }
                }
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
            let idle_ms = if !suspended && (m1 != 0 || m2 != 0) { 60 } else { 100 };
            thread::sleep(Duration::from_millis(if any_pressed { 30 } else { idle_ms }));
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
    /// 呼出 / 收起面板的全局键盘快捷键
    pub panel_mods: u32,
    pub panel_key: u32,
    /// 呼出 / 收起面板的手柄组合键（主 / 备用）
    pub panel_pad_mask: u32,
    pub panel_pad_alt_mask: u32,
    pub suspended: bool,
    /// 宏磁贴的全局键盘快捷键： (macro_id, mods, vk)
    pub macros: Vec<(u64, u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyKind {
    Freeze,
    Limit,
    Panel,
}

pub type SharedHotkeyCfg = Arc<Mutex<HotkeyCfg>>;

#[derive(Clone, Debug)]
pub enum HotkeyEvent {
    Freeze,
    Limit,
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

const HOTKEY_ID_FREEZE: i32 = 1;
const HOTKEY_ID_LIMIT: i32 = 2;
const HOTKEY_ID_PANEL: i32 = 3;
const HOTKEY_ID_MACRO_BASE: i32 = 100;

unsafe fn apply_hotkeys(hwnd: native::HWND) {
    let Some(g) = HOTKEY_GLOBALS.get() else { return };
    native::UnregisterHotKey(hwnd, HOTKEY_ID_FREEZE);
    native::UnregisterHotKey(hwnd, HOTKEY_ID_LIMIT);
    native::UnregisterHotKey(hwnd, HOTKEY_ID_PANEL);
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
        let _ = g.tx.send(HotkeyEvent::RegisterFailed(HotkeyKind::Freeze));
        let _ = g.ctx.request_repaint();
    }
    let ok_l = native::RegisterHotKey(
        hwnd,
        HOTKEY_ID_LIMIT,
        cfg.limit_mods | native::MOD_NOREPEAT,
        cfg.limit_key,
    ) != 0;
    if !ok_l {
        let _ = g.tx.send(HotkeyEvent::RegisterFailed(HotkeyKind::Limit));
        let _ = g.ctx.request_repaint();
    }
    if cfg.panel_key != 0 {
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

