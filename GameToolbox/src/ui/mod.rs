//! 应用壳层：常驻托盘 + 右侧约 32% 全高置顶面板（覆盖任务栏）+ 呼出热键 + 轻量动画 + 输入分发。
mod macro_page;
mod native_input;
pub mod pages;
mod process_page;
mod save_page;
mod splash_view;
pub mod theme;
pub mod widgets;

use crate::audio;
use crate::cpu_tune::CpuTune;
use crate::fridge::{FridgeResult, FridgeService};
use crate::input::{self, HotkeyCfg, HotkeyEvent, HotkeyKind, PadAction, SharedHotkeyCfg, TrayEvent};
use crate::limiter::FrameLimiter;
use crate::macros::{self, MacroAction, MacroStore};
use crate::monitor::Monitor;
use crate::native;
use crate::sleep::{self, SleepOutcome};
use crate::store::{self, Settings};
use egui::{
    Align2, Color32, Context, Event, Id, Key, Modifiers, Order, Pos2, Rect, Rounding, Sense,
    Stroke, Ui, ViewportCommand,
};
use std::sync::atomic::{AtomicIsize, AtomicU64};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;

pub mod ids {
    pub const NAV_HOME: u64 = 1;
    pub const NAV_FRIDGE: u64 = 2;
    pub const NAV_LIMITER: u64 = 3;
    pub const NAV_SETTINGS: u64 = 4;
    pub const PANEL_HIDE: u64 = 5;
    pub const NAV_MACROS: u64 = 6;
    pub const NAV_PROCESS: u64 = 7;
    pub const NAV_SAVE: u64 = 8;

    pub const HOME_FREEZE: u64 = 10;
    pub const HOME_LIMIT: u64 = 11;
    pub const HOME_FPS: u64 = 12;
    pub const HOME_MUTE: u64 = 13;
    pub const HOME_REFRESH: u64 = 14;
    pub const HOME_GOTO_SETTINGS: u64 = 15;

    pub const FRIDGE_TOGGLE: u64 = 20;
    pub const FRIDGE_REFRESH: u64 = 21;
    pub const FRIDGE_THAW: u64 = 22;
    pub const FRIDGE_AUTO: u64 = 23;
    pub const FRIDGE_CLOSE_OK: u64 = 24;
    pub const FRIDGE_CLOSE_CANCEL: u64 = 25;

    pub const LIMIT_TOGGLE: u64 = 30;
    pub const LIMIT_MINUS: u64 = 31;
    pub const LIMIT_PLUS: u64 = 32;
    pub const LIMIT_REMEMBER: u64 = 35;

    pub const SET_OPEN_DATA: u64 = 42;
    pub const SET_HOTKEY_PANEL_KEY: u64 = 43;
    pub const SET_EXIT: u64 = 44;
    pub const SET_HOTKEY_PANEL_PAD: u64 = 45;
    pub const SET_ANIMATIONS: u64 = 47;

    // ---- 宏磁贴页 ----
    pub const MACRO_ADD: u64 = 50;
    pub const MACRO_EDIT_BACK: u64 = 51;
    pub const MACRO_EXEC: u64 = 52;
    pub const MACRO_TRIG_RECORD: u64 = 53;
    pub const MACRO_ADD_ACTION_KEY: u64 = 54;
    pub const MACRO_ADD_ACTION_MOUSE: u64 = 55;
    pub const MACRO_ADD_ACTION_DELAY: u64 = 56;
    pub const MACRO_MODAL_CANCEL: u64 = 57;
    pub const MACRO_MODAL_CUSTOM: u64 = 58;
    pub const MACRO_DELAY_MINUS: u64 = 59;
    pub const MACRO_DELAY_PLUS: u64 = 60;
    pub const MACRO_DELAY_OK: u64 = 61;
    pub const MACRO_ADD_FILE: u64 = 62;
    pub const MACRO_FILE_REPLACE: u64 = 63;
    pub const MACRO_EDIT_MODE: u64 = 64;
    pub const MACRO_MODAL_VK: u64 = 67;
    pub const MACRO_ADD_FOLDER: u64 = 68;
    pub const MACRO_ADD_ACTION_TOOL: u64 = 70;
    pub const MACRO_FPS_MINUS: u64 = 71;
    pub const MACRO_FPS_PLUS: u64 = 72;
    pub const MACRO_FPS_OK: u64 = 73;
    pub const VK_CANCEL: u64 = 69;
    pub const SET_HOTKEY_PANEL_VK: u64 = 74;
    pub const MACRO_NAME_EDIT: u64 = 75;
    pub const MACRO_NAME_OK: u64 = 76;
    pub const MACRO_NAME_CANCEL: u64 = 77;
    pub const SET_HOLD_MINUS: u64 = 78;
    pub const SET_HOLD_PLUS: u64 = 79;
    pub const SET_SLEEP_MINUS: u64 = 80;
    pub const SET_SLEEP_PLUS: u64 = 81;
    pub const SET_AUTOSTART: u64 = 82;
    pub const SET_AUTO_UPDATE: u64 = 83;
    pub const SET_UPDATE_ACTION: u64 = 84;
    pub const MACRO_ARGS_EDIT: u64 = 85;
    pub const MACRO_ARGS_OK: u64 = 86;
    pub const MACRO_ARGS_CANCEL: u64 = 87;

    // ---- 进程页 ----
    pub const PROC_SEARCH: u64 = 90;
    pub const PROC_SEARCH_CLEAR: u64 = 91;
    pub const PROC_REFRESH: u64 = 92;
    pub const PROC_FILTER_ALL: u64 = 93;
    pub const PROC_FILTER_MEM: u64 = 94;
    pub const PROC_DETAIL_CLOSE: u64 = 95;
    pub const PROC_DETAIL_CLEAR: u64 = 96;
    pub const PROC_SEARCH_OK: u64 = 97;
    pub const PROC_SEARCH_CANCEL: u64 = 98;
    pub const PROC_SEARCH_BACKSPACE: u64 = 99;
    pub const PROC_SEARCH_CLEARBUF: u64 = 100;
    pub const PROC_SORT: u64 = 101;

    pub const PROC_ROW_BASE: u64 = 0x4000_0000;
    pub const PROC_CORE_BASE: u64 = 0x5200_0000;
    pub const PROC_KEY_BASE: u64 = 0x5300_0000;
    pub const PROC_RULE_BASE: u64 = 0x5000_0000;

    pub const VK_MOD_BASE: u64 = 0x3D00_0000;
    pub const VK_KEY_BASE: u64 = 0x3E00_0000;

    pub const MACRO_TILE_BASE: u64 = 0x3000_0000;
    pub const MACRO_DEL_BASE: u64 = 0x3100_0000;
    pub const MACRO_EDIT_BASE: u64 = 0x3200_0000;
    pub const MACRO_ACTION_ROW_BASE: u64 = 0x3300_0000;
    pub const MACRO_ACTION_DEL_BASE: u64 = 0x3400_0000;
    pub const MACRO_TRIG_TYPE_BASE: u64 = 0x3500_0000;
    pub const MACRO_MOUSE_BTN_BASE: u64 = 0x3600_0000;
    pub const MACRO_MOUSE_MOD_BASE: u64 = 0x3700_0000;
    pub const MACRO_PAD_CHIP_BASE: u64 = 0x3800_0000;
    pub const MACRO_PRESET_BASE: u64 = 0x3900_0000;
    pub const MACRO_MOUSE_OPT_BASE: u64 = 0x3A00_0000;
    pub const MACRO_TOOL_OPT_BASE: u64 = 0x3B00_0000;
    pub const MACRO_FPS_PRESET_BASE: u64 = 0x3C00_0000;
    pub const SET_DISPLAY_BASE: u64 = 0x5400_0000;
    pub const SAVE_ADD: u64 = 110;
    pub const SAVE_EDIT_PICK_FOLDER: u64 = 112;
    pub const SAVE_EDIT_SAVE: u64 = 114;
    pub const SAVE_EDIT_CANCEL: u64 = 115;
    pub const SAVE_EDIT_COVER_SCRAPE: u64 = 119;
    pub const SAVE_EDIT_COVER_SEARCH: u64 = 120;
    pub const SAVE_EDIT_COVER_UPLOAD: u64 = 121;
    pub const SAVE_EDIT_COVER_BACK: u64 = 122;
    pub const SAVE_TOGGLE_BASE: u64 = 0x5900_0000;
    pub const SAVE_ROW_EDIT_BASE: u64 = 0x5A00_0000;
    pub const SAVE_ROW_DEL_BASE: u64 = 0x5B00_0000;
    pub const SAVE_COVER_RESULT_BASE: u64 = 0x5C00_0000;
    pub const SAVE_REFRESH: u64 = 123;
    pub const SAVE_EDIT_DELETE: u64 = 130;
    pub const SET_AI_TEST: u64 = 131;
    pub const SAVE_EDIT_AI: u64 = 135;
    pub const SAVE_EDIT_PICK_GAME_DIR: u64 = 136;
    pub const SAVE_CLOUD_ACCOUNT: u64 = 146;
    pub const CLOUD_LOGIN_CLOSE: u64 = 147;
    pub const CLOUD_LOGIN_RETRY: u64 = 148;
    pub const SET_CLOUD_LOGIN: u64 = 149;
    pub const SET_CLOUD_LOGOUT: u64 = 150;
    pub const SAVE_CLOUD_CANCEL: u64 = 151;
    pub const SAVE_CLOUD_PULL: u64 = 152;
    pub const SAVE_CLOUD_PUSH: u64 = 153;
    pub const SAVE_ACTION_PUSH: u64 = 154;
    pub const SAVE_ACTION_PULL: u64 = 155;
    pub const SET_THEME_DEFAULT: u64 = 160;
    pub const SET_THEME_FLOW: u64 = 161;
    /// 存档页「游戏库」入口（自动扫描本机平台游戏库 + 自定义目录/文件扫描）
    pub const SAVE_LIBRARY: u64 = 156;
    pub const LIB_CLOSE: u64 = 157;
    pub const LIB_PICK_FOLDER: u64 = 158;
    pub const LIB_PICK_FILE: u64 = 159;
    pub const LIB_RESCAN: u64 = 162;
    pub const LIB_CLEAR_CUSTOM: u64 = 163;
    pub const LIB_IMPORT: u64 = 164;
    pub const LIB_TOGGLE_ALL: u64 = 165;
    pub const LIB_ITEM_BASE: u64 = 0x5D00_0000;

    pub fn save_toggle_id(idx: usize) -> u64 {
        SAVE_TOGGLE_BASE + idx as u64
    }
    pub fn save_toggle_idx(id: u64) -> Option<usize> {
        dyn_off(id, SAVE_TOGGLE_BASE)
    }
    pub fn save_row_edit_id(idx: usize) -> u64 {
        SAVE_ROW_EDIT_BASE + idx as u64
    }
    pub fn save_row_edit_idx(id: u64) -> Option<usize> {
        dyn_off(id, SAVE_ROW_EDIT_BASE)
    }
    pub fn save_row_del_id(idx: usize) -> u64 {
        SAVE_ROW_DEL_BASE + idx as u64
    }
    pub fn save_row_del_idx(id: u64) -> Option<usize> {
        dyn_off(id, SAVE_ROW_DEL_BASE)
    }
    /// 列表行（勾选 / 编辑 / 删除任意一个控件）对应的条目下标，用于焦点滚入。
    pub fn save_row_idx(id: u64) -> Option<usize> {
        save_toggle_idx(id)
            .or_else(|| save_row_edit_idx(id))
            .or_else(|| save_row_del_idx(id))
    }
    pub fn save_cover_result_id(idx: usize) -> u64 {
        SAVE_COVER_RESULT_BASE + idx as u64
    }
    pub fn save_cover_result_idx(id: u64) -> Option<usize> {
        dyn_off(id, SAVE_COVER_RESULT_BASE)
    }
    pub fn lib_item_id(idx: usize) -> u64 {
        LIB_ITEM_BASE + idx as u64
    }
    pub fn lib_item_idx(id: u64) -> Option<usize> {
        if id >= LIB_ITEM_BASE && id < LIB_ITEM_BASE + 0x1000 {
            Some((id - LIB_ITEM_BASE) as usize)
        } else {
            None
        }
    }
    pub fn display_card(idx: usize) -> u64 {
        SET_DISPLAY_BASE + idx as u64
    }
    pub fn display_idx(id: u64) -> Option<usize> {
        if id >= SET_DISPLAY_BASE && id < SET_DISPLAY_BASE + 0x100 {
            Some((id - SET_DISPLAY_BASE) as usize)
        } else {
            None
        }
    }
    pub fn macro_tile(id: u64) -> u64 {
        MACRO_TILE_BASE + id
    }
    pub fn macro_del(id: u64) -> u64 {
        MACRO_DEL_BASE + id
    }
    pub fn macro_edit(id: u64) -> u64 {
        MACRO_EDIT_BASE + id
    }
    pub fn macro_action_row(idx: usize) -> u64 {
        MACRO_ACTION_ROW_BASE + idx as u64
    }
    pub fn macro_action_del(idx: usize) -> u64 {
        MACRO_ACTION_DEL_BASE + idx as u64
    }
    pub fn macro_trig_type(idx: usize) -> u64 {
        MACRO_TRIG_TYPE_BASE + idx as u64
    }
    pub fn macro_mouse_btn(idx: usize) -> u64 {
        MACRO_MOUSE_BTN_BASE + idx as u64
    }
    pub fn macro_mouse_mod(idx: usize) -> u64 {
        MACRO_MOUSE_MOD_BASE + idx as u64
    }
    pub fn macro_pad_chip(idx: usize) -> u64 {
        MACRO_PAD_CHIP_BASE + idx as u64
    }
    pub fn macro_preset(idx: usize) -> u64 {
        MACRO_PRESET_BASE + idx as u64
    }
    pub fn macro_mouse_opt(idx: usize) -> u64 {
        MACRO_MOUSE_OPT_BASE + idx as u64
    }
    pub fn macro_tool_opt(idx: usize) -> u64 {
        MACRO_TOOL_OPT_BASE + idx as u64
    }
    pub fn macro_fps_preset(idx: usize) -> u64 {
        MACRO_FPS_PRESET_BASE + idx as u64
    }
    pub fn proc_row(pid: u32) -> u64 {
        PROC_ROW_BASE + pid as u64
    }
    pub fn proc_rule(idx: usize) -> u64 {
        PROC_RULE_BASE + idx as u64
    }
    pub fn proc_core(cores: u8) -> u64 {
        PROC_CORE_BASE + cores as u64
    }
    pub fn proc_key(idx: usize) -> u64 {
        PROC_KEY_BASE + idx as u64
    }
    pub fn is_proc_row(id: u64) -> bool {
        (PROC_ROW_BASE..PROC_RULE_BASE).contains(&id)
    }
    pub fn proc_row_pid(id: u64) -> u32 {
        (id - PROC_ROW_BASE) as u32
    }
    pub fn is_proc_rule(id: u64) -> bool {
        id >= PROC_RULE_BASE && id < PROC_RULE_BASE + 0x1000
    }
    pub fn proc_rule_idx(id: u64) -> usize {
        (id - PROC_RULE_BASE) as usize
    }
    pub fn proc_core_n(id: u64) -> u8 {
        (id - PROC_CORE_BASE) as u8
    }
    pub fn is_proc_core(id: u64) -> bool {
        id >= PROC_CORE_BASE && id < PROC_CORE_BASE + 0x100
    }
    pub fn is_proc_key(id: u64) -> bool {
        id >= PROC_KEY_BASE && id < PROC_KEY_BASE + 0x100
    }
    pub fn proc_key_idx(id: u64) -> usize {
        (id - PROC_KEY_BASE) as usize
    }
    pub fn vk_mod(bit_idx: usize) -> u64 {
        VK_MOD_BASE + bit_idx as u64
    }
    pub fn vk_key(idx: usize) -> u64 {
        VK_KEY_BASE + idx as u64
    }
    /// 0..0x1000 范围内视为动态磁贴 id（静态 id 都 < 100）
    pub fn is_vk_item(id: u64) -> bool {
        id == VK_CANCEL
            || (id >= VK_MOD_BASE && id < VK_MOD_BASE + 0x100)
            || (id >= VK_KEY_BASE && id < VK_KEY_BASE + 0x1000)
    }
    pub fn dyn_off(id: u64, base: u64) -> Option<usize> {
        if id >= base && id < base + 0x1000 {
            Some((id - base) as usize)
        } else {
            None
        }
    }

