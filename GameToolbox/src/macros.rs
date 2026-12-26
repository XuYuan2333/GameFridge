//! 自定义宏磁贴：数据模型 / 持久化 / 触发侦测（键盘热键 + 鼠标组合键 + 手柄组合键）/ 动作执行（SendInput）。
//!
//! - 键盘触发走 `input.rs` 的 RegisterHotKey 隐藏窗口（全局热键，不占用焦点）。
//! - 鼠标 / 手柄触发由本模块的后台线程轮询（20ms，仅在存在对应触发时），命中后通知 UI 并异步执行动作。
//! - 动作支持：键盘组合键、鼠标点击 / 滚轮、延迟。Windows 的 XInput 只能读不能写，软件模拟手柄按键需要
//!   ViGEmBus 这类内核驱动，本工具坚持单 exe 无驱动，所以手柄组合键作为「触发方式」而不是输出动作。
use crate::store::{
    data_dir, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::{mpsc, OnceLock, RwLock};
use std::thread;
use std::time::Duration;

pub const MAX_ACTIONS: usize = 5;

// XInput 原始按键位（read_pad_raw 返回值里的扩展位）
pub const PAD_LT: u32 = 0x0001_0000;
pub const PAD_RT: u32 = 0x0002_0000;
pub const PAD_L3: u32 = 0x0040;
pub const PAD_R3: u32 = 0x0080;
pub const PAD_LB: u32 = 0x0100;
pub const PAD_RB: u32 = 0x0200;
pub const PAD_START: u32 = 0x0010;
pub const PAD_BACK: u32 = 0x0020;
pub const PAD_A: u32 = 0x1000;
pub const PAD_B: u32 = 0x2000;
pub const PAD_X: u32 = 0x4000;
pub const PAD_Y: u32 = 0x8000;

/// 手柄编辑 chips 的显示顺序（6 列 × 2 行）
pub const PAD_CHOICES: [(&str, u32); 12] = [
    ("LB", PAD_LB),
    ("RB", PAD_RB),
    ("LT", PAD_LT),
    ("RT", PAD_RT),
    ("L3", PAD_L3),
    ("R3", PAD_R3),
    ("Back", PAD_BACK),
    ("Start", PAD_START),
    ("A", PAD_A),
    ("B", PAD_B),
    ("X", PAD_X),
    ("Y", PAD_Y),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

impl MouseButton {
    pub const ALL: [MouseButton; 5] = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::X1,
        MouseButton::X2,
    ];
    pub fn index(self) -> usize {
        match self {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            MouseButton::X1 => 3,
            MouseButton::X2 => 4,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            MouseButton::Left => "左键",
            MouseButton::Right => "右键",
            MouseButton::Middle => "中键",
            MouseButton::X1 => "侧键4",
            MouseButton::X2 => "侧键5",
        }
    }
    fn vk(self) -> i32 {
        match self {
            MouseButton::Left => 0x01,
            MouseButton::Right => 0x02,
            MouseButton::Middle => 0x04,
            MouseButton::X1 => 0x05,
            MouseButton::X2 => 0x06,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Trigger {
    /// 全局键盘快捷键（mods 为 store::MOD_* 位；vk==0 表示未绑定）
    Key { mods: u32, vk: u32 },
    /// 鼠标按键 + 修饰键（修饰键可为 0）
    Mouse { button: MouseButton, mods: u32 },
    /// 手柄组合键（PAD_* 位掩码）
    Gamepad { mask: u32 },
}

impl Default for Trigger {
    fn default() -> Self {
        Trigger::Key { mods: 0, vk: 0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MacroAction {
    /// 键盘按键或组合键（mods 可为 0）
    Key { mods: u32, vk: u32 },
    /// 鼠标单击
    Mouse { button: MouseButton },
    /// 滚轮：正数向上、负数向下（120 = 一格）
    Wheel { delta: i32 },
    /// 延迟毫秒
    Delay { ms: u32 },
}

impl Default for MacroAction {
    fn default() -> Self {
        MacroAction::Key { mods: MOD_ALT, vk: 0x09 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Macro {
    pub id: u64,
    pub trigger: Trigger,
    pub actions: Vec<MacroAction>,
    /// 文件磁贴：非空时点击 / 触发即用系统默认程序打开（等价于双击），忽略 actions
    pub file_path: String,
}

pub fn is_file_macro(m: &Macro) -> bool {
    !m.file_path.is_empty()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MacroStore {
    pub macros: Vec<Macro>,
    pub next_id: u64,
}

impl MacroStore {
    pub fn load() -> Self {
        let path = data_dir().join("macros.json");
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(mut s) = serde_json::from_str::<MacroStore>(&text) {
                if s.next_id == 0 {
                    s.next_id = s.macros.iter().map(|m| m.id).max().unwrap_or(0) + 1;
                }
                return s;
            }
        } else {
            // 首次运行：预置 3 个示例磁贴，直接能试
            let s = Self::defaults();
            s.save();
            return s;
        }
        Self::defaults()
    }

    fn defaults() -> Self {
        Self {
            next_id: 4,
            macros: vec![
                Macro {
                    id: 1,
                    trigger: Trigger::Gamepad { mask: PAD_L3 | PAD_R3 },
                    actions: vec![MacroAction::Key { mods: MOD_ALT, vk: 0x09 }],
                    file_path: String::new(),
                },
                Macro {
                    id: 2,
                    trigger: Trigger::Gamepad { mask: PAD_LT | PAD_RT },
                    actions: vec![MacroAction::Key { mods: MOD_WIN, vk: 0x44 }],
                    file_path: String::new(),
                },
                Macro {
                    id: 3,
                    trigger: Trigger::Mouse { button: MouseButton::X1, mods: 0 },
                    actions: vec![MacroAction::Key { mods: MOD_ALT, vk: 0x25 }],
                    file_path: String::new(),
                },
            ],
        }
    }

    pub fn save(&self) {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(dir.join("macros.json"), json);
        }
    }

    pub fn add_macro(&mut self) -> u64 {
        if self.next_id == 0 {
            self.next_id = self.macros.iter().map(|m| m.id).max().unwrap_or(0) + 1;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.macros.push(Macro {
            id,
            trigger: Trigger::Key { mods: 0, vk: 0 },
            actions: vec![MacroAction::Key { mods: MOD_ALT, vk: 0x09 }],
            file_path: String::new(),
        });
        id
    }

    /// 新建文件磁贴：点击即可用默认程序打开该文件（相当于双击）。
    pub fn add_file_macro(&mut self, path: String) -> u64 {
        if self.next_id == 0 {
            self.next_id = self.macros.iter().map(|m| m.id).max().unwrap_or(0) + 1;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.macros.push(Macro {
            id,
            trigger: Trigger::Key { mods: 0, vk: 0 },
            actions: Vec::new(),
            file_path: path,
        });
        id
    }

    pub fn remove_macro(&mut self, id: u64) -> bool {
        let before = self.macros.len();
        self.macros.retain(|m| m.id != id);
        self.macros.len() != before
    }

    pub fn get(&self, id: u64) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Macro> {
        self.macros.iter_mut().find(|m| m.id == id)
    }
}

// ============================================================ 文本与校验

pub fn pad_combo_valid(mask: u32) -> bool {
    let m = mask;
    m.count_ones() >= 2 || m == PAD_L3 || m == PAD_R3
}

/// 任意单键或修饰键组合都可作为快捷键：组合键交给 RegisterHotKey，无修饰键的按键交给低级键盘钩子。
pub fn key_trigger_valid(_mods: u32, vk: u32) -> bool {
    vk != 0
}

pub fn pad_combo_text(mask: u32) -> String {
    if mask == 0 {
        return "未选择".to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for (name, bit) in PAD_CHOICES.iter() {
        if mask & *bit != 0 {
            parts.push(*name);
        }
    }
    if parts.is_empty() {
        "未选择".to_string()
    } else {
        parts.join(" + ")
    }
}

pub fn mods_short(mods: u32) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if mods & MOD_CONTROL != 0 {
        parts.push("Ctrl");
    }
    if mods & MOD_ALT != 0 {
        parts.push("Alt");
    }
    if mods & MOD_SHIFT != 0 {
        parts.push("Shift");
    }
    if mods & MOD_WIN != 0 {
        parts.push("Win");
    }
    parts.join(" + ")
}

pub fn mouse_combo_text(button: MouseButton, mods: u32, with_device: bool) -> String {
    let m = mods_short(mods);
    let mut s = String::new();
    if !m.is_empty() {
        s.push_str(&m);
        s.push_str(" + ");
    }
    if with_device {
        s.push_str("鼠标");
    }
    s.push_str(button.label());
    s
}

pub fn trigger_kind_label(t: &Trigger) -> &'static str {
    match t {
        Trigger::Key { .. } => "键盘",
        Trigger::Mouse { .. } => "鼠标",
        Trigger::Gamepad { .. } => "手柄",
    }
}

/// 触发方式的组合文本（不含设备前缀），用于编辑卡片里的当前值。
pub fn trigger_combo_text(t: &Trigger) -> String {
    match t {
        Trigger::Key { mods, vk } => {
            if *vk == 0 {
                "未绑定快捷键".to_string()
            } else {
                crate::store::format_hotkey(*mods, *vk)
            }
        }
        Trigger::Mouse { button, mods } => mouse_combo_text(*button, *mods, *mods != 0),
        Trigger::Gamepad { mask } => pad_combo_text(*mask),
    }
}

/// 磁贴列表里的完整触发描述：设备 · 组合键。
pub fn trigger_line(t: &Trigger) -> String {
    match t {
        Trigger::Key { mods, vk } => {
            if *vk == 0 {
                "未绑定快捷键".to_string()
            } else {
                format!("键盘 · {}", crate::store::format_hotkey(*mods, *vk))
            }
        }
        Trigger::Mouse { button, mods } => {
            format!("鼠标 · {}", mouse_combo_text(*button, *mods, false))
        }
        Trigger::Gamepad { mask } => {
            if pad_combo_valid(*mask) {
                format!("手柄 · {}", pad_combo_text(*mask))
            } else {
                format!("手柄 · 未完成（{}）", pad_combo_text(*mask))
            }
        }
    }
}

pub fn action_text(a: &MacroAction) -> String {
    match a {
        MacroAction::Key { mods, vk } => {
            if *vk == 0 {
                "未设置按键".to_string()
            } else {
                crate::store::format_hotkey(*mods, *vk)
            }
        }
        MacroAction::Mouse { button } => format!("鼠标{}", button.label()),
        MacroAction::Wheel { delta } => {
            if *delta >= 0 {
                "滚轮 向上".to_string()
            } else {
                "滚轮 向下".to_string()
            }
        }
        MacroAction::Delay { ms } => format!("延迟 {} ms", ms),
    }
}

pub fn action_kind_label(a: &MacroAction) -> &'static str {
    match a {
        MacroAction::Key { .. } => "键盘",
        MacroAction::Mouse { .. } => "鼠标",
        MacroAction::Wheel { .. } => "滚轮",
        MacroAction::Delay { .. } => "延迟",
    }
}

/// 磁贴大标题：文件磁贴显示文件名，普通磁贴显示第一条非延迟动作的组合文本。
pub fn macro_title(m: &Macro) -> String {
    if !m.file_path.is_empty() {
        return crate::native::file_name_of(&m.file_path);
    }
    let pick = m
        .actions
        .iter()
        .find(|a| !matches!(a, MacroAction::Delay { .. }))
        .or_else(|| m.actions.first());
    match pick {
        Some(a) => action_text(a),
        None => "空磁贴".to_string(),
    }
}

/// 常见键盘操作预设（编辑键盘动作用，避免 Alt+Tab / Win+D 这类被系统拦截的组合录不到）。
pub const KEY_PRESETS: [(&str, u32, u32); 10] = [
    ("Alt + Tab", MOD_ALT, 0x09),
    ("Alt + F4", MOD_ALT, 0x73),
    ("Win + D", MOD_WIN, 0x44),
    ("Win + G", MOD_WIN, 0x47),
    ("Win + E", MOD_WIN, 0x45),
    ("Win + Tab", MOD_WIN, 0x09),
    ("Ctrl + Shift + Esc", MOD_CONTROL | MOD_SHIFT, 0x1B),
    ("Enter", 0, 0x0D),
    ("Space", 0, 0x20),
    ("Esc", 0, 0x1B),
];

// ============================================================ 运行时触发

static RUNTIME: OnceLock<RwLock<Vec<Macro>>> = OnceLock::new();

fn runtime() -> &'static RwLock<Vec<Macro>> {
    RUNTIME.get_or_init(|| RwLock::new(Vec::new()))
}

/// 把最新的宏列表同步给后台触发线程（增删磁贴 / 修改触发方式后调用）。
pub fn sync_runtime(macros: &[Macro]) {
    if let Ok(mut g) = runtime().write() {
        *g = macros.to_vec();
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MacroFire {
    pub id: u64,
    pub from_pad: bool,
}

pub fn open_file(path: &str) -> bool {
    crate::native::shell_open_file(path)
}

fn execute_macro(m: &Macro) {
    if !m.file_path.is_empty() {
        let _ = open_file(&m.file_path);
    } else {
        execute(&m.actions);
    }
}

pub fn run_by_id(macros: &[Macro], id: u64) {
    if let Some(m) = macros.iter().find(|m| m.id == id) {
        let m = m.clone();
        thread::spawn(move || execute_macro(&m));
    }
}

fn fire(ctx: &egui::Context, tx: &mpsc::Sender<MacroFire>, m: &Macro, from_pad: bool) {
    let m2 = m.clone();
    thread::spawn(move || execute_macro(&m2));
    let _ = tx.send(MacroFire { id: m.id, from_pad });
    ctx.request_repaint();
}

/// 后台线程：轮询鼠标按键 + 手柄组合键触发。
pub fn spawn_engine(ctx: egui::Context, tx: mpsc::Sender<MacroFire>) {
    thread::spawn(move || {
        let mut prev_pad: u32 = 0;
        let mut prev_mouse = [false; 5];
        loop {
            // 休眠倒计时遮罩显示期间：屏蔽所有宏触发，只更新按键基线（避免拿遮罩里的按键去触发旧组合键）。
            if crate::sleep::is_active() {
                prev_pad = crate::input::read_pad_raw().unwrap_or(0);
                for (i, b) in MouseButton::ALL.iter().enumerate() {
                    prev_mouse[i] = key_down(b.vk());
                }
                thread::sleep(Duration::from_millis(80));
                continue;
            }
            let macros = runtime().read().map(|g| g.clone()).unwrap_or_default();
            let has_pad = macros.iter().any(|m| matches!(m.trigger, Trigger::Gamepad { .. }));
            let has_mouse = macros.iter().any(|m| matches!(m.trigger, Trigger::Mouse { .. }));

            // 手柄
            let raw_opt = if has_pad { crate::input::read_pad_raw() } else { None };
            let raw = raw_opt.unwrap_or(0);
            if raw != 0 || prev_pad != 0 {
                for m in &macros {
                    if let Trigger::Gamepad { mask } = m.trigger {
                        if pad_combo_valid(mask) && (raw & mask) == mask && (prev_pad & mask) != mask {
                            fire(&ctx, &tx, m, true);
                        }
                    }
                }
            }
            prev_pad = raw;

            // 鼠标
            let mut mouse_down = [false; 5];
            if has_mouse {
                for (i, b) in MouseButton::ALL.iter().enumerate() {
                    mouse_down[i] = key_down(b.vk());
                }
                let mods = mouse_mods_down();
                for m in &macros {
                    if let Trigger::Mouse { button, mods: need } = m.trigger {
                        let i = button.index();
                        if mouse_down[i] && !prev_mouse[i] && (mods & need) == need {
                            fire(&ctx, &tx, m, false);
                        }
                    }
                }
            }
            prev_mouse = mouse_down;

            let fast = (has_pad && raw_opt.is_some()) || has_mouse;
            thread::sleep(Duration::from_millis(if fast { 18 } else { 120 }));
        }
    });
}

// ============================================================ Win32 输入注入与按键状态

const INPUT_MOUSE: u32 = 0;
const INPUT_KEYBOARD: u32 = 1;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;

const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
const MOUSEEVENTF_XDOWN: u32 = 0x0080;
const MOUSEEVENTF_XUP: u32 = 0x0100;
const MOUSEEVENTF_WHEEL: u32 = 0x0800;

#[repr(C)]
#[derive(Clone, Copy)]
struct MOUSEINPUT {
    dx: i32,
    dy: i32,
    mouse_data: u32,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KEYBDINPUT {
    w_vk: u16,
    w_scan: u16,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
union INPUTUNION {
    mi: MOUSEINPUT,
    ki: KEYBDINPUT,
}

#[repr(C)]
struct INPUT {
    r#type: u32,
    u: INPUTUNION,
}

#[link(name = "user32")]
extern "system" {
    fn SendInput(c_inputs: u32, p_inputs: *const INPUT, cb_size: i32) -> u32;
    fn MapVirtualKeyW(u_code: u32, u_map_type: u32) -> u32;
    fn GetAsyncKeyState(v_k: i32) -> i16;
}

/// 全局按键是否处于按下状态（GetAsyncKeyState 高 bit）。
pub fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

/// 当前是否按住 Win 键（egui 不追踪 Win 修饰键，录制时用系统状态补齐）。
pub fn win_modifier_down() -> bool {
    key_down(0x5B) || key_down(0x5C)
}

fn mouse_mods_down() -> u32 {
    let mut m = 0;
    if key_down(0x11) {
        m |= MOD_CONTROL;
    }
    if key_down(0x12) {
        m |= MOD_ALT;
    }
    if key_down(0x10) {
        m |= MOD_SHIFT;
    }
    if win_modifier_down() {
        m |= MOD_WIN;
    }
    m
}

fn is_extended(vk: u32) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B..=0x5D | 0x90 | 0xA3 | 0xA5)
}

unsafe fn key_raw(vk: u16, up: bool) {
    let scan = MapVirtualKeyW(vk as u32, 0) as u16;
    let mut flags = 0u32;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(vk as u32) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUTUNION {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: scan,
                dw_flags: flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    };
    SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn mouse_raw(flags: u32, data: u32) {
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        u: INPUTUNION {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouse_data: data,
                dw_flags: flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    };
    SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32);
}

fn mod_vks(mods: u32) -> Vec<u16> {
    let mut v = Vec::new();
    if mods & MOD_WIN != 0 {
        v.push(0x5B); // LWIN
    }
    if mods & MOD_CONTROL != 0 {
        v.push(0xA2); // LCONTROL
    }
    if mods & MOD_ALT != 0 {
        v.push(0xA4); // LMENU
    }
    if mods & MOD_SHIFT != 0 {
        v.push(0xA0); // LSHIFT
    }
    v
}

pub fn send_key_combo(mods: u32, vk: u32) {
    if vk == 0 || vk > 0xFF {
        return;
    }
    let mods_vks = mod_vks(mods);
    unsafe {
        for m in &mods_vks {
            key_raw(*m, false);
            thread::sleep(Duration::from_millis(8));
        }
        thread::sleep(Duration::from_millis(12));
        key_raw(vk as u16, false);
        thread::sleep(Duration::from_millis(36));
        key_raw(vk as u16, true);
        thread::sleep(Duration::from_millis(12));
        for m in mods_vks.iter().rev() {
            key_raw(*m, true);
            thread::sleep(Duration::from_millis(8));
        }
    }
    thread::sleep(Duration::from_millis(16));
}

pub fn send_mouse_click(button: MouseButton) {
    let (down, up, data) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        MouseButton::X1 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        MouseButton::X2 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
    };
    unsafe {
        mouse_raw(down, data);
        thread::sleep(Duration::from_millis(36));
        mouse_raw(up, data);
    }
    thread::sleep(Duration::from_millis(16));
}

pub fn send_wheel(delta: i32) {
    unsafe {
        mouse_raw(MOUSEEVENTF_WHEEL, delta as u32);
    }
    thread::sleep(Duration::from_millis(16));
}

pub fn execute(actions: &[MacroAction]) {
    for a in actions {
        match a {
            MacroAction::Key { mods, vk } => send_key_combo(*mods, *vk),
            MacroAction::Mouse { button } => send_mouse_click(*button),
            MacroAction::Wheel { delta } => send_wheel(*delta),
            MacroAction::Delay { ms } => {
                thread::sleep(Duration::from_millis((*ms).min(3000) as u64));
            }
        }
    }
}