    pub fn row_id(pid: u32) -> u64 {
        0x1000_0000 + pid as u64
    }
    pub fn preset_id(fps: i32) -> u64 {
        0x2000_0000 + fps as u64
    }
    pub fn is_row(id: u64) -> bool {
        (0x1000_0000..0x2000_0000).contains(&id)
    }
    pub fn row_pid(id: u64) -> u32 {
        (id - 0x1000_0000) as u32
    }
    pub fn is_preset(id: u64) -> bool {
        (0x2000_0000..0x3000_0000).contains(&id)
    }
    pub fn preset_fps(id: u64) -> i32 {
        (id - 0x2000_0000) as i32
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Fridge,
    Limiter,
    Process,
    Macros,
    SaveSync,
    Settings,
}

impl Page {
    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "控制台",
            Page::Fridge => "游戏冰箱",
            Page::Limiter => "帧率锁定",
            Page::Process => "进程管理",
            Page::Macros => "快捷磁贴",
            Page::SaveSync => "存档同步",
            Page::Settings => "设置",
        }
    }
    pub fn index(self) -> i32 {
        match self {
            Page::Home => 0,
            Page::Fridge => 1,
            Page::Limiter => 2,
            Page::Process => 3,
            Page::Macros => 4,
            Page::SaveSync => 5,
            Page::Settings => 6,
        }
    }
    pub fn from_index(i: i32) -> Page {
        match i.rem_euclid(7) {
            0 => Page::Home,
            1 => Page::Fridge,
            2 => Page::Limiter,
            3 => Page::Process,
            4 => Page::Macros,
            5 => Page::SaveSync,
            _ => Page::Settings,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordTarget {
    /// 呼出 / 收起面板的键盘快捷键
    PanelKey,
    /// 呼出 / 收起面板的手柄组合键（默认 菜单+查看+X）
    PanelPad,
    /// 录制当前编辑磁贴第 idx 条「键盘」动作
    MacroKey(usize),
}

enum InputAction {
    Dir(NavDir),
    Accept,
    Back,
    Refresh,
    AuxX,
    AuxY,
    PagePrev,
    PageNext,
    Start,
    GotoPage(Page),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldSource {
    Pointer,
    PadA,
    AcceptKey,
}

/// 长按冻结（达到设置秒数后进入“冻结完成 → 自动休眠倒计时”流程）。
struct FreezeHold {
    id: u64,
    start: Instant,
    fired: bool,
    source: HoldSource,
}

pub struct App {
    pub settings: Settings,
    pub monitor: Monitor,
    pub fridge: FridgeService,
    pub limiter: FrameLimiter,
    pub cpu_tune: CpuTune,
    pub nav: Nav,
    pub page: Page,
    /// 列表触摸 / 鼠标拖动惯性 + 滚动条拖动状态（各列表共用）
    pub list_scroll: widgets::ListScroll,
    pub scroll_settings: f32,

    // 进程页（全量进程 + 搜索 + 按 exe 记忆的 CPU 核心规则）
    pub process_filter: process_page::ProcessFilter,
    pub process_query: String,
    pub process_scroll: f32,
    pub process_sort: process_page::ProcessSort,
    pub process_detail: Option<process_page::ProcessDetail>,
    pub process_search_modal: bool,
    pub process_search_buf: String,
    pub process_focus_pending: bool,

    pub status: Option<(String, bool, Instant)>,

    // 面板状态：visible = 在屏上（含滑入中）；closing = 滑出动画中
    pub visible: bool,
    closing: bool,
    slide_t: f32,
    slide_from: f32,
    slide_start: Instant,
    slide_dur: Duration,
    prev_fg: isize,
    last_topmost: Instant,
    /// 面板本次显示后是否已经拿到过前台焦点（避免强抢焦点失败的极端情况被误判“外部点击”）
    focus_seen: bool,
    /// 呼出 / 文件对话框返回后的短暂宽限，期间不触发“点击外部自动关闭”
    focus_guard_until: Instant,
    hwnd: isize,
    first_frame: bool,
    /// 启动提示动画（v4.8：直接在主 eframe 窗口里用 egui 画，同一套 DPI 缩放）
    splash_mode: bool,
    splash_start: Instant,
    splash_window_ready: bool,

    // 界面动画
    pub page_slide: Option<(Instant, f32)>,
    pub macro_view_anim: Option<(Instant, f32)>,
    pub last_macro_editing: bool,
    pub modal_kind: u8,
    pub modal_open_at: Instant,

    // 手柄呼出组合键录制
    pad_capture_seen: u32,
    pad_capture_raw: u32,

    // 快捷静音（按进程 WASAPI 会话）
    pub muted_pid: u32,
    pub muted_on: bool,

    // 冰箱列表滚动
    pub scroll_fridge: f32,
    /// 冰箱页「结束任务」确认框（局部弹窗，A 确认 / B 取消）
    pub fridge_close_confirm: Option<native::WindowEntry>,

    // 宏磁贴
    pub macro_store: MacroStore,
    pub macro_editing: Option<u64>,
    /// 磁贴列表「编辑模式」：每个磁贴变成上方编辑 / 下方删除
    pub macro_edit_mode: bool,
    pub scroll_macro: f32,
    /// 键盘/鼠标动作选择弹窗：正在编辑的动作下标
    pub macro_modal: Option<usize>,
    /// 延迟动作弹窗：(下标, 草稿毫秒)
    pub macro_delay_modal: Option<(usize, u32)>,
    /// 工具箱动作 · 帧率设置弹窗：(动作下标, 草稿帧率)
    pub macro_fps_modal: Option<(usize, i32)>,
    /// 文件磁贴启动参数弹窗：磁贴 id / 草稿文本 / 焦点待置
    pub args_modal: Option<u64>,
    pub args_buf: String,
    pub args_focus_pending: bool,
    /// 虚拟键盘弹窗的目标（键盘动作）；None = 未打开
    pub vk_modal: Option<RecordTarget>,
    /// 虚拟键盘已选中的修饰键位掩码（MOD_*）
    pub vk_mods: u32,
    /// 磁贴命名弹窗：正在改名的磁贴 id / 草稿文本 / 是否需要把键盘焦点交给输入框
    pub name_modal: Option<u64>,
    pub name_buf: String,
    pub name_focus_pending: bool,

    // 热键录制
    pub recording: Option<RecordTarget>,
    hotkey_cfg: SharedHotkeyCfg,
    hotkey_hwnd: Arc<AtomicIsize>,
    hk_rx: mpsc::Receiver<HotkeyEvent>,
    tray_rx: mpsc::Receiver<TrayEvent>,
    pad_rx: mpsc::Receiver<PadAction>,

    pub pending_actions: Vec<u64>,
    /// 磁贴后台线程：工具箱动作消息回传给界面线程执行
    macro_tool_tx: mpsc::Sender<macros::MacroMsg>,
    macro_tool_rx: mpsc::Receiver<macros::MacroMsg>,
    pub macro_running: usize,
    last_scan: Instant,
    /// 首页内存监控环：系统物理内存已用 / 总量（约 1 秒刷新一次）
    pub mem_used: u64,
    pub mem_total: u64,
    last_mem: Instant,
    /// 动态背景视频（设置 → 界面主题选择「动态背景」时启用，收起面板自动停线程）
    /// 当前主显示器刷新率（Hz）：用于生成锁帧预设挡位与限制最高锁帧值
    pub display_hz: u32,
    last_hz_check: Instant,
    /// 上一帧的缩放比例：跨不同 DPI 显示器移动面板 / 运行时改缩放后重新贴齐当前屏幕的物理尺寸
    last_ppp: f32,
    pending_dpi_reapply: bool,
    // 自动更新（读取 GitHub latest.json / 下载 Release / 重启替换）
    pub updater: crate::updater::Updater,

    // 通用存档（共享 saves.json 数据）+ 阿里云盘手动一键云同步
    pub save_store: Arc<Mutex<crate::sync::SaveStore>>,
    /// 「存档」页列表滚动偏移
    pub save_sync_scroll: f32,
    /// 「存档」页当前选中的游戏卡片（点击卡片后显示底部「上传存档 / 拉取存档」操作栏）
    pub save_selected: Option<usize>,
    /// 添加 / 编辑游戏弹窗
    pub save_game_modal: Option<save_page::SaveGameModal>,
    /// 封面纹理缓存（key = 本地 .rgba 缓存路径；None = 解码失败占位）
    pub save_cover_tex: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    /// 封面搜索结果预览图纹理（与弹窗 results 下标一一对应，160×90 RGBA）
    pub save_preview_tex: Vec<Option<egui::TextureHandle>>,
    /// 封面 / 搜索 / 自动识别存档位置 后台任务通道
    pub save_bg_tx: mpsc::Sender<save_page::SaveBgMsg>,
    pub save_bg_rx: mpsc::Receiver<save_page::SaveBgMsg>,
    pub save_bg_seq: u64,
    /// 存档页后台任务：自动识别本机游戏 / 拉取对端清单 / 列表封面队列 / 加入对方游戏
    pub save_auto_tx: mpsc::Sender<save_page::SaveAutoMsg>,
    pub save_auto_rx: mpsc::Receiver<save_page::SaveAutoMsg>,
    pub save_cloud_busy: bool,
    /// 正在同步的游戏索引（卡片高亮用）
    pub save_cloud_active: Option<usize>,
    /// 当前云同步阶段文案（打包中 / 上传中 / 下载中 / 解压中 / 完成）
    pub save_cloud_stage: String,
    /// 当前云同步进度 0.0~1.0
    pub save_cloud_fraction: f32,
    /// 当前进度附加说明（已传输 / 总大小）
    pub save_cloud_detail: String,
    /// 云端有存档且内容不同时的覆盖确认弹窗
    pub save_cloud_choice: Option<save_page::SaveCloudChoiceModal>,
    /// 阿里云盘扫码登录弹窗 + 后台二维码轮询通道
    pub cloud_login: Option<save_page::CloudLoginModal>,
    pub cloud_login_tx: mpsc::Sender<save_page::CloudLoginMsg>,
    pub cloud_login_rx: mpsc::Receiver<save_page::CloudLoginMsg>,
    /// 登录会话代号：关闭 / 重新生成时递增，旧后台线程看到后自动退出
    pub cloud_login_gen: Arc<AtomicU64>,
    pub cloud_pending_sync: Option<usize>,
    /// 未登录时点「上传存档 / 拉取存档」记住待执行动作，扫码登录成功后自动继续
    pub cloud_pending_action: Option<save_page::SaveCloudAction>,
    pub save_cover_failed: std::collections::HashSet<String>,
    pub save_cover_inflight: std::collections::HashSet<String>,
    /// 原生 Win32 EDIT 浮层：掌机 / 触摸屏点击输入框时用系统原生输入（键盘、输入法、触摸键盘）
    pub native_input: native_input::NativeInput,
    /// AI 设置测试连接后台状态
    pub ai_test_busy: bool,
    pub ai_test_msg: Option<(String, bool)>,
    ai_test_tx: mpsc::Sender<Result<String, String>>,
    ai_test_rx: mpsc::Receiver<Result<String, String>>,
    /// 延迟保存设置（AI 输入框打字时避免每次按键都写文件）
    pub settings_dirty: bool,
    last_settings_save: Instant,

    // 长按冻结 3s → 冻结完成后自动休眠
    pub freeze_rect: Option<(u64, Rect, bool)>,
    freeze_hold: Option<FreezeHold>,
    suppress_freeze_click: bool,
    sleep_after_freeze: bool,
    sleep_active: bool,
    sleep_tx: mpsc::Sender<SleepOutcome>,
    sleep_rx: mpsc::Receiver<SleepOutcome>,
}

impl App {
    /// v5.0：不再依赖 eframe::CreationContext；由纯 winit 壳层传入 egui Context 与窗口句柄。
    pub fn new(ctx: &Context, hwnd: isize) -> Self {
        let ctx = ctx.clone();
        theme::setup(&ctx);
        // 手柄独占共享内存：必须在任何面板显示 / 注入之前创建。
        crate::padblock::init();

        let launched_by_autostart = std::env::args().any(|a| a == "--autostart");
        let mut settings = Settings::load();
        let display_hz = native::display_refresh_hz();
        let clamped_fps = store::clamp_fps_to_refresh(settings.limit_fps, display_hz);
        if clamped_fps != settings.limit_fps {
            settings.limit_fps = clamped_fps;
            settings.save();
        }
        // 开机自启以注册表实际状态为准；若程序移动了目录（命令仍指向旧 exe）则刷新为当前路径
        let auto_on = native::autostart_enabled();
        if auto_on && !native::autostart_is_current() {
            let _ = native::set_autostart(true);
        }
        if settings.autostart != auto_on {
            settings.autostart = auto_on;
            settings.save();
        }
        theme::set_animations(settings.animations);
        let (mem_used, mem_total) = native::system_memory_usage().unwrap_or((0, 0));
        let mut monitor = Monitor::new();
        monitor.refresh(&settings, true);
        let limiter = FrameLimiter::new(&settings, display_hz);
        let cpu_tune = CpuTune::new();

        let (pad_tx, pad_rx) = mpsc::channel::<PadAction>();

        let macro_store = MacroStore::load();
        // v0.9 起磁贴只在工具箱内点击执行，不再注册任何磁贴全局快捷键
        let macro_hotkeys: Vec<(u64, u32, u32)> = Vec::new();

        let (hk_tx, hk_rx) = mpsc::channel::<HotkeyEvent>();
        let (tray_tx, tray_rx) = mpsc::channel::<TrayEvent>();
        let hotkey_cfg: SharedHotkeyCfg = Arc::new(Mutex::new(HotkeyCfg {
            panel_mods: settings.panel_mods,
            panel_key: settings.panel_key,
            panel_pad_mask: settings.panel_pad_mask,
            suspended: false,
            macros: macro_hotkeys,
        }));
        let hotkey_hwnd = input::spawn_hotkey_thread(ctx.clone(), hk_tx.clone(), tray_tx, hotkey_cfg.clone());
        // 手柄线程同时负责全局呼出组合键（默认 菜单+查看+X）
        input::spawn_pad_thread(ctx.clone(), pad_tx, hk_tx, hotkey_cfg.clone());

        let (sleep_tx, sleep_rx) = mpsc::channel::<SleepOutcome>();
        let (macro_tool_tx, macro_tool_rx) = mpsc::channel::<macros::MacroMsg>();
        let save_store = Arc::new(Mutex::new(crate::sync::SaveStore::load()));
        // 启动时清理不再被任何游戏条目引用的旧封面缓存（避免历史缓存长期占用磁盘）
        if let Ok(st) = save_store.lock() {
            let keep: Vec<String> = st
                .entries
                .iter()
                .filter(|e| !e.cover.trim().is_empty())
                .map(|e| e.cover.clone())
                .collect();
            drop(st);
            crate::cover::gc_unreferenced(&keep);
        }
        let (save_bg_tx, save_bg_rx) = mpsc::channel::<save_page::SaveBgMsg>();
        let (save_auto_tx, save_auto_rx) = mpsc::channel::<save_page::SaveAutoMsg>();
        let (cloud_login_tx, cloud_login_rx) = mpsc::channel::<save_page::CloudLoginMsg>();
        let (ai_test_tx, ai_test_rx) = mpsc::channel::<Result<String, String>>();

        Self {
            settings,
            monitor,
            fridge: FridgeService::default(),
            limiter,
            cpu_tune,
            nav: Nav::new(),
            page: Page::Home,
            list_scroll: widgets::ListScroll::new(),
            scroll_settings: 0.0,
            process_filter: process_page::ProcessFilter::All,
            process_query: String::new(),
            process_scroll: 0.0,
            process_sort: process_page::ProcessSort::Memory,
            process_detail: None,
            process_search_modal: false,
            process_search_buf: String::new(),
            process_focus_pending: false,
            status: None,
            visible: false,
            closing: false,
            slide_t: 0.0,
            slide_from: 0.0,
            slide_start: Instant::now(),
            slide_dur: Duration::from_millis(180),
            prev_fg: 0,
            last_topmost: Instant::now() - Duration::from_secs(5),
            focus_seen: false,
            focus_guard_until: Instant::now(),
            hwnd,
            first_frame: true,
            splash_mode: !launched_by_autostart,
            splash_start: Instant::now(),
            splash_window_ready: false,
            page_slide: None,
            macro_view_anim: None,
            last_macro_editing: false,
            modal_kind: 0,
            modal_open_at: Instant::now(),
            pad_capture_seen: 0,
            pad_capture_raw: 0,
            muted_pid: 0,
            muted_on: false,
            scroll_fridge: 0.0,
            fridge_close_confirm: None,
            macro_store,
            macro_editing: None,
            macro_edit_mode: false,
            scroll_macro: 0.0,
            macro_modal: None,
            macro_delay_modal: None,
            macro_fps_modal: None,
            args_modal: None,
            args_buf: String::new(),
            args_focus_pending: false,
            vk_modal: None,
            vk_mods: 0,
            name_modal: None,
            name_buf: String::new(),
            name_focus_pending: false,
            recording: None,
            hotkey_cfg,
            hotkey_hwnd,
            hk_rx,
            tray_rx,
            pad_rx,
            pending_actions: Vec::new(),
            macro_tool_tx,
            macro_tool_rx,
            macro_running: 0,
            last_scan: Instant::now(),
            mem_used,
            mem_total,
            last_mem: Instant::now(),
            display_hz,
            last_hz_check: Instant::now(),
            last_ppp: ctx.pixels_per_point(),
            pending_dpi_reapply: false,
            updater: crate::updater::Updater::new(),
            save_store,
            save_sync_scroll: 0.0,
            save_selected: None,
            save_game_modal: None,
            save_cover_tex: std::collections::HashMap::new(),
            save_preview_tex: Vec::new(),
            save_bg_tx,
            save_bg_rx,
            save_bg_seq: 0,
            save_auto_tx,
            save_auto_rx,
            save_cloud_busy: false,
            save_cloud_active: None,
            save_cloud_stage: String::new(),
            save_cloud_fraction: 0.0,
            save_cloud_detail: String::new(),
            save_cloud_choice: None,
            cloud_login: None,
            cloud_login_tx,
            cloud_login_rx,
            cloud_login_gen: Arc::new(AtomicU64::new(0)),
            cloud_pending_sync: None,
            cloud_pending_action: None,
            save_cover_failed: std::collections::HashSet::new(),
            save_cover_inflight: std::collections::HashSet::new(),
            native_input: native_input::NativeInput::new(hwnd),
            ai_test_busy: false,
            ai_test_msg: None,
            ai_test_tx,
            ai_test_rx,
            settings_dirty: false,
            last_settings_save: Instant::now(),
            freeze_rect: None,
            freeze_hold: None,
            suppress_freeze_click: false,
            sleep_after_freeze: false,
            sleep_active: false,
            sleep_tx,
            sleep_rx,
        }
    }

    // ------------------------------------------------------------ 面板显示 / 隐藏

    fn panel_geometry(&self) -> (i32, i32, i32, i32) {
        // 用所选显示器的完整屏幕区域（包含底部任务栏）：面板 100% 高 + 置顶，覆盖任务栏
        let wa = native::full_screen_rect_for(&self.settings.panel_display);
        let wa_w = (wa.right - wa.left).max(1);
        let wa_h = (wa.bottom - wa.top).max(1);
        // 右侧约 32% 宽（大字体版），小屏保底 460px，最大 760px
        let mut w = (wa_w as f32 * 0.32).round() as i32;
        w = w.max(460).min((wa_w as f32 * 0.45).round() as i32).min(760);
        let x = wa.right - w;
        (x, wa.top, w, wa_h)
    }

    fn default_focus(&self, page: Page) -> u64 {
        match page {
            Page::Home => ids::HOME_FREEZE,
            Page::Fridge => {
                if self.monitor.frozen.is_some() {
                    ids::FRIDGE_THAW
                } else {
                    ids::FRIDGE_TOGGLE
                }
            }
            Page::Limiter => ids::LIMIT_TOGGLE,
            Page::Process => ids::PROC_SEARCH,
            Page::Macros => {
                if self.macro_editing.is_some() {
                    if self.macro_fps_modal.is_some() {
                        ids::MACRO_FPS_OK
                    } else if self.macro_modal.is_some() || self.macro_delay_modal.is_some() {
                        ids::MACRO_MODAL_CANCEL
                    } else {
                        ids::MACRO_EDIT_BACK
                    }
                } else {
                    self.macro_store
                        .macros
                        .first()
                        .map(|m| ids::macro_tile(m.id))
                        .unwrap_or(ids::MACRO_ADD)
                }
            }
            Page::SaveSync => {
                let has_entries = self
                    .save_store
                    .lock()
                    .map(|s| !s.entries.is_empty())
                    .unwrap_or(false);
                if has_entries {
                    ids::save_toggle_id(0)
                } else {
                    ids::SAVE_ADD
                }
            }
            Page::Settings => ids::SET_HOTKEY_PANEL_KEY,
        }
    }

    /// 面板显示时把当前游戏进程纳入手柄独占：优先「呼出前的前台窗口」，同时覆盖托盘呼出时的当前目标 / 锁帧游戏。
    fn request_padblock(&self, ctx: &Context) {
        let own_pid = unsafe { native::GetCurrentProcessId() };
        let fg_pid = crate::padblock::pid_of_window(self.prev_fg);
        let mut pids: Vec<u32> = Vec::new();
        let mut push = |pid: u32| {
            if pid != 0 && pid != own_pid && !pids.contains(&pid) {
                pids.push(pid);
            }
        };
        push(fg_pid);
        push(self.monitor.target_pid);
        push(self.limiter.active_pid);
        // 桌面托盘呼出时前台是任务栏/资源管理器：把仍在运行的所有“像游戏”的窗口也纳入，
        // 避免目标游戏在后台时漏掉（通常只有 1 个；反作弊进程由后台线程跳过）。
        for e in &self.monitor.entries {
            if Monitor::is_likely_game(e) {
                push(e.pid);
            }
        }
        for pid in pids {
            // 从游戏呼出：命中窗口列表的“游戏”判定；托盘呼出：命中当前目标 / 锁帧游戏；
            // 另外允许呼出前的前台进程（排除系统外壳/启动器后，可覆盖体积较小的窗口化游戏）。
            let likely_game = self
                .monitor
                .entries
                .iter()
                .any(|e| e.pid == pid && Monitor::is_likely_game(e))
                || (pid == self.limiter.active_pid && pid != 0)
                || (pid == fg_pid
                    && native::process_working_set(pid) >= 64 * 1024 * 1024
                    && native::process_name(pid)
                        .map(|n| !crate::padblock::skip_process_name(&n))
                        .unwrap_or(false));
            if likely_game {
                crate::padblock::request_inject(pid, ctx.clone());
            }
        }
    }

    /// 重新读取主屏刷新率；显示器切换 / 接电视后同步收口锁帧目标。
    fn refresh_display_hz(&mut self) {
        self.last_hz_check = Instant::now();
        let hz = native::display_refresh_hz();
        self.limiter.set_refresh_hz(hz);
        if hz == self.display_hz {
            return;
        }
        self.display_hz = hz;
        let clamped = store::clamp_fps_to_refresh(self.limiter.target_fps, hz);
        if clamped != self.limiter.target_fps {
            self.limiter.set_target_fps(clamped, &mut self.settings);
        }
    }

    /// 面板显示中缩放比例变化（切到不同 DPI 的显示器 / 系统缩放调整）：
    /// winit 会按系统建议尺寸回调窗口，这里重新按当前所选显示器的物理尺寸贴齐。
    fn sync_dpi_geometry(&mut self, ctx: &Context) {
        let ppp = ctx.pixels_per_point();
        if (ppp - self.last_ppp).abs() > 0.01 {
            self.last_ppp = ppp;
            if self.visible
                && !self.closing
                && !self.splash_mode
                && !self.sleep_active
            {
                self.pending_dpi_reapply = true;
            }
        }
        if !self.pending_dpi_reapply {
            return;
        }
        if self.hwnd == 0
            || !self.visible
            || self.closing
            || self.splash_mode
            || self.sleep_active
        {
            self.pending_dpi_reapply = false;
            return;
        }
        // 面板正在滑入时等动画结束再贴齐，避免打断动画
        if self.slide_t < 0.999 {
            return;
        }
        self.pending_dpi_reapply = false;
        let (x, y, w, h) = self.panel_geometry();
        native::show_panel_window(self.hwnd as native::HWND, x, y, w, h, false);
        ctx.request_repaint();
    }

    fn show_panel(&mut self, ctx: &Context) {
        if self.hwnd == 0 || self.sleep_active || self.sleep_after_freeze {
            return;
        }
        if self.visible && !self.closing {
            return;
        }
        self.refresh_display_hz();
        // 启动动画期间直接按呼出键 / 点托盘：立刻结束动画切到正式面板
        self.splash_mode = false;
        self.splash_window_ready = false;
        if !self.visible {
            self.prev_fg = native::foreground_window();
            // 在面板抢走焦点之前先抓一次前景：小巧的窗口化游戏不靠“全屏 / 大内存”也能被记成当前目标
            self.monitor.refresh(&self.settings, false);
        }
        if let Some((used, total)) = native::system_memory_usage() {
            self.mem_used = used;
            self.mem_total = total;
            self.last_mem = Instant::now();
        }
        // 面板可见期间：游戏拿到的 XInput 输入被清零（只让手柄操作工具箱）
        crate::padblock::set_active(true);
        self.request_padblock(ctx);
        let (x, y, w, h) = self.panel_geometry();
        let anim = theme::animations_enabled();
        let from = if self.visible && self.closing { self.slide_t } else { 0.0 };

        self.visible = true;
        self.closing = false;
        self.focus_seen = false;
        self.focus_guard_until = Instant::now() + Duration::from_millis(280);
        // 重新呼出时保留上次的页面 / 弹窗 / 滚动位置 / 焦点；只有从未获得过焦点时才回到默认焦点
        let cur = self.nav.current();
        self.nav.reset_base();
        let f = cur.unwrap_or_else(|| self.default_focus(self.page));
        self.nav.focus(f);

        unsafe {
            native::configure_tool_window(self.hwnd as native::HWND);
            native::set_noactivate(self.hwnd as native::HWND, false);
        }
        if anim && from < 0.995 {
            self.slide_from = from;
            self.slide_t = from;
            self.slide_start = Instant::now();
            self.slide_dur = Duration::from_millis(((170.0 * (1.0 - from)).max(70.0)) as u64);
            // 起始位置：右边缘外（面板左边缘 = 屏幕右边缘）
            // 保留 2px 在屏内，保证窗口被视为可见、SetForegroundWindow 更容易成功
            let start_x = (x + ((w as f32) * (1.0 - from)).round() as i32).min(x + w - 2);
            unsafe {
                native::show_panel_window(self.hwnd as native::HWND, start_x, y, w, h, true);
            }
        } else {
            self.slide_from = 1.0;
            self.slide_t = 1.0;
            self.slide_start = Instant::now();
            self.slide_dur = Duration::ZERO;
            unsafe {
                native::show_panel_window(self.hwnd as native::HWND, x, y, w, h, true);
            }
        }
        self.last_topmost = Instant::now();
        ctx.request_repaint();
    }

    /// 面板失焦收起前，把当前原生输入框里的最新文本写回设置 / 添加游戏弹窗。
    fn commit_active_native_text(&mut self) {
        let Some((id, text)) = self.native_input.active_text() else {
            return;
        };
        match id {
            132 => {
                if self.settings.ai_base_url != text {
                    self.settings.ai_base_url = text;
                    self.settings_dirty = true;
                }
            }
            133 => {
                if self.settings.ai_model != text {
                    self.settings.ai_model = text;
                    self.settings_dirty = true;
                }
            }
            134 => {
                if self.settings.ai_api_key != text {
                    self.settings.ai_api_key = text;
                    self.settings_dirty = true;
                }
            }
            _ => self.commit_save_native_field(id, &text),
        }
    }

    fn hide_panel(&mut self, ctx: &Context) {
        if !self.visible || self.closing {
            return;
        }
        self.commit_active_native_text();
        self.native_input.blur();
        if self.settings_dirty {
            self.settings_dirty = false;
            self.settings.save();
        }
        // 收起时保留当前页面、弹窗、编辑内容、滚动位置与焦点：下次呼出直接回到之前的位置。
        // 只停掉拖动惯性和瞬时动画，避免后台状态在隐藏期间继续搅动界面。
        self.list_scroll.cancel_all();
        self.page_slide = None;
        self.macro_view_anim = None;
        // 收起时取消正在进行的录制，避免热键一直处于暂停状态
        if self.recording.is_some() {
            self.recording = None;
            self.pad_capture_seen = 0;
            self.pad_capture_raw = 0;
            if let Ok(mut cfg) = self.hotkey_cfg.lock() {
                cfg.suspended = false;
            }
            input::reload_hotkeys(&self.hotkey_hwnd);
        }
        if theme::animations_enabled() && self.slide_t > 0.02 {
            self.closing = true;
            self.slide_from = self.slide_t;
            self.slide_start = Instant::now();
            self.slide_dur = Duration::from_millis(((150.0 * self.slide_t).max(60.0)) as u64);
            ctx.request_repaint();
        } else {
            self.finish_hide(ctx);
        }
    }

    fn finish_hide(&mut self, ctx: &Context) {
        // 面板收起：立即放行游戏的手柄输入
        crate::padblock::set_active(false);
        if self.hwnd != 0 {
            let (_, _, w, h) = self.panel_geometry();
            unsafe {
                native::hide_panel_window(self.hwnd as native::HWND, w, h);
            }
            // 收起后把不活跃页换出工作集，后台常驻内存更低；再呼出时按需恢复。
            native::trim_own_working_set();
        }
        self.visible = false;
        self.closing = false;
        self.slide_t = 0.0;
        self.slide_from = 0.0;
        self.freeze_rect = None;
        self.freeze_hold = None;
        self.suppress_freeze_click = false;
        if self.prev_fg != 0 {
            // 休眠倒计时中前台交给全屏遮罩，不把焦点还给游戏
            if !self.sleep_active {
                native::restore_foreground(self.prev_fg);
            }
            self.prev_fg = 0;
        }
        ctx.request_repaint();
    }

    fn toggle_panel(&mut self, ctx: &Context) {
        if self.visible && !self.closing {
            self.hide_panel(ctx);
        } else {
            self.show_panel(ctx);
        }
    }

    /// 启动动画窗口几何：右下角、工作区内、按 egui 的 DPI 比例换算成物理像素（150% 时 540×114）。
    fn splash_geometry(ctx: &Context) -> (i32, i32, i32, i32) {
        let ppp = ctx.pixels_per_point().clamp(1.0, 3.0);
        let w = (splash_view::WIDTH * ppp).round() as i32;
        let h = (splash_view::HEIGHT * ppp).round() as i32;
        let margin = (splash_view::MARGIN * ppp).round() as i32;
        let wa = native::work_area();
        let x = (wa.right - margin - w).max(wa.left);
        let y = (wa.bottom - margin - h).max(wa.top);
        (x, y, w.max(1), h.max(1))
    }

    /// 结束启动动画：恢复窗口扩展样式并停回屏幕外，之后只驻留托盘。
    fn finish_splash(&mut self, ctx: &Context) {
        self.splash_mode = false;
        self.splash_window_ready = false;
        if self.hwnd != 0 {
            let (_, _, w, h) = self.panel_geometry();
            unsafe {
                native::set_noactivate(self.hwnd as native::HWND, false);
                native::hide_panel_window(self.hwnd as native::HWND, w, h);
            }
            native::trim_own_working_set();
        }
        ctx.request_repaint();
    }

    /// 启动动画帧：首帧先把窗口按卡片尺寸在屏外定好大小，第二帧再移到右下角并开始绘制，
    /// 避免 winit 还没处理 WM_SIZE 时画出错位的首帧。
    fn update_splash(&mut self, ctx: &Context) {
        let t_ms = self.splash_start.elapsed().as_secs_f32() * 1000.0;
        if t_ms >= splash_view::TOTAL_MS {
            self.finish_splash(ctx);
            return;
        }
        if !self.splash_window_ready {
            if self.hwnd == 0 {
                self.finish_splash(ctx);
                return;
            }
            let (x, y, w, h) = Self::splash_geometry(ctx);
            unsafe {
                native::show_panel_window(self.hwnd as native::HWND, x, y, w, h, false);
            }
            self.splash_window_ready = true;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(0x0A, 0x0B, 0x0E)))
            .show(ctx, |ui| {
                splash_view::draw(ui, t_ms);
            });
        ctx.request_repaint_after(Duration::from_millis(15));
    }

    /// 点击工具箱以外的位置（或 Alt+Tab 切到别的窗口）→ 直接收起工具箱。
    /// 依赖 winit 的焦点事件即时触发重绘；用前台窗口句柄二次确认，并确认本次显示确实拿到过焦点。
    fn check_outside_focus(&mut self, ctx: &Context) {
        if self.hwnd == 0 || !self.visible || self.closing {
            return;
        }
        let winit_focused = ctx.input(|i| i.focused);
        if winit_focused || native::foreground_window() == self.hwnd {
            self.focus_seen = true;
            return;
        }
        if !self.focus_seen {
            return;
        }
        let now = Instant::now();
        if now < self.focus_guard_until {
            ctx.request_repaint_after(self.focus_guard_until - now + Duration::from_millis(12));
            return;
        }
        self.hide_panel(ctx);
    }

    /// 弹出系统文件选择框；对话框期间焦点会离开面板，返回后恢复前台并给一个宽限期，避免被当成外部点击自动关闭。
    pub fn pick_file_guarded(&mut self) -> Option<String> {
        let res = if self.hwnd != 0 {
            native::pick_file_dialog(self.hwnd as native::HWND)
        } else {
            None
        };
        self.focus_guard_until = Instant::now() + Duration::from_millis(420);
        if self.hwnd != 0 {
            native::force_foreground(self.hwnd as native::HWND);
        }
        res
    }

    /// 弹出系统「选择文件夹」对话框（守护逻辑同 pick_file_guarded）。
    pub fn pick_folder_guarded(&mut self) -> Option<String> {
        let res = if self.hwnd != 0 {
            native::pick_folder_dialog(self.hwnd as native::HWND)
        } else {
            None
        };
        self.focus_guard_until = Instant::now() + Duration::from_millis(420);
        if self.hwnd != 0 {
            native::force_foreground(self.hwnd as native::HWND);
        }
        res
    }

    /// 弹出系统「选择图片」对话框（上传游戏封面，守护逻辑同 pick_file_guarded）。
    pub fn pick_image_guarded(&mut self) -> Option<String> {
        let res = if self.hwnd != 0 {
            native::pick_image_dialog(self.hwnd as native::HWND)
        } else {
            None
        };
        self.focus_guard_until = Instant::now() + Duration::from_millis(420);
        if self.hwnd != 0 {
            native::force_foreground(self.hwnd as native::HWND);
        }
        res
    }

    /// 每帧推进面板滑入 / 滑出动画；同时低频重新置顶，确保覆盖任务栏。
    fn tick_panel_anim(&mut self, ctx: &Context) {
        if self.hwnd == 0 || !self.visible {
            return;
        }
        let (x, y, w, _h) = self.panel_geometry();
        if self.closing || self.slide_t < 1.0 {
            let anim = theme::animations_enabled();
            let to = if self.closing { 0.0 } else { 1.0 };
            let t = if anim && !self.slide_dur.is_zero() {
                (self.slide_start.elapsed().as_secs_f32() * 1000.0
                    / self.slide_dur.as_millis().max(1) as f32)
                    .min(1.0)
            } else {
                1.0
            };
            let e = if self.closing {
                ease_in_out(t)
            } else {
                ease_out_cubic(t)
            };
            let v = (self.slide_from + (to - self.slide_from) * e).clamp(0.0, 1.0);
            self.slide_t = v;
            let cur_x = x + ((w as f32) * (1.0 - v)).round() as i32;
            unsafe {
                native::move_panel_window(self.hwnd as native::HWND, cur_x, y);
            }
            if t >= 1.0 {
                if self.closing {
                    self.finish_hide(ctx);
                    return;
                }
                self.slide_t = 1.0;
                unsafe {
                    native::move_panel_window(self.hwnd as native::HWND, x, y);
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(15));
            }
        }
        if self.visible && self.last_topmost.elapsed() >= Duration::from_millis(400) {
            unsafe {
                native::assert_topmost(self.hwnd as native::HWND);
            }
            self.last_topmost = Instant::now();
        }
    }

    fn sync_hotkey_cfg(&self) {
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.panel_mods = self.settings.panel_mods;
            cfg.panel_key = self.settings.panel_key;
            cfg.panel_pad_mask = self.settings.panel_pad_mask;
        }
    }

    // ------------------------------------------------------------ 状态小工具

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some((text.into(), error, Instant::now()));
    }

    pub fn goto(&mut self, page: Page) {
        if self.page != page {
            self.native_input.blur();
            if self.settings_dirty {
                self.settings_dirty = false;
                self.settings.save();
            }
            let dir = if page.index() > self.page.index() { 1.0 } else { -1.0 };
            if page != Page::Fridge {
                self.fridge_close_confirm = None;
            }
            if page != Page::Process {
                self.process_detail = None;
                self.process_search_modal = false;
                self.process_search_buf.clear();
                self.process_focus_pending = false;
            } else {
                self.process_scroll = 0.0;
                self.list_scroll.cancel_for(widgets::SCROLL_PROCESS);
                self.cpu_tune.request_scan();
            }
            self.scroll_settings = 0.0;
            self.list_scroll.cancel_all();
            self.page = page;
            self.page_slide = if theme::animations_enabled() {
                Some((Instant::now(), dir))
            } else {
                None
            };
            self.scroll_fridge = 0.0;
            self.scroll_macro = 0.0;
            self.macro_modal = None;
            self.macro_delay_modal = None;
            self.macro_fps_modal = None;
            self.vk_modal = None;
            self.save_game_modal = None;
            self.save_sync_scroll = 0.0;
            self.list_scroll.cancel_for(widgets::SCROLL_SAVES);
            self.args_modal = None;
            self.args_buf.clear();
            self.args_focus_pending = false;
            if self.recording.is_some() {
                self.recording = None;
                self.pad_capture_seen = 0;
                self.pad_capture_raw = 0;
                if let Ok(mut cfg) = self.hotkey_cfg.lock() {
                    cfg.suspended = false;
                }
                input::reload_hotkeys(&self.hotkey_hwnd);
            }
            if page != Page::Macros {
                self.macro_editing = None;
                self.macro_edit_mode = false;
                self.macro_modal = None;
                self.macro_delay_modal = None;
                self.vk_modal = None;
                self.vk_mods = 0;
                self.name_modal = None;
                self.name_buf.clear();
                self.name_focus_pending = false;
                self.last_macro_editing = false;
                self.macro_view_anim = None;
            }
            self.nav.reset_base();
            let f = self.default_focus(page);
            self.nav.focus(f);
        }
    }

    pub fn do_refresh(&mut self) {
        // 重新识别：后台重扫游戏库（Steam / Epic / GOG / Xbox），并强制刷新窗口列表
        self.monitor.rescan_library();
        self.monitor.refresh(&self.settings, true);
        self.toast("已刷新窗口列表并重新识别游戏", false);
    }

    fn cycle_page(&mut self, delta: i32) {
        let next = Page::from_index(self.page.index() + delta);
        self.goto(next);
    }

    fn page_x(&mut self, ctx: &Context) {
        if self.page == Page::Fridge {
            if self.monitor.manual_pid != 0 {
                self.monitor.clear_manual(&self.settings);
                self.toast("已切换为自动识别目标", false);
            } else {
                self.toast("当前已是自动识别目标（选列表行可手动指定）", false);
            }
            ctx.request_repaint();
        }
    }

    fn page_y(&mut self, ctx: &Context) {
        match self.page {
            Page::Home => self.do_refresh(),
            Page::Fridge => self.open_fridge_close_confirm(ctx),
            Page::Limiter => {}
            Page::Process => {}
            Page::Macros => {
                // Y：在磁贴列表页切换「编辑模式」（上方编辑 / 下方删除；B 退出）
                if self.macro_editing.is_none() && self.macro_modal.is_none() && self.macro_delay_modal.is_none() && self.recording.is_none() {
                    self.macro_toggle_edit_mode(ctx);
                }
            }
            Page::SaveSync => {
                if self.save_game_modal.is_none()
                    && self.cloud_login.is_none()
                    && self.save_cloud_choice.is_none()
                {
                    match self.nav.current() {
                        Some(id) if ids::save_row_edit_idx(id).is_some() => {
                            if let Some(i) = ids::save_row_edit_idx(id) {
                                self.open_edit_game_modal(i, ctx);
                            }
                        }
                        Some(id) if ids::save_toggle_idx(id).is_some() => {
                            if let Some(i) = ids::save_toggle_idx(id) {
                                self.open_edit_game_modal(i, ctx);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Page::Settings => {}
        }
        ctx.request_repaint();
    }

    /// 冰箱页当前要关闭的应用：优先列表焦点行，其次当前目标 / 冻结记录 / 第一行。
    fn fridge_close_target(&self) -> Option<native::WindowEntry> {
        if let Some(cur) = self.nav.current() {
            if ids::is_row(cur) {
                let pid = ids::row_pid(cur);
                if let Some(e) = self.monitor.entries.iter().find(|e| e.pid == pid) {
                    return Some(e.clone());
                }
            }
        }
        // 冰箱顶部卡片优先展示冻结记录：焦点不在列表行时，Y 默认针对这张卡片
        if let Some(f) = &self.monitor.frozen {
            return Some(native::WindowEntry {
                pid: f.pid,
                name: f.process_name.clone(),
                title: f.display_name.clone(),
                exe_path: f.exe_path.clone(),
                ..Default::default()
            });
        }
        if let Some(e) = self.monitor.target() {
            return Some(e.clone());
        }
        self.monitor.entries.first().cloned()
    }

    fn open_fridge_close_confirm(&mut self, ctx: &Context) {
        if self.fridge.busy {
            self.toast("冰箱正在处理中，请稍候再结束任务", true);
            return;
        }
        let Some(target) = self.fridge_close_target() else {
            self.toast("没有可关闭的应用", true);
            return;
        };
        let own_pid = unsafe { native::GetCurrentProcessId() };
        if target.pid == 0
            || target.pid == own_pid
            || native::is_protected_name(&target.name.to_lowercase())
        {
            self.toast("安全保护：拒绝结束系统进程", true);
            return;
        }
        self.fridge_close_confirm = Some(target);
        self.modal_open_at = Instant::now();
        ctx.request_repaint();
    }

    fn cancel_fridge_close(&mut self, ctx: &Context) {
        if self.fridge_close_confirm.take().is_some() {
            ctx.request_repaint();
        }
    }

    fn confirm_fridge_close(&mut self, ctx: &Context) {
        let Some(target) = self.fridge_close_confirm.take() else {
            return;
        };
        let pid = target.pid;
        let title = target.display_title();
        match native::terminate_process(pid) {
            Ok(()) => {
                if self.monitor.frozen.as_ref().map(|f| f.pid == pid).unwrap_or(false) {
                    let rest: Vec<_> = store::load_frozen()
                        .into_iter()
                        .filter(|f| f.pid != pid)
                        .collect();
                    store::save_frozen(&rest);
                }
                self.limiter.stop_for_closed_pid(pid);
                self.monitor.refresh(&self.settings, true);
                self.drain_limiter_toasts();
                self.nav.reset_base();
                let f = self.default_focus(Page::Fridge);
                self.nav.focus(f);
                self.toast(format!("已结束任务：{}", title), false);
            }
            Err(err) => {
                self.toast(format!("结束任务失败：{}", err), true);
            }
        }
        ctx.request_repaint();
    }

    fn toggle_settings(&mut self) {
        if self.page == Page::Settings {
            self.goto(Page::Home);
        } else {
            self.goto(Page::Settings);
        }
    }

    // ------------------------------------------------------------ 动作

    fn action_freeze(&mut self, ctx: &Context) {
        self.start_freeze(false, ctx);
    }

    /// 启动冻结；`sleep_after = true` 表示长按 3 秒触发，冻结成功后自动进入休眠倒计时。
    fn start_freeze(&mut self, sleep_after: bool, ctx: &Context) {
        if self.fridge.busy || self.sleep_active {
            return;
        }
        let target = self.monitor.target().cloned();
        let frozen = self.monitor.frozen.clone();
        let limiter_pid = if self.limiter.active {
            Some(self.limiter.active_pid)
        } else {
            None
        };
        let mut toasts: Vec<(String, bool)> = Vec::new();
        let started = self.fridge.toggle(
            &mut self.settings,
            target.as_ref(),
            limiter_pid,
            frozen.as_ref(),
            &mut toasts,
        );
        self.sleep_after_freeze = sleep_after && started;
        for (t, e) in toasts {
            self.toast(t, e);
        }
        ctx.request_repaint();
    }

    /// 长按 3 秒到点：开始冻结并标记“冻结完成后自动休眠”。返回是否真的进入了待休眠流程。
    fn begin_long_freeze_sleep(&mut self, ctx: &Context, id: u64) -> bool {
        if self.sleep_active || self.sleep_after_freeze || self.fridge.busy {
            return false;
        }
        let can = self
            .freeze_rect
            .as_ref()
            .map(|(rid, _, ok)| *rid == id && *ok)
            .unwrap_or(false);
        if !can || self.monitor.frozen.is_some() || self.monitor.target().is_none() {
            return false;
        }
        self.start_freeze(true, ctx);
        self.sleep_after_freeze
    }

    /// 长按进度：0..=1（用于磁贴 / 按钮底部进度条）。
    pub fn freeze_hold_progress(&self, id: u64) -> Option<f32> {
        let h = self.freeze_hold.as_ref()?;
        if h.id != id {
            return None;
        }
        if h.fired {
            // 冻结失败后（sleep_after_freeze 被清掉）不再显示满进度条
            return if self.sleep_after_freeze { Some(1.0) } else { None };
        }
        let hold_secs = self.settings.hold_secs().max(1) as f32;
        Some((h.start.elapsed().as_secs_f32() / hold_secs).clamp(0.0, 1.0))
    }

    /// 长按已满 3 秒且正在等待冻结结果 / 休眠倒计时。
    pub fn freeze_hold_pending_sleep(&self, id: u64) -> bool {
        self.sleep_after_freeze && matches!(id, ids::HOME_FREEZE | ids::FRIDGE_TOGGLE)
    }

    fn can_start_accept_hold(&self, id: u64) -> bool {
        matches!(id, ids::HOME_FREEZE | ids::FRIDGE_TOGGLE)
            && self.freeze_hold.is_none()
            && !self.sleep_active
            && !self.sleep_after_freeze
            && !self.fridge.busy
            && self
                .freeze_rect
                .as_ref()
                .map(|(rid, _, ok)| *rid == id && *ok)
                .unwrap_or(false)
    }

    /// 冻结完成 → 启动全屏 3 秒倒计时遮罩：挂起热键 / 手柄面板事件 / 宏，收起点工具面板。
    fn start_sleep_countdown(&mut self, ctx: &Context) {
        if self.sleep_active {
            return;
        }
        self.sleep_active = true;
        self.sleep_after_freeze = false;
        self.freeze_hold = None;
        self.freeze_rect = None;
        self.suppress_freeze_click = false;
        self.macro_modal = None;
        self.macro_delay_modal = None;
        self.vk_modal = None;
        self.vk_mods = 0;
        self.macro_editing = None;
        self.last_macro_editing = false;
        self.recording = None;
        self.pad_capture_seen = 0;
        self.pad_capture_raw = 0;
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = true;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        if self.visible {
            self.hide_panel(ctx);
        }
        let wait_secs = self.settings.sleep_wait_secs() as f32;
        // 遮罩覆盖当前面板所在的显示器（与所选「显示屏幕」一致），而不是固定主屏
        let screen = native::full_screen_rect_for(&self.settings.panel_display);
        sleep::start_countdown(ctx.clone(), self.sleep_tx.clone(), wait_secs, screen);
        ctx.request_repaint();
    }

    /// 处理遮罩结果：取消 / 从睡眠唤醒 / 睡眠失败后恢复全局热键与宏。
    fn poll_sleep(&mut self, ctx: &Context) {
        while let Ok(out) = self.sleep_rx.try_recv() {
            self.sleep_active = false;
            if let Ok(mut cfg) = self.hotkey_cfg.lock() {
                cfg.suspended = false;
            }
            input::reload_hotkeys(&self.hotkey_hwnd);
            let (text, err) = match out {
                SleepOutcome::Cancelled => ("已取消休眠，游戏保持冻结".to_string(), false),
                SleepOutcome::Sleeping => ("已从休眠唤醒".to_string(), false),
                SleepOutcome::SleepFailed => ("进入休眠失败：系统未允许睡眠".to_string(), true),
            };
            self.toast(text, err);
            ctx.request_repaint();
        }
    }

    /// 每帧轮询长按冻结：鼠标/触屏按住、手柄 A、键盘 Enter/Space 均支持（3 秒）。
    fn poll_freeze_hold(&mut self, ctx: &Context) {
        if self.fridge_close_confirm.is_some()
            || self.process_detail.is_some()
            || self.process_search_modal
        {
            self.freeze_hold = None;
            return;
        }
        let now = Instant::now();
        let hold_dur = self.settings.hold_duration();
        if let Some(mut h) = self.freeze_hold.take() {
            let still_valid = self
                .freeze_rect
                .as_ref()
                .map(|(id, _, ok)| *id == h.id && *ok)
                .unwrap_or(false)
                && !self.sleep_active
                && !self.closing;
            let released = match h.source {
                HoldSource::Pointer => ctx.input(|i| {
                    let down = i.pointer.primary_down();
                    let inside = self
                        .freeze_rect
                        .as_ref()
                        .zip(i.pointer.interact_pos())
                        .map(|((_, r, _), p)| r.expand(10.0).contains(p))
                        .unwrap_or(false);
                    !down || !inside
                }),
                HoldSource::PadA => input::pad_raw_now() & 0x1000 == 0,
                HoldSource::AcceptKey => {
                    ctx.input(|i| !(i.key_down(Key::Enter) || i.key_down(Key::Space)))
                }
            };

            if !still_valid && !h.fired {
                // 按住期间换了页面 / 控件不可用：静默取消
            } else if released {
                if h.source == HoldSource::Pointer && h.fired {
                    // 吞掉松手时 egui 产生的普通 click，避免重复触发冻结/解冻
                    self.suppress_freeze_click = true;
                }
                if !h.fired && still_valid && h.source != HoldSource::Pointer {
                    // 手柄 A / 键盘 Enter/Space 短按：松开时按普通点击执行
                    self.handle_action(h.id, ctx);
                }
            } else if !h.fired && now.duration_since(h.start) >= hold_dur {
                // 到达设定长按秒数：只触发一次；即使冻结条件正好失效也不再重复尝试，等松手即可
                h.fired = true;
                let hid = h.id;
                self.freeze_hold = Some(h);
                let _ = self.begin_long_freeze_sleep(ctx, hid);
            } else if h.fired {
                // 已触发长按：保留到松手以吞掉 click；若已进入休眠流程 / 面板切走则丢弃
                if (self.sleep_after_freeze || still_valid) && !self.sleep_active {
                    self.freeze_hold = Some(h);
                }
            } else {
                self.freeze_hold = Some(h);
            }
        } else {
            // 新的鼠标 / 触屏长按：必须按在可冻结控件的矩形内
            if !self.sleep_active && !self.sleep_after_freeze && !self.fridge.busy {
                if let Some((id, rect, ok)) = self.freeze_rect {
                    if ok {
                        let started = ctx.input(|i| {
                            if i.pointer.primary_pressed() {
                                i.pointer.press_origin().map(|p| rect.contains(p)).unwrap_or(false)
                            } else {
                                false
                            }
                        });
                        if started {
                            self.freeze_hold = Some(FreezeHold {
                                id,
                                start: now,
                                fired: false,
                                source: HoldSource::Pointer,
                            });
                        }
                    }
                }
            }
        }
        if self.freeze_hold.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
    }

    fn action_limit(&mut self, ctx: &Context) {
        let target = self.monitor.target().cloned();
        let frozen = self.monitor.frozen.clone();
        self.limiter
            .toggle_for(target.as_ref(), frozen.as_ref(), &mut self.settings);
        self.drain_limiter_toasts();
        ctx.request_repaint();
    }

    fn action_mute(&mut self, ctx: &Context) {
        let frozen = self.monitor.frozen.clone();
        if let Some(f) = &frozen {
            self.toast(format!("「{}」在冰箱中，先解冻再静音", f.title()), true);
            ctx.request_repaint();
            return;
        }
        let Some(t) = self.monitor.target().cloned() else {
            self.toast("没有可静音的游戏目标", true);
            ctx.request_repaint();
            return;
        };
        match audio::toggle_muted(t.pid) {
            Some(now) => {
                self.muted_pid = t.pid;
                self.muted_on = now;
                self.toast(
                    if now {
                        format!("已静音「{}」（仅此游戏）", t.display_title())
                    } else {
                        format!("已恢复「{}」声音", t.display_title())
                    },
                    false,
                );
            }
            None => {
                self.toast(format!("「{}」当前没有播放中的声音", t.display_title()), true);
            }
        }
        ctx.request_repaint();
    }

    fn drain_limiter_toasts(&mut self) {
        let toasts = self.limiter.take_toasts();
        if let Some((last_t, last_e)) = toasts.last().cloned() {
            let error = toasts.iter().any(|(_, e)| *e);
            self.toast(last_t, last_e || error);
        }
    }

    /// 接收磁贴后台线程发回的工具箱动作并在界面线程顺序执行（保持与键盘/延迟动作的先后顺序）。
    fn poll_macro_runtime(&mut self, ctx: &Context) {
        let mut msgs: Vec<macros::MacroMsg> = Vec::new();
        while let Ok(m) = self.macro_tool_rx.try_recv() {
            msgs.push(m);
        }
        let mut any_tool = false;
        for msg in msgs {
            match msg {
                macros::MacroMsg::Tool(op, ack) => {
                    self.apply_tool_op(op, ctx);
                    // 执行完当前工具动作后通知后台线程继续下一个动作（保证磁贴动作顺序）
                    let _ = ack.send(());
                    any_tool = true;
                }
                macros::MacroMsg::Done => {
                    self.macro_running = self.macro_running.saturating_sub(1);
                }
            }
        }
        if self.macro_running > 0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        } else if any_tool {
            ctx.request_repaint();
        }
    }

    fn apply_tool_op(&mut self, op: macros::ToolOp, ctx: &Context) {
        match op {
            macros::ToolOp::FreezeTarget => {
                if self.monitor.frozen.is_some() {
                    self.toast("当前目标已在冰箱中", false);
                } else if self.monitor.target().is_none() {
                    self.toast("没有可冻结的目标", true);
                } else {
                    self.start_freeze(false, ctx);
                }
            }
            macros::ToolOp::ThawTarget => {
                if let Some(rec) = self.monitor.frozen.clone() {
                    if !self.fridge.busy {
                        self.fridge.start_thaw(rec);
                    }
                } else {
                    self.toast("当前没有冻结的目标", true);
                }
            }
            macros::ToolOp::ToggleLimit => {
                self.action_limit(ctx);
            }
            macros::ToolOp::SetFps { fps } => {
                let fps = store::clamp_fps_to_refresh(fps, self.display_hz);
                self.limiter.set_target_fps(fps, &mut self.settings);
                if !self.limiter.active {
                    let target = self.monitor.target().cloned();
                    self.limiter.remember_target_fps(target.as_ref());
                }
                self.toast(format!("锁帧帧率已设为 {} FPS", fps), false);
            }
            macros::ToolOp::ToggleMute => {
                self.action_mute(ctx);
            }
            macros::ToolOp::PagePrev => {
                self.cycle_page(-1);
            }
            macros::ToolOp::PageNext => {
                self.cycle_page(1);
            }
            macros::ToolOp::AutoTarget => {
                self.monitor.clear_manual(&self.settings);
                self.toast("已切换为自动识别目标", false);
            }
            macros::ToolOp::RefreshTarget => {
                self.do_refresh();
                if self.page == Page::Process {
                    self.cpu_tune.request_scan();
                }
            }
        }
        ctx.request_repaint();
    }

    fn poll_async(&mut self, ctx: &Context) {
        // ---- AI 设置测试连接结果 ----
        while let Ok(res) = self.ai_test_rx.try_recv() {
            self.ai_test_busy = false;
            match res {
                Ok(msg) => {
                    self.ai_test_msg = Some((msg.clone(), false));
                    self.toast(format!("AI {}", msg), false);
                }
                Err(e) => {
                    self.ai_test_msg = Some((e.clone(), true));
                    self.toast(format!("AI 连接失败：{}", e), true);
                }
            }
            ctx.request_repaint();
        }
        // ---- 存档弹窗后台任务：封面刮削 / 搜索 / AI 识别存档位置 ----
        self.poll_save_bg(ctx);
        // ---- 存档页后台任务：列表封面队列 / 阿里云盘云同步 ----
        self.poll_save_auto(ctx);
        // ---- 阿里云盘扫码登录后台任务 ----
        self.poll_cloud_login(ctx);

        // ---- 磁贴后台线程：工具箱动作 / 完成通知 ----
        self.poll_macro_runtime(ctx);

        // ---- 休眠遮罩结果（取消 / 唤醒 / 失败） ----
        self.poll_sleep(ctx);

        // ---- 手柄独占后台注入提示 ----
        for msg in crate::padblock::take_notices() {
            self.toast(msg, true);
            ctx.request_repaint();
        }

        // ---- 冰箱结果 ----
        if let Some(res) = self.fridge.poll() {
            match res {
                FridgeResult::Frozen {
                    ok,
                    name,
                    path,
                    title,
                    record,
                    details,
                    error,
                } => {
                    let want_sleep = self.sleep_after_freeze;
                    self.sleep_after_freeze = false;
                    if ok {
                        self.settings.last_target_name = name;
                        self.settings.last_target_path = path;
                        self.settings.save();
                        let d = if details.is_empty() {
                            "完成".to_string()
                        } else {
                            details.join(" · ")
                        };
                        let _ = record;
                        self.toast(format!("已冻结「{}」：{}", title, d), false);
                    } else {
                        self.toast(format!("冻结失败：{}", error), true);
                    }
                    self.monitor.refresh(&self.settings, true);
                    if self.page == Page::Fridge {
                        self.nav.focus(if ok { ids::FRIDGE_THAW } else { ids::FRIDGE_TOGGLE });
                    }
                    if ok && want_sleep {
                        // 长按冻结 3 秒成功：进入 3 秒自动休眠倒计时
                        self.start_sleep_countdown(ctx);
                    }
                    ctx.request_repaint();
                }
                FridgeResult::Thawed { ok, title } => {
                    self.sleep_after_freeze = false;
                    if ok {
                        self.toast(format!("已解冻「{}」", title), false);
                    } else {
                        self.toast("解冻失败：进程可能已退出，或需要管理员权限", true);
                    }
                    self.monitor.refresh(&self.settings, true);
                    if self.page == Page::Fridge {
                        self.nav.focus(if ok { ids::FRIDGE_TOGGLE } else { ids::FRIDGE_THAW });
                    }
                    ctx.request_repaint();
                }
            }
        }

        // ---- 锁帧服务内部事件 ----
        let pending = self.limiter.take_toasts();
        if let Some((last_t, last_e)) = pending.last().cloned() {
            let error = pending.iter().any(|(_, e)| *e);
            self.toast(last_t, last_e || error);
            ctx.request_repaint();
        }

        // ---- 全局热键 ----
        while let Ok(ev) = self.hk_rx.try_recv() {
            match ev {
                HotkeyEvent::TogglePanel => {
                    // 休眠倒计时 / 冻结待休眠期间不响应呼出；录制热键时忽略刚入队的呼出事件
                    if self.sleep_active || self.sleep_after_freeze {
                        continue;
                    }
                    if self.recording.is_none() {
                        if self.splash_mode {
                            self.splash_mode = false;
                            self.splash_window_ready = false;
                        }
                        self.toggle_panel(ctx);
                    }
                }
                HotkeyEvent::RegisterFailed(kind) => {
                    let name = match kind {
                        HotkeyKind::Panel => "呼出面板",
                    };
                    self.toast(
                        format!("{}热键被其它程序占用，请在设置页重新录制", name),
                        true,
                    );
                }
                HotkeyEvent::Macro(_) | HotkeyEvent::MacroRegisterFailed { .. } => {
                    // v0.9 已移除磁贴全局触发，不再处理
                }
            }
        }

        // ---- 托盘 ----
        while let Ok(ev) = self.tray_rx.try_recv() {
            match ev {
                TrayEvent::Toggle => {
                    if self.sleep_active || self.sleep_after_freeze {
                        continue;
                    }
                    if self.splash_mode {
                        self.splash_mode = false;
                        self.splash_window_ready = false;
                    }
                    // 托盘点击本身会先让面板失焦触发自动收起；收起动画中再点托盘保持收起，不要又弹开
                    if self.visible {
                        self.hide_panel(ctx);
                    } else {
                        self.show_panel(ctx);
                    }
                }
                TrayEvent::Exit => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        // ---- 手柄事件 ----
        let mut pads = Vec::new();
        while let Ok(a) = self.pad_rx.try_recv() {
            pads.push(a);
        }
        let pad_recording = matches!(self.recording, Some(RecordTarget::PanelPad));
        for a in pads {
            if !self.visible || self.closing || pad_recording || self.sleep_active || self.sleep_after_freeze {
                continue;
            }
            if self.recording.is_some() {
                // 键盘热键录制期间：手柄只保留 B 取消，其余忽略，避免误操作底层界面
                if a == PadAction::B {
                    self.handle_input(InputAction::Back, ctx);
                }
                continue;
            }
            let ia = match a {
                PadAction::Up => Some(InputAction::Dir(NavDir::Up)),
                PadAction::Down => Some(InputAction::Dir(NavDir::Down)),
                PadAction::Left => Some(InputAction::Dir(NavDir::Left)),
                PadAction::Right => Some(InputAction::Dir(NavDir::Right)),
                PadAction::A => Some(InputAction::Accept),
                PadAction::B => Some(InputAction::Back),
                PadAction::X => Some(if self.page == Page::Fridge {
                    InputAction::AuxX
                } else {
                    InputAction::Refresh
                }),
                PadAction::Y => Some(InputAction::AuxY),
                PadAction::LB => Some(InputAction::PagePrev),
                PadAction::RB => Some(InputAction::PageNext),
                PadAction::Start => Some(InputAction::Start),
                PadAction::Back => Some(InputAction::GotoPage(Page::Home)),
            };
            if let Some(ia) = ia {
                self.handle_input(ia, ctx);
            }
        }
    }

    // ------------------------------------------------------------ 输入

    fn handle_input(&mut self, ia: InputAction, ctx: &Context) {
        // 云存档覆盖确认弹窗：方向键在按钮间移动，A 触发，B 取消
        if self.save_cloud_choice.is_some() {
            match ia {
                InputAction::Dir(d) => {
                    if self.nav.navigate_filtered(d, save_page::is_cloud_choice_item) {
                        ctx.request_repaint();
                    }
                }
                InputAction::Accept => {
                    if let Some(id) = self.nav.current() {
                        self.handle_save_cloud_choice_action(id, ctx);
                    }
                }
                InputAction::Back => {
                    self.close_save_cloud_choice();
                    ctx.request_repaint();
                }
                _ => {}
            }
            return;
        }
        // 阿里云盘扫码登录弹窗：方向键在按钮间移动，A 刷新 / 关闭，B 取消
        if self.cloud_login.is_some() {
            match ia {
                InputAction::Dir(d) => {
                    if self.nav.navigate_filtered(d, save_page::is_cloud_login_item) {
                        ctx.request_repaint();
                    }
                }
                InputAction::Accept => {
                    if let Some(id) = self.nav.current() {
                        self.handle_cloud_login_action(id, ctx);
                    }
                }
                InputAction::Back => self.close_cloud_login(ctx),
                _ => {}
            }
            return;
        }
        // 添加 / 编辑游戏弹窗（最上层）：方向键在弹窗按钮间移动，A 触发当前按钮（默认保存），B 取消
        if self.save_game_modal.is_some() {
            match ia {
                InputAction::Dir(d) => {
                    // 手柄方向键始终用于在弹窗控件间移动；先释放输入框焦点，避免焦点卡在文本框里
                    if let Some(f) = ctx.memory(|m| m.focused()) {
                        ctx.memory_mut(|m| m.surrender_focus(f));
                    }
                    if self.nav.navigate_filtered(d, save_page::is_save_modal_item) {
                        ctx.request_repaint();
                    }
                }
                InputAction::Accept => {
                    let cur = self.nav.current();
                    match cur {
                        Some(ids::SAVE_EDIT_CANCEL) => self.close_save_game_modal(ctx),
                        Some(ids::SAVE_EDIT_SAVE) => self.confirm_save_game_modal(ctx),
                        Some(id) if save_page::is_save_modal_item(id) => {
                            self.handle_save_modal_action(id, ctx)
                        }
                        _ => self.confirm_save_game_modal(ctx),
                    }
                }
                InputAction::Back => {
                    self.close_save_game_modal(ctx);
                }
                _ => {}
            }
            return;
        }
        // 启动参数弹窗：手柄 A 保存 / B 取消，其它输入屏蔽（文字由系统键盘 / 屏幕键盘输入）
        if self.args_modal.is_some() {
            match ia {
                InputAction::Accept => self.confirm_args_modal(ctx),
                InputAction::Back => self.cancel_args_modal(ctx),
                _ => {}
            }
            return;
        }
        // 磁贴命名弹窗：手柄 A 保存 / B 取消，其它输入屏蔽（文字由系统键盘 / 屏幕键盘输入）
        if self.name_modal.is_some() {
            match ia {
                InputAction::Accept => self.confirm_name_modal(ctx),
                InputAction::Back => self.cancel_name_modal(ctx),
                _ => {}
            }
            return;
        }
        // 进程页搜索弹窗：方向键在屏幕键盘 / 按钮间移动，A 触发当前项，B / Esc 取消
        if self.process_search_modal {
            match ia {
                InputAction::Dir(d) => {
                    let before = self.nav.current();
                    if self.nav.navigate(d) {
                        let cur = self.nav.current().unwrap_or(0);
                        if !process_page::modal_item(cur, true) {
                            if let Some(b) = before {
                                self.nav.focus(b);
                            }
                        } else {
                            ctx.request_repaint();
                        }
                    }
                }
                InputAction::Accept => {
                    let cur = self.nav.current().unwrap_or(0);
                    let id = if process_page::modal_item(cur, true) {
                        cur
                    } else {
                        ids::PROC_SEARCH_OK
                    };
                    self.handle_action(id, ctx);
                }
                InputAction::Back => self.cancel_process_search(ctx),
                _ => {}
            }
            return;
        }
        // 进程详情弹窗：方向键选择核心档位 / 按钮，A 确认，B / Esc 关闭
        if self.process_detail.is_some() {
            match ia {
                InputAction::Dir(d) => {
                    let before = self.nav.current();
                    if self.nav.navigate(d) {
                        let cur = self.nav.current().unwrap_or(0);
                        if !process_page::modal_item(cur, false) {
                            if let Some(b) = before {
                                self.nav.focus(b);
                            }
                        } else {
                            ctx.request_repaint();
                        }
                    }
                }
                InputAction::Accept => {
                    if let Some(id) = self.nav.current() {
                        if process_page::modal_item(id, false) {
                            self.handle_action(id, ctx);
                        }
                    }
                }
                InputAction::Back => self.close_process_detail(ctx),
                _ => {}
            }
            return;
        }
        // 冰箱页「结束任务」局部弹窗：A 确认 / B 取消，其它导航与页面切换按键全部屏蔽
        if self.fridge_close_confirm.is_some() {
            match ia {
                InputAction::Accept => self.confirm_fridge_close(ctx),
                InputAction::Back => self.cancel_fridge_close(ctx),
                _ => {}
            }
            return;
        }
        match ia {
            InputAction::Dir(d) => {
                let before = self.nav.current();
                if self.nav.navigate(d) {
                    // 虚拟键盘弹窗：方向键焦点始终留在键盘内部，避免跳到下层控件
                    if self.vk_modal.is_some() {
                        let cur = self.nav.current().unwrap_or(0);
                        if !ids::is_vk_item(cur) {
                            if let Some(b) = before {
                                self.nav.focus(b);
                            }
                        }
                    }
                    ctx.request_repaint();
                }
            }
            InputAction::Accept => {
                // 长按冻结进行中（或等待冻结完成 / 休眠倒计时）：忽略键盘自动重复 / 手柄重复的 Accept
                if self.freeze_hold.is_some() || self.sleep_after_freeze || self.sleep_active {
                    return;
                }
                if let Some(id) = self.nav.current() {
                    // 可冻结控件：A / Enter / Space 按下先进入“长按候选”，松开不足 3 秒再按普通点击执行
                    if self.can_start_accept_hold(id) {
                        let pad_a = input::pad_raw_now() & 0x1000 != 0;
                        self.freeze_hold = Some(FreezeHold {
                            id,
                            start: Instant::now(),
                            fired: false,
                            source: if pad_a { HoldSource::PadA } else { HoldSource::AcceptKey },
                        });
                        ctx.request_repaint();
                        return;
                    }
                    self.handle_action(id, ctx);
                }
            }
            InputAction::Back => self.handle_back(ctx),
            InputAction::Refresh => {
                if self.page == Page::Process {
                    self.cpu_tune.request_scan();
                    ctx.request_repaint();
                } else if self.page == Page::SaveSync {
                    self.refresh_save_page(ctx);
                } else {
                    self.do_refresh();
                }
            }
            InputAction::AuxX => self.page_x(ctx),
            InputAction::AuxY => self.page_y(ctx),
            InputAction::PagePrev => self.cycle_page(-1),
            InputAction::PageNext => self.cycle_page(1),
            InputAction::Start => self.toggle_settings(),
            InputAction::GotoPage(p) => self.goto(p),
        }
    }

    /// Esc / 手柄 B：按层级返回上一级；只有最外层（顶层页面）才收起工具箱。
    fn handle_back(&mut self, ctx: &Context) {
        if self.closing {
            return;
        }
        // 热键录制中：Esc / B 只取消录制，不关闭工具箱
        if self.recording.is_some() {
            self.cancel_recording(ctx);
            return;
        }
        // 云存档覆盖确认弹窗：B / Esc 取消
        if self.save_cloud_choice.is_some() {
            self.close_save_cloud_choice();
            ctx.request_repaint();
            return;
        }
        // 阿里云盘扫码登录弹窗：B / Esc 取消
        if self.cloud_login.is_some() {
            self.close_cloud_login(ctx);
            return;
        }
        // 添加 / 编辑游戏弹窗：B / Esc 取消
        if self.save_game_modal.is_some() {
            self.close_save_game_modal(ctx);
            return;
        }
        // 冰箱结束任务确认框：B 取消
        if self.fridge_close_confirm.is_some() {
            self.cancel_fridge_close(ctx);
            return;
        }
        // 启动参数弹窗：B 取消并回到启动参数按钮
        if self.args_modal.is_some() {
            self.cancel_args_modal(ctx);
            return;
        }
        // 磁贴命名弹窗：B 取消并回到名称按钮
        if self.name_modal.is_some() {
            self.cancel_name_modal(ctx);
            return;
        }
        // 进程搜索 / 详情弹窗：B 返回进程页
        if self.process_search_modal {
            self.cancel_process_search(ctx);
            return;
        }
        if self.process_detail.is_some() {
            self.close_process_detail(ctx);
            return;
        }
        // 虚拟键盘弹窗：B 返回上一层（设置页 / 动作弹窗 / 磁贴编辑页）
        if let Some(target) = self.vk_modal.take() {
            self.vk_mods = 0;
            self.nav.reset_base();
            let fid = match target {
                RecordTarget::PanelKey => ids::SET_HOTKEY_PANEL_VK,
                RecordTarget::MacroKey(_) if self.macro_modal.is_some() => ids::MACRO_MODAL_VK,
                _ => ids::MACRO_MODAL_VK,
            };
            self.nav.focus(fid);
            ctx.request_repaint();
            return;
        }
        // 磁贴动作 / 延迟 / 帧率弹窗：B 关闭弹窗，回到动作行
        if self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.macro_fps_modal.is_some()
        {
            self.handle_macro_action(ids::MACRO_MODAL_CANCEL, ctx);
            return;
        }
        // 磁贴编辑页：B 返回磁贴列表
        if self.page == Page::Macros {
            if self.macro_editing.is_some() {
                self.handle_macro_action(ids::MACRO_EDIT_BACK, ctx);
                return;
            }
            // 磁贴编辑模式：B 退出编辑模式（恢复普通磁贴）
            if self.macro_edit_mode {
                self.macro_exit_edit_mode(ctx);
                return;
            }
        }
        // 最外层：关闭工具箱面板
        if self.visible {
            self.hide_panel(ctx);
        }
        ctx.request_repaint();
    }

    /// 原生 EDIT 捕获的 Enter / Esc：按当前打开的弹窗分发（原生控件已处理文字、输入法与退格）。
    fn handle_native_input_keys(&mut self, ctx: &Context) {
        let keys = self.native_input.take_keys();
        if keys.is_empty() {
            return;
        }
        for key in keys {
            match key {
                native_input::EditKey::Escape => {
                    self.native_input.blur();
                    if self.save_game_modal.is_some() {
                        self.close_save_game_modal(ctx);
                    } else if self.args_modal.is_some() {
                        self.cancel_args_modal(ctx);
                    } else if self.name_modal.is_some() {
                        self.cancel_name_modal(ctx);
                    } else if self.process_search_modal {
                        self.cancel_process_search(ctx);
                    }
                }
                native_input::EditKey::Enter => {
                    self.native_input.blur();
                    if self.save_game_modal.is_some() {
                        self.confirm_save_game_modal(ctx);
                    } else if self.args_modal.is_some() {
                        self.confirm_args_modal(ctx);
                    } else if self.name_modal.is_some() {
                        self.confirm_name_modal(ctx);
                    } else if self.process_search_modal {
                        self.confirm_process_search(ctx);
                    }
                }
            }
        }
    }

    fn process_keyboard(&mut self, ctx: &Context) {
        if self.closing {
            return;
        }
        // ---- 云存档覆盖确认弹窗：只拦截 Esc 取消 ----
        if self.save_cloud_choice.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_save_cloud_choice();
                ctx.request_repaint();
            }
            return;
        }
        // ---- 阿里云盘扫码登录弹窗：只拦截 Esc 关闭 ----
        if self.cloud_login.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_cloud_login(ctx);
            }
            return;
        }
        // ---- 添加 / 编辑游戏弹窗：文字交给输入框，这里只拦截 Esc 取消 ----
        if self.save_game_modal.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_save_game_modal(ctx);
            }
            return;
        }
        // ---- 启动参数弹窗：文字交给输入框，这里只拦截 Esc 取消 ----
        if self.args_modal.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.cancel_args_modal(ctx);
            }
            return;
        }
        // ---- 磁贴命名弹窗：文字与 Enter 交给输入框处理（避免打断中文输入法上屏），这里只拦截 Esc 取消 ----
        if self.name_modal.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.cancel_name_modal(ctx);
            }
            return;
        }
        // ---- 进程搜索弹窗：文字交给输入框，Esc 取消 / Enter 搜索 ----
        if self.process_search_modal {
            let esc = ctx.input(|i| i.key_pressed(Key::Escape));
            let enter = ctx.input(|i| i.key_pressed(Key::Enter));
            if esc {
                self.cancel_process_search(ctx);
            } else if enter {
                self.confirm_process_search(ctx);
            }
            return;
        }
        // ---- 录制热键模式：只关心按键事件本身 ----
        if let Some(target) = self.recording {
            let evs: Vec<(Key, Modifiers, bool)> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        Event::Key {
                            key,
                            pressed,
                            modifiers,
                            ..
                        } => Some((*key, *modifiers, *pressed)),
                        _ => None,
                    })
                    .collect()
            });
            for (key, mods, pressed) in evs {
                if !pressed {
                    continue;
                }
                if key == Key::Escape {
                    self.cancel_recording(ctx);
                    break;
                }
                if matches!(target, RecordTarget::PanelPad) {
                    continue; // 手柄录制时忽略其它键盘按键
                }
                let Some(vk) = key_to_vk(key) else {
                    continue;
                };
                let mut m = mods_to_mask(mods);
                if macros::win_modifier_down() {
                    m |= store::MOD_WIN;
                }
                // 所有按键都支持：带修饰键的组合走 RegisterHotKey，无修饰键走低级键盘钩子
                if matches!(target, RecordTarget::PanelKey) && !macros::key_trigger_valid(m, vk)
                {
                    continue;
                }
                self.apply_recording(target, m, vk, ctx);
                break;
            }
            return;
        }

        // 虚拟键盘打开时：只允许 Esc 返回，避免方向键/数字键穿透到下层页面
        if self.vk_modal.is_some() {
            let esc = ctx.input(|i| i.key_pressed(Key::Escape));
            if esc {
                self.handle_back(ctx);
            }
            return;
        }

        let mut actions: Vec<InputAction> = Vec::new();
        ctx.input(|i| {
            let k = |key: Key| i.key_pressed(key);
            if k(Key::ArrowUp) {
                actions.push(InputAction::Dir(NavDir::Up));
            }
            if k(Key::ArrowDown) {
                actions.push(InputAction::Dir(NavDir::Down));
            }
            if k(Key::ArrowLeft) {
                actions.push(InputAction::Dir(NavDir::Left));
            }
            if k(Key::ArrowRight) {
                actions.push(InputAction::Dir(NavDir::Right));
            }
            if k(Key::Enter) || k(Key::Space) {
                actions.push(InputAction::Accept);
            }
            if k(Key::Escape) {
                actions.push(InputAction::Back);
            }
            if k(Key::PageUp) {
                actions.push(InputAction::PagePrev);
            }
            if k(Key::Tab) || k(Key::PageDown) {
                actions.push(InputAction::PageNext);
            }
            if k(Key::F5) {
                actions.push(InputAction::Refresh);
            }
            if k(Key::X) {
                actions.push(InputAction::AuxX);
            }
            if k(Key::Y) {
                actions.push(InputAction::AuxY);
            }
            if k(Key::Num1) {
                actions.push(InputAction::GotoPage(Page::Home));
            }
            if k(Key::Num2) {
                actions.push(InputAction::GotoPage(Page::Fridge));
            }
            if k(Key::Num3) {
                actions.push(InputAction::GotoPage(Page::Limiter));
            }
            if k(Key::Num4) {
                actions.push(InputAction::GotoPage(Page::Process));
            }
            if k(Key::Num5) {
                actions.push(InputAction::GotoPage(Page::Macros));
            }
            if k(Key::Num6) {
                actions.push(InputAction::GotoPage(Page::SaveSync));
            }
            if k(Key::Num7) {
                actions.push(InputAction::GotoPage(Page::Settings));
            }
        });
        for a in actions {
            self.handle_input(a, ctx);
        }
    }

    fn start_recording(&mut self, target: RecordTarget, ctx: &Context) {
        self.recording = Some(target);
        self.pad_capture_seen = 0;
        self.pad_capture_raw = 0;
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = true;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        if self.hwnd != 0 {
            unsafe {
                native::force_foreground(self.hwnd as native::HWND);
            }
        }
        let tip = match target {
            RecordTarget::PanelPad => "同时按下新的手柄组合键（2 个键以上），松开自动保存，Esc 取消",
            RecordTarget::PanelKey | RecordTarget::MacroKey(_) => {
                "按下新的快捷键，Esc 取消"
            }
        };
        self.toast(tip, false);
        ctx.request_repaint();
    }

    fn cancel_recording(&mut self, ctx: &Context) {
        let target = self.recording;
        self.recording = None;
        self.pad_capture_seen = 0;
        self.pad_capture_raw = 0;
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = false;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        match target {
            Some(RecordTarget::MacroKey(idx)) => self.focus_action_row(idx),
            Some(RecordTarget::PanelKey) => {
                self.nav.focus(ids::SET_HOTKEY_PANEL_KEY);
            }
            Some(RecordTarget::PanelPad) => {
                self.nav.focus(ids::SET_HOTKEY_PANEL_PAD);
            }
            None => {}
        }
        self.toast("已取消录制", false);
        ctx.request_repaint();
    }

    /// 手柄组合键录制：轮询 XInput 原始按键位，累计本次按下的所有键，全部松开后校验并保存。
    fn poll_pad_recording(&mut self, ctx: &Context) {
        if !matches!(self.recording, Some(RecordTarget::PanelPad)) {
            return;
        }
        let raw = input::read_pad_raw().unwrap_or(0);
        if raw != 0 {
            self.pad_capture_seen |= raw;
            self.pad_capture_raw = raw;
            ctx.request_repaint();
        } else if self.pad_capture_raw != 0 {
            self.pad_capture_raw = 0;
            let mask = self.pad_capture_seen;
            self.pad_capture_seen = 0;
            if mask == macros::PAD_B {
                // 掌机没有键盘时可单独按 B 取消录制
                self.cancel_recording(ctx);
            } else if store::pad_hotkey_valid(mask) {
                self.apply_pad_recording(mask, ctx);
            } else {
                self.toast("手柄快捷键需同时按 2 个按键（或单独 L3 / R3），请重新按下", true);
            }
            ctx.request_repaint();
        }
    }

    fn apply_pad_recording(&mut self, mask: u32, ctx: &Context) {
        self.settings.panel_pad_mask = mask;
        self.settings.save();
        self.recording = None;
        self.pad_capture_seen = 0;
        self.pad_capture_raw = 0;
        self.sync_hotkey_cfg();
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = false;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        self.nav.focus(ids::SET_HOTKEY_PANEL_PAD);
        self.toast(
            format!("手柄呼出快捷键已保存：{}", store::format_pad_hotkey(mask)),
            false,
        );
        ctx.request_repaint();
    }

    fn apply_recording(&mut self, target: RecordTarget, mods: u32, vk: u32, ctx: &Context) {
        match target {
            RecordTarget::PanelKey => {
                self.settings.panel_mods = mods;
                self.settings.panel_key = vk;
            }
            RecordTarget::PanelPad => return,
            RecordTarget::MacroKey(idx) => {
                if let Some(mid) = self.macro_editing {
                    if let Some(m) = self.macro_store.get_mut(mid) {
                        if let Some(a) = m.actions.get_mut(idx) {
                            *a = MacroAction::Key { mods, vk };
                        }
                    }
                }
                self.recording = None;
                if let Ok(mut cfg) = self.hotkey_cfg.lock() {
                    cfg.suspended = false;
                }
                self.save_macros(ctx);
                self.sync_hotkey_cfg();
                input::reload_hotkeys(&self.hotkey_hwnd);
                self.focus_action_row(idx);
                self.toast(format!("键盘操作已设为：{}", store::format_hotkey(mods, vk)), false);
                ctx.request_repaint();
                return;
            }
        }
        self.settings.save();
        self.recording = None;
        self.pad_capture_seen = 0;
        self.pad_capture_raw = 0;
        self.sync_hotkey_cfg();
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = false;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        let msg = match target {
            RecordTarget::PanelKey => {
                self.nav.focus(ids::SET_HOTKEY_PANEL_KEY);
                format!("呼出快捷键已保存：{}", self.settings.panel_hotkey_text())
            }
            _ => String::new(),
        };
        self.toast(msg, false);
        ctx.request_repaint();
    }

    pub fn drain_cpu_toasts(&mut self) {
        let toasts = self.cpu_tune.take_toasts();
        for (t, err) in toasts {
            self.toast(t, err);
        }
    }

    // ------------------------------------------------------------ 动作分发

    pub fn handle_action(&mut self, id: u64, ctx: &Context) {
        if self.sleep_active {
            return;
        }
        // 云存档覆盖确认弹窗打开时：只响应弹窗内控件，屏蔽底层页面
        if self.save_cloud_choice.is_some() {
            self.handle_save_cloud_choice_action(id, ctx);
            ctx.request_repaint();
            return;
        }
        // 阿里云盘扫码登录弹窗打开时：只响应弹窗内控件，屏蔽底层页面
        if self.cloud_login.is_some() {
            self.handle_cloud_login_action(id, ctx);
            ctx.request_repaint();
            return;
        }
        // 添加 / 编辑游戏弹窗打开时：只响应弹窗内控件，屏蔽底层页面
        if self.save_game_modal.is_some() {
            self.handle_save_modal_action(id, ctx);
            ctx.request_repaint();
            return;
        }
        // 进程页弹窗打开时：只响应弹窗内控件，屏蔽底层页面
        if self.process_search_modal {
            self.handle_process_search_action(id, ctx);
            ctx.request_repaint();
            return;
        }
        if self.process_detail.is_some() {
            self.handle_process_detail_action(id, ctx);
            ctx.request_repaint();
            return;
        }
        // 冰箱结束任务确认框打开时：只响应确认 / 取消 / 右上角收起，屏蔽底层控件
        if self.fridge_close_confirm.is_some() {
            match id {
                ids::FRIDGE_CLOSE_OK => self.confirm_fridge_close(ctx),
                ids::FRIDGE_CLOSE_CANCEL => self.cancel_fridge_close(ctx),
                ids::PANEL_HIDE => self.hide_panel(ctx),
                _ => {}
            }
            ctx.request_repaint();
            return;
        }
        if self.handle_macro_action(id, ctx) {
            ctx.request_repaint();
            return;
        }
        if self.handle_process_action(id, ctx) {
            ctx.request_repaint();
            return;
        }
        match id {
            ids::PANEL_HIDE => self.hide_panel(ctx),
            ids::NAV_HOME => self.goto(Page::Home),
            ids::NAV_FRIDGE => self.goto(Page::Fridge),
            ids::NAV_LIMITER => self.goto(Page::Limiter),
            ids::NAV_PROCESS => self.goto(Page::Process),
            ids::NAV_MACROS => self.goto(Page::Macros),
            ids::NAV_SAVE => self.goto(Page::SaveSync),
            ids::SAVE_ADD
            | ids::SAVE_LIBRARY
            | ids::SAVE_CLOUD_ACCOUNT
            | ids::SAVE_REFRESH
            | ids::SAVE_ACTION_PUSH
            | ids::SAVE_ACTION_PULL => self.handle_save_page_action(id, ctx),
            _ if ids::save_toggle_idx(id).is_some()
                || ids::save_row_edit_idx(id).is_some()
                || ids::save_row_del_idx(id).is_some() =>
            {
                self.handle_save_page_action(id, ctx)
            }
            ids::NAV_SETTINGS => self.goto(Page::Settings),

            ids::HOME_FREEZE | ids::FRIDGE_TOGGLE => self.action_freeze(ctx),
            ids::HOME_LIMIT | ids::LIMIT_TOGGLE => self.action_limit(ctx),
            ids::HOME_MUTE => self.action_mute(ctx),
            ids::HOME_FPS => self.goto(Page::Limiter),
            ids::HOME_REFRESH | ids::FRIDGE_REFRESH => self.do_refresh(),
            ids::HOME_GOTO_SETTINGS => self.goto(Page::Settings),

            ids::FRIDGE_THAW => {
                if let Some(rec) = self.monitor.frozen.clone() {
                    self.fridge.start_thaw(rec);
                }
            }
            ids::FRIDGE_AUTO => {
                self.monitor.clear_manual(&self.settings);
                self.toast("已切换为自动识别目标", false);
            }
            ids::FRIDGE_CLOSE_OK => self.confirm_fridge_close(ctx),
            ids::FRIDGE_CLOSE_CANCEL => self.cancel_fridge_close(ctx),
            ids::MACRO_EDIT_MODE => self.macro_toggle_edit_mode(ctx),

            ids::LIMIT_MINUS => {
                let fps = store::prev_fps_preset(self.limiter.target_fps, self.display_hz);
                self.limiter.set_target_fps(fps, &mut self.settings);
                if !self.limiter.active {
                    let target = self.monitor.target().cloned();
                    self.limiter.remember_target_fps(target.as_ref());
                }
            }
            ids::LIMIT_PLUS => {
                let fps = store::next_fps_preset(self.limiter.target_fps, self.display_hz);
                self.limiter.set_target_fps(fps, &mut self.settings);
                if !self.limiter.active {
                    let target = self.monitor.target().cloned();
                    self.limiter.remember_target_fps(target.as_ref());
                }
            }
            _ if ids::display_idx(id).is_some() => {
                let idx = ids::display_idx(id).unwrap_or(0);
                let displays = native::list_displays();
                if displays.len() <= 1 {
                    self.toast("仅检测到 1 台显示器", false);
                } else if let Some(next) = displays.get(idx).cloned() {
                    let stored = self.settings.panel_display.trim().to_string();
                    let new_stored = if next.primary {
                        String::new()
                    } else {
                        next.device.clone()
                    };
                    let same = stored.is_empty() == new_stored.is_empty()
                        && (stored.is_empty() || stored.eq_ignore_ascii_case(&new_stored));
                    if !same {
                        self.settings.panel_display = new_stored;
                        self.settings.save();
                        if self.visible && !self.closing && !self.splash_mode && self.hwnd != 0 {
                            let (x, y, w, h) = self.panel_geometry();
                            unsafe {
                                native::show_panel_window(self.hwnd as native::HWND, x, y, w, h, false);
                            }
                        }
                        self.toast(format!("面板已切换到 {}", next.label), false);
                        ctx.request_repaint();
                    }
                }
            }
            ids::LIMIT_REMEMBER => {
                let on = !self.settings.limit_remember;
                self.limiter.set_remember(on, &mut self.settings);
                self.toast(
                    if on {
                        "已开启：记住锁帧的游戏，下次启动自动恢复"
                    } else {
                        "已关闭自动恢复锁帧"
                    },
                    false,
                );
            }

            ids::SET_HOLD_MINUS | ids::SET_HOLD_PLUS => {
                let cur = self.settings.hold_secs();
                let next = if id == ids::SET_HOLD_PLUS { cur + 1 } else { cur.saturating_sub(1) };
                let next = next.clamp(store::HOLD_SECS_MIN, store::HOLD_SECS_MAX);
                if next != cur {
                    self.settings.freeze_hold_secs = next;
                    self.settings.save();
                    ctx.request_repaint();
                }
            }
            ids::SET_SLEEP_MINUS | ids::SET_SLEEP_PLUS => {
                let cur = self.settings.sleep_wait_secs();
                let next = if id == ids::SET_SLEEP_PLUS { cur + 1 } else { cur.saturating_sub(1) };
                let next = next.clamp(store::SLEEP_WAIT_MIN, store::SLEEP_WAIT_MAX);
                if next != cur {
                    self.settings.sleep_wait_secs = next;
                    self.settings.save();
                    ctx.request_repaint();
                }
            }
            ids::SET_AUTOSTART => {
                let want = !self.settings.autostart;
                match native::set_autostart(want) {
                    Ok(()) => {
                        self.settings.autostart = want;
                        self.settings.save();
                        self.toast(if want { "已开启开机自启" } else { "已关闭开机自启" }, false);
                    }
                    Err(e) => {
                        self.settings.autostart = native::autostart_enabled();
                        self.settings.save();
                        self.toast(format!("开机自启设置失败：{}", e), true);
                    }
                }
            }
            ids::SET_AUTO_UPDATE => {
                self.settings.auto_update = !self.settings.auto_update;
                self.settings.save();
                let on = self.settings.auto_update;
                if on {
                    self.updater.trigger_auto_soon();
                }
                self.toast(
                    if on {
                        "已开启自动更新"
                    } else {
                        "已关闭自动更新（仍可手动检查）"
                    },
                    false,
                );
            }
            ids::SET_UPDATE_ACTION => {
                match self.updater.click(ctx, self.settings.auto_update) {
                    crate::updater::ClickOutcome::None => {}
                    crate::updater::ClickOutcome::Toast(t, e) => self.toast(t, e),
                    crate::updater::ClickOutcome::ExitNow => {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            }
            ids::SET_AI_TEST => {
                self.native_input.blur();
                self.settings.ai_base_url = self.settings.ai_base_url.trim().to_string();
                self.settings.ai_model = self.settings.ai_model.trim().to_string();
                self.settings.ai_api_key = self.settings.ai_api_key.trim().to_string();
                self.settings.save();
                self.settings_dirty = false;
                let cfg = crate::ai::AiConfig::new(
                    &self.settings.ai_base_url,
                    &self.settings.ai_model,
                    &self.settings.ai_api_key,
                );
                if !cfg.is_configured() {
                    self.toast(cfg.missing_hint(), true);
                } else if self.ai_test_busy {
                    // 正在测试中，忽略重复点击
                } else {
                    self.ai_test_busy = true;
                    self.ai_test_msg = None;
                    let tx = self.ai_test_tx.clone();
                    let ctx2 = ctx.clone();
                    let _ = std::thread::Builder::new()
                        .name("gt-ai-test".into())
                        .spawn(move || {
                            let _ = tx.send(crate::ai::test_connection(&cfg));
                            ctx2.request_repaint();
                        });
                    self.toast("正在测试 AI 连接…", false);
                }
                ctx.request_repaint();
            }
            ids::SET_CLOUD_LOGIN => {
                self.native_input.blur();
                self.open_cloud_login(ctx, None, None);
            }
            ids::SET_CLOUD_LOGOUT => {
                self.native_input.blur();
                let auth = crate::cloud::CloudAuth::from_settings(&self.settings);
                if auth.is_logged_in() {
                    self.settings.cloud_refresh_token.clear();
                    self.settings.cloud_access_token.clear();
                    self.settings.cloud_token_expires_ms = 0;
                    self.settings.cloud_drive_id.clear();
                    self.settings.cloud_user_name.clear();
                    self.settings.save();
                    self.settings_dirty = false;
                    self.toast("已退出阿里云盘", false);
                    self.nav.focus(ids::SET_CLOUD_LOGIN);
                }
                ctx.request_repaint();
            }
            ids::SET_THEME_DEFAULT | ids::SET_THEME_FLOW => {
                let new_theme = if id == ids::SET_THEME_FLOW { "flow" } else { "default" };
                if self.settings.theme != new_theme {
                    self.settings.theme = new_theme.to_string();
                    self.settings.save();
                    self.toast(
                        if new_theme == "flow" {
                            "已切换为动态主题 · 熔光流影"
                        } else {
                            "已切换为静态主题 · 曜黑红魂"
                        },
                        false,
                    );
                }
                ctx.request_repaint();
            }
            ids::SET_HOTKEY_PANEL_KEY => self.start_recording(RecordTarget::PanelKey, ctx),
            ids::SET_HOTKEY_PANEL_PAD => self.start_recording(RecordTarget::PanelPad, ctx),
            ids::SET_ANIMATIONS => {
                self.settings.animations = !self.settings.animations;
                self.settings.save();
                theme::set_animations(self.settings.animations);
                if !self.settings.animations {
                    // 关闭动画：立即结束进行中的过渡
                    self.page_slide = None;
                    self.macro_view_anim = None;
                    if self.visible && !self.closing {
                        let (x, y, _, _) = self.panel_geometry();
                        unsafe {
                            native::move_panel_window(self.hwnd as native::HWND, x, y);
                        }
                        self.slide_t = 1.0;
                    }
                }
                let on = self.settings.animations;
                self.toast(
                    if on {
                        "已开启动画效果"
                    } else {
                        "已关闭动画效果（瞬时切换，占用更低）"
                    },
                    false,
                );
            }
            ids::SET_OPEN_DATA => {
                let dir = store::data_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
                self.toast(format!("已打开数据目录：{}", dir.display()), false);
            }
            ids::SET_EXIT => {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }

            _ if ids::is_row(id) => {
                let pid = ids::row_pid(id);
                let title = self
                    .monitor
                    .entries
                    .iter()
                    .find(|e| e.pid == pid)
                    .map(|e| e.display_title())
                    .unwrap_or_else(|| pid.to_string());
                self.monitor.select_manual(pid, &self.settings);
                self.toast(format!("已选择「{}」为目标", title), false);
            }
            _ if ids::is_preset(id) => {
                let fps = ids::preset_fps(id);
                self.limiter.set_target_fps(fps, &mut self.settings);
                // 点击任意帧率预设：若当前未锁帧，直接对当前目标自动开启锁帧
                if !self.limiter.active && !self.limiter.busy {
                    let target = self.monitor.target().cloned();
                    let frozen = self.monitor.frozen.clone();
                    self.limiter
                        .toggle_for(target.as_ref(), frozen.as_ref(), &mut self.settings);
                    self.drain_limiter_toasts();
                }
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    // ------------------------------------------------------------ 绘制

    fn draw(&mut self, ui: &mut Ui, ctx: &Context) {
        // 每帧由页面重新登记“可长按冻结控件”的矩形与可用性（供下一帧的长按检测使用）
        self.freeze_rect = None;
        let full = ui.max_rect();
        let p = ui.painter().clone();
        let flow = self.settings.theme_flow();
        theme::set_flow_active(flow);
        if flow {
            let t = ctx.input(|i| i.time) as f32;
            theme::panel_background_animated(&p, full, t);
        } else {
            theme::panel_background(&p, full);
        }

        let header_h = 54.0;
        // 7 个标签单排等宽：比两排省 38px 高度，把空间让给内容区
        let nav_h = 62.0;
        let header = Rect::from_min_max(full.min, Pos2::new(full.max.x, full.min.y + header_h));
        let nav_rect = Rect::from_min_max(Pos2::new(full.min.x, full.max.y - nav_h), full.max);
        let content = Rect::from_min_max(
            Pos2::new(full.left() + 14.0, header.bottom() + 10.0),
            Pos2::new(full.right() - 14.0, nav_rect.top() - 8.0),
        );

        self.draw_header(ui, ctx, header);

        // 页面切换：轻量横向滑入（约 0.16s，纯坐标偏移，不额外分配纹理）
        let mut page_dx = 0.0;
        if let Some((start, dir)) = self.page_slide {
            let t = (start.elapsed().as_secs_f32() / 0.16).min(1.0);
            if t >= 1.0 {
                self.page_slide = None;
            } else {
                page_dx = dir * (1.0 - ease_out_cubic(t)) * 18.0;
                ctx.request_repaint_after(Duration::from_millis(15));
            }
        }
        let page_area = if page_dx.abs() > 0.05 {
            content.translate(egui::vec2(page_dx, 0.0))
        } else {
            content
        };
        if page_dx.abs() > 0.05 {
            ui.set_clip_rect(content);
        }
        match self.page {
            Page::Home => self.page_home(ui, page_area),
            Page::Fridge => self.page_fridge(ui, page_area),
            Page::Limiter => self.page_limiter(ui, page_area),
            Page::Process => self.page_process(ui, page_area),
            Page::Macros => self.page_macros(ui, ctx, page_area),
            Page::SaveSync => self.page_save_sync(ui, page_area),
            Page::Settings => self.page_settings(ui, page_area),
        }
        ui.set_clip_rect(full);
        self.draw_bottom_nav(ui, ctx, nav_rect);
        self.draw_toast(&p, nav_rect, content, ctx);
        // 弹窗打开时拦截底层点击（注册在导航之后才能盖住导航/标题栏；弹窗都在 Foreground 层不受影响）
        if self.any_modal_open() {
            let _ = ui.interact(full, Id::new("modal_input_blocker"), Sense::click());
        }

        if self.recording.is_some() {
            self.draw_recording_overlay(ctx, full);
        }
        if self.name_modal.is_some() {
            self.draw_name_modal(ui, ctx, content);
        }
        if self.args_modal.is_some() {
            self.draw_args_modal(ui, ctx, content);
        }
        if self.save_game_modal.is_some() {
            self.draw_save_game_modal(ui, ctx, content);
        }
        if self.cloud_login.is_some() {
            self.draw_cloud_login_modal(ui, ctx, content);
        }
        if self.save_cloud_choice.is_some() {
            self.draw_save_cloud_choice_modal(ui, ctx, content);
        }
    }

    /// 是否有浮层/弹窗正在最前面（用于屏蔽底层导航与标题栏点击）。
    fn any_modal_open(&self) -> bool {
        self.recording.is_some()
            || self.name_modal.is_some()
            || self.args_modal.is_some()
            || self.save_game_modal.is_some()
            || self.cloud_login.is_some()
            || self.save_cloud_choice.is_some()
            || self.fridge_close_confirm.is_some()
            || self.process_search_modal
            || self.process_detail.is_some()
            || self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.macro_fps_modal.is_some()
            || self.vk_modal.is_some()
    }

    fn draw_header(&mut self, ui: &mut Ui, ctx: &Context, rect: Rect) {
        let p = ui.painter().clone();
        // 标题栏：深蓝黑渐变底 + 左侧红色渐变底线
        {
            use egui::epaint::{Vertex, WHITE_UV};
            let a = if theme::flow_active() { 226 } else { 255 };
            let mut m = egui::Mesh::default();
            m.vertices.push(Vertex { pos: rect.left_top(), uv: WHITE_UV, color: alpha(Color32::from_rgb(0x11, 0x1C, 0x2F), a) });
            m.vertices.push(Vertex { pos: rect.right_top(), uv: WHITE_UV, color: alpha(Color32::from_rgb(0x0A, 0x0F, 0x1A), a) });
            m.vertices.push(Vertex { pos: rect.left_bottom(), uv: WHITE_UV, color: alpha(Color32::from_rgb(0x0B, 0x12, 0x20), a) });
            m.vertices.push(Vertex { pos: rect.right_bottom(), uv: WHITE_UV, color: alpha(Color32::from_rgb(0x09, 0x0D, 0x16), a) });
            m.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
            p.add(egui::Shape::mesh(m));
        }
        {
            use egui::epaint::{Vertex, WHITE_UV};
            let x0 = rect.left() + 14.0;
            let x1 = (x0 + 230.0).min(rect.right() - 14.0);
            let y = rect.bottom() - 1.3;
            let mut m = egui::Mesh::default();
            let base = m.vertices.len() as u32;
            m.vertices.push(Vertex { pos: Pos2::new(x0, y - 1.2), uv: WHITE_UV, color: alpha(ROG_RED_BRIGHT, 235) });
            m.vertices.push(Vertex { pos: Pos2::new(x1, y - 1.2), uv: WHITE_UV, color: Color32::TRANSPARENT });
            m.vertices.push(Vertex { pos: Pos2::new(x0, y), uv: WHITE_UV, color: alpha(ROG_RED_BRIGHT, 235) });
            m.vertices.push(Vertex { pos: Pos2::new(x1, y), uv: WHITE_UV, color: Color32::TRANSPARENT });
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base + 1, base + 3, base + 2]);
            p.add(egui::Shape::mesh(m));
        }
        // ROG 斜切品牌标记（主红斜杠 + 细亮副斜杠）
        let bx = rect.left() + 15.0;
        let by = rect.top() + 14.5;
        p.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(bx + 4.2, by),
                Pos2::new(bx + 8.2, by),
                Pos2::new(bx + 4.2, by + 25.0),
                Pos2::new(bx, by + 25.0),
            ],
            ROG_RED,
            Stroke::NONE,
        ));
        p.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(bx + 11.8, by),
                Pos2::new(bx + 13.2, by),
                Pos2::new(bx + 9.2, by + 25.0),
                Pos2::new(bx + 7.8, by + 25.0),
            ],
            alpha(ROG_RED_BRIGHT, 225),
            Stroke::NONE,
        ));
        let title = "掌机拓展工具箱";
        p.text(
            Pos2::new(rect.left() + 33.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            bold(16.0),
            TEXT,
        );
        let title_w = p
            .layout_no_wrap(title.to_string(), bold(16.0), TEXT)
            .size()
            .x;
        let page_label = self.page.label();
        let page_lw = p
            .layout_no_wrap(page_label.to_string(), prop(9.8), TEXT2)
            .size()
            .x;
        let chip_w = page_lw + 27.0;
        let chip_h = 23.0;
        let chip_left = rect.left() + 33.0 + title_w + 10.0;
        let close_left = rect.right() - 14.0 - 40.0;
        if chip_left + chip_w < close_left - 8.0 {
            let chip = Rect::from_min_size(
                Pos2::new(chip_left, rect.center().y - chip_h * 0.5),
                egui::vec2(chip_w, chip_h),
            );
            p.rect_filled(chip, Rounding::same(chip_h * 0.5), alpha(CARD, 235));
            p.rect(
                chip,
                Rounding::same(chip_h * 0.5),
                Color32::TRANSPARENT,
                Stroke::new(1.0_f32, alpha(BORDER_LIGHT, 150)),
            );
            p.circle_filled(
                Pos2::new(chip.left() + 12.0, chip.center().y),
                2.3,
                ROG_RED_BRIGHT,
            );
            p.text(
                Pos2::new(chip.left() + 19.0, chip.center().y + 0.4),
                Align2::LEFT_CENTER,
                page_label,
                prop(9.8),
                TEXT2,
            );
        }

        // 右上关闭（收起面板到托盘）—— 40×40 触控热区
        let close = Rect::from_min_size(
            Pos2::new(close_left, rect.top() + 7.0),
            egui::vec2(40.0, 40.0),
        );
        let resp = ui.interact(close, Id::new(ids::PANEL_HIDE), Sense::click());
        let focused = self.nav.register(ids::PANEL_HIDE, close);
        let hovered = resp.hovered();
        let hover_t = anim_bool(ui.ctx(), Id::new("header_close_hover"), hovered, 0.10);
        if hover_t > 0.01 {
            p.rect_filled(close, Rounding::same(20.0), mix(Color32::TRANSPARENT, CARD_HOVER, hover_t));
            p.rect(
                close,
                Rounding::same(20.0),
                Color32::TRANSPARENT,
                Stroke::new(1.0_f32, alpha(BORDER_LIGHT, (180.0 * hover_t) as u8)),
            );
        }
        draw_icon(
            &p,
            "close",
            close.center(),
            7.4,
            mix(TEXT2, TEXT, hover_t),
            2.0,
        );
        if resp.clicked() {
            self.nav.focus(ids::PANEL_HIDE);
            self.pending_actions.push(ids::PANEL_HIDE);
        }
        focus_ring(ui, &p, ids::PANEL_HIDE, close, 20.0, focused);

        // 底部细分隔线
        hairline(&p, rect.left() + 14.0, rect.right() - 14.0, rect.bottom() - 0.5);
        let _ = ctx;
    }

    fn draw_bottom_nav(&mut self, ui: &mut Ui, _ctx: &Context, rect: Rect) {
        let p = ui.painter().clone();
        let nav_fill = if theme::flow_active() { alpha(nav_bg(), 228) } else { nav_bg() };
        p.rect_filled(rect, Rounding::ZERO, nav_fill);
        hairline(&p, rect.left(), rect.right(), rect.top());
        // 导航栏顶部左侧红色渐隐细线
        {
            use egui::epaint::{Vertex, WHITE_UV};
            let x0 = rect.left() + 10.0;
            let x1 = (x0 + 150.0).min(rect.right() - 10.0);
            let y = rect.top() + 0.6;
            let mut m = egui::Mesh::default();
            let b0 = m.vertices.len() as u32;
            m.vertices.push(Vertex { pos: Pos2::new(x0, y - 0.8), uv: WHITE_UV, color: alpha(ROG_RED_BRIGHT, 120) });
            m.vertices.push(Vertex { pos: Pos2::new(x1, y - 0.8), uv: WHITE_UV, color: Color32::TRANSPARENT });
            m.vertices.push(Vertex { pos: Pos2::new(x0, y + 0.8), uv: WHITE_UV, color: alpha(ROG_RED_BRIGHT, 120) });
            m.vertices.push(Vertex { pos: Pos2::new(x1, y + 0.8), uv: WHITE_UV, color: Color32::TRANSPARENT });
            m.indices.extend_from_slice(&[b0, b0 + 1, b0 + 2, b0 + 1, b0 + 3, b0 + 2]);
            p.add(egui::Shape::mesh(m));
        }
        let items: [(u64, &str, &str, Page); 7] = [
            (ids::NAV_HOME, "home", "控制台", Page::Home),
            (ids::NAV_FRIDGE, "snow", "冰箱", Page::Fridge),
            (ids::NAV_LIMITER, "gauge", "锁帧", Page::Limiter),
            (ids::NAV_PROCESS, "cpu", "进程", Page::Process),
            (ids::NAV_MACROS, "bolt", "磁贴", Page::Macros),
            (ids::NAV_SAVE, "sync", "存档", Page::SaveSync),
            (ids::NAV_SETTINGS, "gear", "设置", Page::Settings),
        ];
        let cell_w = rect.width() / items.len() as f32;
        let top_pad = 5.0_f32;
        let item_h = rect.height() - top_pad * 2.0;
        for (i, (id, icon, label, page)) in items.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(rect.left() + i as f32 * cell_w + 2.0, rect.top() + top_pad),
                egui::vec2(cell_w - 4.0, item_h),
            );
            let resp = ui.interact(r, Id::new(*id), Sense::click());
            let focused = self.nav.register(*id, r);
            let active = self.page == *page;
            let hovered = resp.hovered();
            let active_t = anim_bool(ui.ctx(), Id::new(("nav_active", *id)), active, 0.16);
            let hover_t = anim_bool(ui.ctx(), Id::new(("nav_hover", *id)), hovered, 0.10);
            let bg_t = active_t.max(hover_t * 0.6);
            if bg_t > 0.01 {
                let target_bg = if active { mix(CARD2, ROG_RED_BG, 0.62) } else { CARD2 };
                p.rect_filled(r, Rounding::same(12.0), mix(nav_bg(), target_bg, bg_t));
                if active_t > 0.01 {
                    p.rect(
                        r,
                        Rounding::same(12.0),
                        Color32::TRANSPARENT,
                        Stroke::new(1.0_f32, alpha(ROG_RED_BRIGHT, (150.0 * active_t) as u8)),
                    );
                    p.line_segment(
                        [
                            Pos2::new(r.left() + 12.0, r.top() + 0.8),
                            Pos2::new(r.right() - 12.0, r.top() + 0.8),
                        ],
                        Stroke::new(1.0_f32, alpha(Color32::WHITE, (20.0 * active_t) as u8)),
                    );
                }
            }
            if active_t > 0.01 {
                let bw = 22.0 * (0.4 + 0.6 * active_t);
                let bar = Rect::from_min_size(
                    Pos2::new(r.center().x - bw / 2.0, r.top() + 0.5),
                    egui::vec2(bw, 3.0),
                );
                p.rect_filled(bar, Rounding::same(1.5), alpha(ROG_RED_BRIGHT, (255.0 * active_t) as u8));
            }
            let focus_t = if focused { 1.0 } else { 0.0 };
            let text_t = active_t.max(hover_t * 0.85).max(focus_t * 0.55);
            let color = mix(mix(TEXT3, TEXT2, 0.62), TEXT, text_t);
            let icon_color = mix(color, ROG_RED_BRIGHT, active_t);
            let icon_pos = Pos2::new(r.center().x, r.top() + item_h * 0.36);
            if active_t > 0.01 {
                p.circle_filled(icon_pos, 15.0, alpha(ROG_RED_BRIGHT, (26.0 * active_t) as u8));
            }
            draw_icon(&p, icon, icon_pos, 9.2, icon_color, 1.9);
            p.text(
                Pos2::new(r.center().x, r.top() + item_h * 0.76),
                Align2::CENTER_CENTER,
                label,
                if active { bold(10.1) } else { prop(10.0) },
                color,
            );
            if resp.clicked() {
                self.nav.focus(*id);
                self.pending_actions.push(*id);
            }
            focus_ring(ui, &p, *id, r, 12.0, focused);
        }
    }

    fn draw_toast(&mut self, p: &egui::Painter, nav_rect: Rect, content: Rect, ctx: &Context) {
        let Some((text, error, at)) = self.status.clone() else {
            return;
        };
        let life = theme::toast_lifetime(error);
        let elapsed = at.elapsed();
        if elapsed > life {
            self.status = None;
            return;
        }
        let life_s = life.as_secs_f32();
        let (t_in, t_out) = if animations_enabled() {
            let t_in = ease_out_cubic((elapsed.as_secs_f32() / 0.16).min(1.0));
            let t_out = if elapsed.as_secs_f32() > life_s - 0.22 {
                (1.0 - ((elapsed.as_secs_f32() - (life_s - 0.22)) / 0.22)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            (t_in, t_out)
        } else {
            (1.0, 1.0)
        };
        let opacity = (t_in * t_out).clamp(0.0, 1.0);
        if opacity <= 0.01 {
            if elapsed > Duration::from_millis(150) && elapsed.as_secs_f32() < life_s - 0.26 {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
            return;
        }
        let dy = (1.0 - t_in) * 10.0;
        let mut pp = p.clone();
        pp.set_opacity(opacity);
        let p = &pp;
        let max_w = content.width() - 8.0;
        let (fg, bg, border) = if error {
            (
                Color32::from_rgb(0xFF, 0xDC, 0xDF),
                Color32::from_rgb(0x2C, 0x11, 0x16),
                alpha(RED, 200),
            )
        } else {
            (TEXT, mix(CARD3, BLUE_BG, 0.45), alpha(BLUE, 170))
        };
        let inner_w = (max_w - 58.0).max(80.0);
        let mut galley = p.layout(text.clone(), prop(11.2), fg, inner_w);
        // 超长报错最多显示两行，超出用省略号，避免文字溢出提示条
        if galley.size().y > 58.0 {
            let cut: String = text.chars().take(64).collect();
            galley = p.layout(format!("{}…", cut.trim_end()), prop(11.2), fg, inner_w);
        }
        let text_h = galley.size().y.min(58.0);
        let w = (galley.size().x.max(inner_w.min(galley.size().x)) + 58.0)
            .clamp(132.0, max_w);
        let h = (text_h + 20.0).clamp(40.0, 76.0);
        let r = Rect::from_min_size(
            Pos2::new(content.center().x - w / 2.0, nav_rect.top() - 12.0 - h + dy),
            egui::vec2(w, h),
        );
        p.rect(r, Rounding::same(12.0), bg, Stroke::new(1.0_f32, border));
        draw_icon(
            p,
            if error { "info" } else { "check" },
            Pos2::new(r.left() + 19.0, r.center().y),
            7.0,
            if error { RED } else { BLUE },
            2.0,
        );
        p.galley(
            Pos2::new(r.left() + 34.0, r.center().y - text_h / 2.0),
            galley,
            fg,
        );
        // 点一下提示条即可关闭（长报错不用等自动消失）
        let resp = ctx.input(|i| i.pointer.any_click()).then(|| ()).is_some()
            && ctx
                .pointer_interact_pos()
                .map(|pos| r.contains(pos))
                .unwrap_or(false);
        if resp {
            self.status = None;
            ctx.request_repaint();
        }
    }

    pub fn draw_recording_overlay(&mut self, ctx: &Context, full: Rect) {
        let Some(target) = self.recording else { return };
        let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("recording_overlay")));
        p.rect_filled(full, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, 210));

        let cw = (full.width() - 28.0).max(280.0);
        let card = Rect::from_center_size(full.center(), egui::vec2(cw, 228.0));
        p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(ROG_RED, 200)));

        let (title, combo, hint1, hint2): (String, String, &str, &str) = match target {
            RecordTarget::PanelKey => (
                "录制 · 键盘呼出快捷键".to_string(),
                self.settings.panel_hotkey_text(),
                "按下新的键盘呼出组合键（Ctrl / Alt / Shift / Win 修饰，或 F1–F24）",
                "Esc 或手柄 B 取消 · 录制期间原快捷键暂时停用",
            ),
            RecordTarget::PanelPad => {
                let cur = if self.pad_capture_seen != 0 {
                    store::format_pad_hotkey(self.pad_capture_seen)
                } else {
                    self.settings.panel_pad_text()
                };
                (
                    "录制 · 手柄呼出组合键".to_string(),
                    cur,
                    "同时按下 2 个或以上手柄按键（如 菜单+查看+X），全部松开自动保存",
                    "Esc 或单独按 B 取消 · 录制期间原呼出键暂时停用",
                )
            }
            RecordTarget::MacroKey(idx) => {
                let cur = self
                    .macro_editing
                    .and_then(|mid| self.macro_store.get(mid))
                    .and_then(|m| m.actions.get(idx))
                    .map(macros::action_text)
                    .unwrap_or_else(|| "未设置".to_string());
                (
                    "录制 · 键盘操作".to_string(),
                    cur,
                    "按下目标按键或组合键（如 Alt+Tab、Win+D、Enter）",
                    "Esc 或手柄 B 取消 · 录制期间所有热键暂时停用",
                )
            }
        };
        p.text(Pos2::new(card.left() + 20.0, card.top() + 32.0), Align2::LEFT_CENTER, &title, bold(15.0), TEXT);
        // 录制指示灯（呼吸闪烁；录制时本来就是 15ms 一帧，几乎不增加开销）
        let sec = ctx.input(|i| i.time) as f32;
        let pulse = 0.45 + 0.55 * (0.5 + 0.5 * (sec * 6.0).sin());
        p.circle_filled(
            Pos2::new(card.right() - 26.0, card.top() + 32.0),
            5.0,
            alpha(ROG_RED, (255.0 * pulse) as u8),
        );
        p.text(
            Pos2::new(card.left() + 20.0, card.top() + 60.0),
            Align2::LEFT_CENTER,
            "当前热键",
            prop(10.0),
            TEXT3,
        );
        let chip = Rect::from_min_size(Pos2::new(card.left() + 20.0, card.top() + 74.0), egui::vec2(card.width() - 40.0, 56.0));
        p.rect_filled(chip, Rounding::same(10.0), CARD3);
        p.rect_stroke(chip, Rounding::same(10.0), Stroke::new(1.0_f32, BORDER_LIGHT));
        text_elided(&p, chip.center(), Align2::CENTER_CENTER, &combo, bold(21.0), TEXT, chip.width() - 16.0);
        text_elided(
            &p,
            Pos2::new(card.left() + 20.0, card.top() + 158.0),
            Align2::LEFT_CENTER,
            hint1,
            prop(11.0),
            FOCUS_BORDER,
            card.width() - 40.0,
        );
        text_elided(
            &p,
            Pos2::new(card.left() + 20.0, card.top() + 188.0),
            Align2::LEFT_CENTER,
            hint2,
            prop(10.5),
            TEXT3,
            card.width() - 40.0,
        );
    }
}

fn mods_to_mask(m: Modifiers) -> u32 {
    let mut mask = 0u32;
    if m.ctrl || (m.command && !m.mac_cmd) {
        mask |= store::MOD_CONTROL;
    }
    if m.alt {
        mask |= store::MOD_ALT;
    }
    if m.shift {
        mask |= store::MOD_SHIFT;
    }
    mask
}

fn key_to_vk(key: Key) -> Option<u32> {
    // symbol_or_name：字母数字返回本身，标点返回符号（如 ";" / "[" / "\\"），其余返回名称
    let n = key.symbol_or_name();
    let bytes = n.as_bytes();
    if bytes.len() == 1 {
        let c = bytes[0] as char;
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(rest) = n.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u32>() {
            if (1..=24).contains(&num) {
                return Some(0x6F + num);
            }
        }
    }
    if let Some(rest) = n.strip_prefix("Num") {
        if let Ok(num) = rest.parse::<u32>() {
            if num <= 9 {
                return Some(0x60 + num);
            }
        }
    }
    Some(match n {
        " " | "Space" => 0x20,
        "Enter" | "Return" => 0x0D,
        "Tab" => 0x09,
        "Backspace" => 0x08,
        "Delete" | "Del" => 0x2E,
        "Insert" | "Ins" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" | "PgUp" => 0x21,
        "PageDown" | "PgDn" => 0x22,
        "Esc" | "Escape" => 0x1B,
        ":" | "Colon" => 0xBA,
        ";" | "Semicolon" => 0xBA,
        "=" | "Equal" | "Equals" => 0xBB,
        "+" | "Plus" => 0xBB,
        "," | "Comma" => 0xBC,
        "<" => 0xBC,
        "-" | "−" | "Minus" => 0xBD,
        "_" => 0xBD,
        "." | "Period" => 0xBE,
        ">" => 0xBE,
        "/" | "Slash" => 0xBF,
        "?" | "Questionmark" => 0xBF,
        "`" | "Backtick" => 0xC0,
        "~" => 0xC0,
        "[" | "OpenBracket" => 0xDB,
        "{" => 0xDB,
        "\\" | "Backslash" => 0xDC,
        "|" | "Pipe" => 0xDC,
        "]" | "CloseBracket" => 0xDD,
        "}" => 0xDD,
        "'" | "Quote" => 0xDE,
        "\"" => 0xDE,
        "!" => 0x31,
        "@" => 0x32,
        "#" => 0x33,
        "$" => 0x34,
        "%" => 0x35,
        "^" => 0x36,
        "&" => 0x37,
        "*" => 0x38,
        "(" => 0x39,
        ")" => 0x30,
        "Left" | "ArrowLeft" | "⏴" => 0x25,
        "Up" | "ArrowUp" | "⏶" => 0x26,
        "Right" | "ArrowRight" | "⏵" => 0x27,
        "Down" | "ArrowDown" | "⏷" => 0x28,
        _ => return None,
    })
}

impl App {
    pub fn update(&mut self, ctx: &Context) {
        // 首次帧：把无边框窗口设成工具窗口；v4.8 起启动动画直接用主窗口渲染，
        // 先在屏外把窗口调成卡片尺寸并等一帧让 winit 处理 WM_SIZE，避免 150% 缩放时首帧错位。
        if self.first_frame {
            self.first_frame = false;
            if self.hwnd != 0 {
                unsafe {
                    native::configure_tool_window(self.hwnd as native::HWND);
                }
                if self.splash_mode {
                    let (_, _, sw, sh) = Self::splash_geometry(ctx);
                    unsafe {
                        native::set_noactivate(self.hwnd as native::HWND, true);
                        native::show_panel_window(self.hwnd as native::HWND, -32000, -32000, sw, sh, false);
                    }
                    self.splash_window_ready = false;
                    ctx.request_repaint();
                    return;
                }
                let (_, _, w, h) = self.panel_geometry();
                unsafe {
                    native::hide_panel_window(self.hwnd as native::HWND, w, h);
                }
            } else {
                self.splash_mode = false;
            }
        }

        // 1) 异步结果 / 热键 / 托盘 / 手柄事件
        self.poll_async(ctx);
        // 1.05) AI 设置输入防抖保存
        if self.settings_dirty && self.last_settings_save.elapsed() >= Duration::from_millis(450) {
            self.settings_dirty = false;
            self.last_settings_save = Instant::now();
            self.settings.save();
        }

        // 1.1) 自动更新：轮询后台检查 / 下载结果，并按设置安排自动检查
        for (t, e) in self.updater.tick(ctx, self.settings.auto_update) {
            self.toast(t, e);
        }
        // 1.15) 刷新率同步（约 3 秒一次；接电视 / 换显示器后锁帧上限跟随）
        if self.last_hz_check.elapsed() >= Duration::from_secs(3) {
            self.refresh_display_hz();
        }

        // 1.2) 面板滑入 / 滑出动画 + 覆盖任务栏的周期性置顶
        self.tick_panel_anim(ctx);
        // 1.21) 跨 DPI 显示器 / 系统缩放变化后把面板重新贴齐屏幕物理尺寸
        self.sync_dpi_geometry(ctx);

        // 1.25) 点击工具箱以外（窗口失焦）→ 直接收起
        self.check_outside_focus(ctx);

        // 1.3) 手柄呼出组合键录制（轮询原始 XInput 按键位）
        if self.recording.is_some() {
            self.poll_pad_recording(ctx);
        }

        // 2) 键盘输入（面板可见且不在收起动画 / 休眠流程中）
        if self.visible && !self.closing && !self.sleep_active && !self.sleep_after_freeze {
            self.process_keyboard(ctx);
        }

        // 3) 周期扫描 + 锁帧心跳（隐藏到托盘时也保持，锁帧监测不断）
        let scan_ms = if self.visible { 600 } else { 900 };
        if self.last_scan.elapsed() >= Duration::from_millis(scan_ms) {
            self.last_scan = Instant::now();
            self.monitor.refresh(&self.settings, false);
        }
        {
            // 直接借用 monitor 的窗口列表与冻结记录，避免每帧克隆造成内存抖动
            let target_pid = self.monitor.target().map(|t| t.pid).unwrap_or(0);
            let sync_changed = match self.monitor.target() {
                Some(t) => self.limiter.sync_target_profile(Some(t), &mut self.settings),
                None => self.limiter.sync_target_profile(None, &mut self.settings),
            };
            if sync_changed {
                ctx.request_repaint();
            }
            let Monitor {
                entries, frozen, ..
            } = &self.monitor;
            let changed = self
                .limiter
                .tick(entries, frozen.as_ref(), target_pid, &mut self.settings);
            if changed {
                self.drain_limiter_toasts();
            }
        }
        // 3.1) 首页内存监控：展开在首页时约 1 秒刷新一次（单次 Win32 查询，开销可忽略）
        if self.visible && !self.closing && self.page == Page::Home && self.last_mem.elapsed() >= Duration::from_millis(1000) {
            self.last_mem = Instant::now();
            if let Some((used, total)) = native::system_memory_usage() {
                self.mem_used = used;
                self.mem_total = total;
            }
        }
        // 3.2) CPU 核心控制：仅进程亲和性，目标切换 / 冻结自动恢复，应用与维持均走后台线程
        {
            let panel_open = self.visible && !self.closing;
            let process_page = panel_open && self.page == Page::Process;
            self.cpu_tune.tick(panel_open, process_page);
            self.drain_cpu_toasts();
        }

        // 3.5) 启动提示动画：直接在主窗口里用 egui 画，到点自动收回屏外
        if self.splash_mode {
            self.update_splash(ctx);
            return;
        }

        // 4) 隐藏 / 收起中：不绘制（收起动画由 DWM 直接平移窗口已有画面）
        if !self.visible {
            self.native_input.blur();
            let fast = self.limiter.active
                || self.limiter.busy
                || self.fridge.busy
                || self.save_cloud_busy
                || self.cloud_login.is_some()
                || self.save_cloud_choice.is_some()
                || self.sleep_after_freeze
                || self.macro_running > 0;
            let hidden_delay = if self.sleep_after_freeze || self.macro_running > 0 {
                25
            } else if fast {
                250
            } else {
                900
            };
            ctx.request_repaint_after(Duration::from_millis(hidden_delay));
            return;
        }
        if self.closing {
            ctx.request_repaint_after(Duration::from_millis(15));
            return;
        }

        // 4.5) 长按冻结 3 秒检测（鼠标 / 手柄 A / 键盘 Enter/Space）
        self.poll_freeze_hold(ctx);

        // 记录弹窗出现时刻，用于弹窗入场动画
        let mk = if self.save_cloud_choice.is_some() {
            13
        } else if self.cloud_login.is_some() {
            12
        } else if self.save_game_modal.is_some() {
            11
        } else if self.name_modal.is_some() {
            5
        } else if self.args_modal.is_some() {
            9
        } else if self.process_search_modal {
            7
        } else if self.process_detail.is_some() {
            6
        } else if self.vk_modal.is_some() {
            4
        } else if self.macro_modal.is_some() {
            1
        } else if self.macro_delay_modal.is_some() {
            2
        } else if self.macro_fps_modal.is_some() {
            8
        } else if self.fridge_close_confirm.is_some() {
            3
        } else {
            0
        };
        if mk != self.modal_kind {
            self.modal_kind = mk;
            self.modal_open_at = Instant::now();
        }

        // 5) 绘制
        self.nav.begin_frame();
        self.native_input.begin_frame();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                self.draw(ui, ctx);
            });
        self.native_input
            .end_frame(ctx, self.visible && !self.closing, ctx.pixels_per_point());
        if self.nav.end_frame() {
            ctx.request_repaint();
        }

        // 6) 鼠标点击触发的动作（绘制期间收集）
        let acts = std::mem::take(&mut self.pending_actions);
        let swallow = self.suppress_freeze_click && self.freeze_hold.is_none();
        for id in acts {
            // 长按冻结 3 秒后松手：吞掉 egui 产生的普通 click，避免又触发一次冻结/解冻
            if swallow && matches!(id, ids::HOME_FREEZE | ids::FRIDGE_TOGGLE) {
                continue;
            }
            self.handle_action(id, ctx);
        }
        if self.freeze_hold.is_none() {
            self.suppress_freeze_click = false;
        }
        self.handle_native_input_keys(ctx);
        self.drain_cpu_toasts();

        // 7) 下一帧调度：动画 / 录制时 15ms 一帧；操作后短时加快；静置时降频到 450ms，降低占用
        let toast_anim = self
            .status
            .as_ref()
            .map(|(_, err, at)| {
                let e = at.elapsed();
                let life = theme::toast_lifetime(*err);
                e < Duration::from_millis(260)
                    || (e > life.saturating_sub(Duration::from_millis(260)) && e < life)
            })
            .unwrap_or(false);
        let modal_anim = self.modal_kind != 0
            && self.modal_open_at.elapsed() < Duration::from_millis(220);
        let animating = self.page_slide.is_some()
            || self.macro_view_anim.is_some()
            || toast_anim
            || modal_anim;
        let hot = self.limiter.active
            || self.limiter.busy
            || self.fridge.busy
            || self.sleep_after_freeze
            || self.recording.is_some()
            || self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.macro_fps_modal.is_some()
            || self.vk_modal.is_some()
            || self.name_modal.is_some()
            || self.args_modal.is_some()
            || self.macro_running > 0
            || self.list_scroll.is_animating()
            || self.fridge_close_confirm.is_some()
            || self.process_detail.is_some()
            || self.process_search_modal
            || self.save_game_modal.is_some()
            || self.cloud_login.is_some()
            || self.save_cloud_choice.is_some()
            || self.native_input.is_active()
            || self.save_cloud_busy
            || self
                .status
                .as_ref()
                .map(|(_, err, at)| at.elapsed() < theme::toast_lifetime(*err))
                .unwrap_or(false);
        let delay = if self.recording.is_some()
            || animating
            || self.freeze_hold.is_some()
            || self.list_scroll.is_animating()
        {
            15
        } else if self.macro_running > 0 {
            20
        } else if self.name_modal.is_some()
            || self.args_modal.is_some()
            || self.process_search_modal
            || self.save_game_modal.is_some()
            || self.cloud_login.is_some()
            || self.save_cloud_choice.is_some()
        {
            60
        } else if self.sleep_after_freeze || self.native_input.is_active() {
            30
        } else if hot {
            200
        } else {
            600
        };
        // 动态主题「熔光流影」：约 30fps 轻量重绘（每帧仅少量低透明度圆 / 网格，无逐像素采样）
        let delay = if self.settings.theme_flow()
            && self.visible
            && !self.closing
            && !self.splash_mode
        {
            delay.min(33)
        } else {
            delay
        };
        ctx.request_repaint_after(Duration::from_millis(delay));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // 退出工具箱：放行手柄、停止锁帧、把冰箱里的游戏全部解冻（与原 WPF 版行为一致）
        crate::padblock::set_active(false);
        self.cpu_tune.shutdown();
        self.limiter.shutdown();
        crate::fridge::thaw_all();
    }
}