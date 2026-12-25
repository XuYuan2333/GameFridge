//! 应用壳层：窗口/状态管理、输入分发、标题栏、侧栏、状态栏、全局弹窗。
pub mod pages;
pub mod theme;
pub mod widgets;

use crate::fridge::{FridgeResult, FridgeService};
use crate::input::{
    self, HotkeyCfg, HotkeyEvent, PadAction, SharedHotkeyCfg,
};
use crate::limiter::{rtss, FrameLimiter, LimitBackend};
use crate::monitor::Monitor;
use crate::store::{self, Settings, APP_VERSION};
use eframe::CreationContext;
use egui::{
    Align2, Color32, Context, Event, Id, Key, Modifiers, Order, Pos2, Rect, Rounding, Sense,
    Stroke, Ui, ViewportCommand,
};
use std::sync::atomic::AtomicIsize;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;
use widgets::*;

pub mod ids {
    pub const NAV_HOME: u64 = 1;
    pub const NAV_FRIDGE: u64 = 2;
    pub const NAV_LIMITER: u64 = 3;
    pub const NAV_SETTINGS: u64 = 4;

    pub const HOME_FREEZE: u64 = 10;
    pub const HOME_LIMIT: u64 = 11;
    pub const HOME_REFRESH: u64 = 12;
    pub const HOME_GOTO_FRIDGE: u64 = 13;
    pub const HOME_GOTO_LIMITER: u64 = 14;

    pub const FRIDGE_TOGGLE: u64 = 20;
    pub const FRIDGE_REFRESH: u64 = 21;
    pub const FRIDGE_SEARCH: u64 = 22;
    pub const FRIDGE_THAW: u64 = 23;

    pub const LIMIT_TOGGLE: u64 = 30;
    pub const LIMIT_MINUS: u64 = 31;
    pub const LIMIT_PLUS: u64 = 32;
    pub const LIMIT_BACKEND_BUILTIN: u64 = 33;
    pub const LIMIT_BACKEND_RTSS: u64 = 34;
    pub const LIMIT_REMEMBER: u64 = 35;

    pub const SET_HOTKEY_FREEZE: u64 = 40;
    pub const SET_HOTKEY_LIMIT: u64 = 41;
    pub const SET_OPEN_DATA: u64 = 42;

    pub const TITLE_MIN: u64 = 0x9001;
    pub const TITLE_MAX: u64 = 0x9002;
    pub const TITLE_CLOSE: u64 = 0x9003;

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
    Settings,
}

impl Page {
    pub fn index(self) -> i32 {
        match self {
            Page::Home => 0,
            Page::Fridge => 1,
            Page::Limiter => 2,
            Page::Settings => 3,
        }
    }
    pub fn from_index(i: i32) -> Page {
        match i.rem_euclid(4) {
            0 => Page::Home,
            1 => Page::Fridge,
            2 => Page::Limiter,
            _ => Page::Settings,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordTarget {
    Freeze,
    Limit,
}

enum InputAction {
    Dir(NavDir),
    Accept,
    Back,
    Refresh,
    AuxY,
    PagePrev,
    PageNext,
    Start,
    GotoPage(Page),
}

pub struct App {
    pub settings: Settings,
    pub monitor: Monitor,
    pub fridge: FridgeService,
    pub limiter: FrameLimiter,
    pub nav: Nav,
    pub page: Page,

    pub status: Option<(String, bool, Instant)>,
    pub fullscreen: bool,
    pub rtss_installed: bool,

    // 冰箱页状态
    pub filter: String,
    pub search_has_focus: bool,
    pub search_focus_req: bool,
    pub search_unfocus_req: bool,
    pub scroll_fridge: f32,

    // 热键录制
    pub recording: Option<RecordTarget>,
    hotkey_cfg: SharedHotkeyCfg,
    hotkey_hwnd: Arc<AtomicIsize>,
    hk_rx: mpsc::Receiver<HotkeyEvent>,

    pad_rx: mpsc::Receiver<PadAction>,

    pub pending_actions: Vec<u64>,
    last_scan: Instant,
    scale_init: bool,
}

impl App {
    pub fn new(cc: &CreationContext) -> Self {
        let ctx = cc.egui_ctx.clone();
        theme::setup(&ctx);

        let settings = Settings::load();
        let mut monitor = Monitor::new();
        monitor.refresh(&settings, true);
        let limiter = FrameLimiter::new(&settings);

        let (pad_tx, pad_rx) = mpsc::channel::<PadAction>();
        input::spawn_pad_thread(ctx.clone(), pad_tx);

        let (hk_tx, hk_rx) = mpsc::channel::<HotkeyEvent>();
        let hotkey_cfg: SharedHotkeyCfg = Arc::new(Mutex::new(HotkeyCfg {
            freeze_mods: settings.freeze_mods,
            freeze_key: settings.freeze_key,
            limit_mods: settings.limit_mods,
            limit_key: settings.limit_key,
            suspended: false,
        }));
        let hotkey_hwnd = input::spawn_hotkey_thread(ctx.clone(), hk_tx, hotkey_cfg.clone());

        Self {
            settings,
            monitor,
            fridge: FridgeService::default(),
            limiter,
            nav: Nav::new(),
            page: Page::Home,
            status: None,
            fullscreen: false,
            rtss_installed: rtss::installed(),
            filter: String::new(),
            search_has_focus: false,
            search_focus_req: false,
            search_unfocus_req: false,
            scroll_fridge: 0.0,
            recording: None,
            hotkey_cfg,
            hotkey_hwnd,
            hk_rx,
            pad_rx,
            pending_actions: Vec::new(),
            last_scan: Instant::now(),
            scale_init: false,
        }
    }

    // ------------------------------------------------------------ 状态小工具

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some((text.into(), error, Instant::now()));
    }

    fn current_status(&self) -> (String, bool) {
        if let Some((t, err, at)) = &self.status {
            if at.elapsed() < Duration::from_millis(5000) {
                return (t.clone(), *err);
            }
        }
        (
            "方向键移动 · A 确认 · B 返回 · X 刷新 · LB/RB 切换页面".into(),
            false,
        )
    }

    pub fn goto(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.nav.reset_base();
        }
    }

    pub fn do_refresh(&mut self) {
        let changed = self.monitor.refresh(&self.settings, true);
        let _ = changed;
        self.rtss_installed = rtss::installed();
        self.toast("已刷新窗口列表", false);
    }

    fn cycle_page(&mut self, delta: i32) {
        let next = Page::from_index(self.page.index() + delta);
        self.goto(next);
    }

    fn page_y(&mut self, ctx: &Context) {
        match self.page {
            Page::Home => self.do_refresh(),
            Page::Fridge => {
                self.monitor.clear_manual(&self.settings);
                self.toast("已恢复自动识别目标", false);
            }
            Page::Limiter => {
                let next = if self.limiter.backend == LimitBackend::BuiltIn {
                    LimitBackend::Rtss
                } else {
                    LimitBackend::BuiltIn
                };
                self.limiter.set_backend(next, &mut self.settings);
                self.toast(format!("锁帧引擎已切换为「{}」", next.label()), false);
            }
            Page::Settings => {}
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

    // ------------------------------------------------------------ 异步结果轮询

    fn action_freeze(&mut self, ctx: &Context) {
        let target = self.monitor.target().cloned();
        let frozen = self.monitor.frozen.clone();
        let limiter_pid = if self.limiter.active {
            Some(self.limiter.active_pid)
        } else {
            None
        };
        let mut toasts: Vec<(String, bool)> = Vec::new();
        self.fridge.toggle(
            &mut self.settings,
            target.as_ref(),
            limiter_pid,
            frozen.as_ref(),
            &mut toasts,
        );
        for (t, e) in toasts {
            self.toast(t, e);
        }
        ctx.request_repaint();
    }

    fn action_limit(&mut self, ctx: &Context) {
        let target = self.monitor.target().cloned();
        let frozen = self.monitor.frozen.clone();
        self.limiter
            .toggle_for(target.as_ref(), frozen.as_ref(), &mut self.settings);
        self.drain_limiter_toasts();
        ctx.request_repaint();
    }

    fn drain_limiter_toasts(&mut self) {
        let toasts = self.limiter.take_toasts();
        if let Some((last_t, last_e)) = toasts.last().cloned() {
            let error = toasts.iter().any(|(_, e)| *e);
            self.toast(last_t, last_e || error);
        }
    }

    fn poll_async(&mut self, ctx: &Context) {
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
                    ctx.request_repaint();
                }
                FridgeResult::Thawed { ok, title } => {
                    if ok {
                        self.toast(format!("已解冻「{}」", title), false);
                    } else {
                        self.toast("解冻失败：进程可能已退出，或需要管理员权限", true);
                    }
                    self.monitor.refresh(&self.settings, true);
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
                HotkeyEvent::Freeze => {
                    self.action_freeze(ctx);
                }
                HotkeyEvent::Limit => {
                    self.action_limit(ctx);
                }
                HotkeyEvent::RegisterFailed { freeze } => {
                    self.toast(
                        format!(
                            "{}热键被其它程序占用，请在设置页重新录制一个组合键",
                            if freeze { "冻结" } else { "锁帧" }
                        ),
                        true,
                    );
                }
            }
        }

        // ---- 手柄事件 ----
        let mut pads = Vec::new();
        while let Ok(a) = self.pad_rx.try_recv() {
            pads.push(a);
        }
        for a in pads {
            let ia = match a {
                PadAction::Up => Some(InputAction::Dir(NavDir::Up)),
                PadAction::Down => Some(InputAction::Dir(NavDir::Down)),
                PadAction::Left => Some(InputAction::Dir(NavDir::Left)),
                PadAction::Right => Some(InputAction::Dir(NavDir::Right)),
                PadAction::A => Some(InputAction::Accept),
                PadAction::B => Some(InputAction::Back),
                PadAction::X => Some(InputAction::Refresh),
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
        match ia {
            InputAction::Dir(d) => {
                // 搜索框聚焦时按方向键：先退出输入状态，再照常移动焦点
                if self.search_has_focus {
                    self.search_unfocus_req = true;
                    self.search_has_focus = false;
                }
                if self.nav.navigate(d) {
                    ctx.request_repaint();
                }
            }
            InputAction::Accept => {
                if let Some(id) = self.nav.current() {
                    self.handle_action(id, ctx);
                }
            }
            InputAction::Back => self.handle_back(ctx),
            InputAction::Refresh => self.do_refresh(),
            InputAction::AuxY => self.page_y(ctx),
            InputAction::PagePrev => self.cycle_page(-1),
            InputAction::PageNext => self.cycle_page(1),
            InputAction::Start => self.toggle_settings(),
            InputAction::GotoPage(p) => self.goto(p),
        }
    }

    fn handle_back(&mut self, ctx: &Context) {
        if self.recording.is_some() {
            self.cancel_recording(ctx);
            return;
        }
        if self.search_has_focus {
            if !self.filter.is_empty() {
                self.filter.clear();
            } else {
                self.search_unfocus_req = true;
            }
            ctx.request_repaint();
            return;
        }
        if self.page != Page::Home {
            self.goto(Page::Home);
            ctx.request_repaint();
        }
    }

    fn process_keyboard(&mut self, ctx: &Context) {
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
                let Some(vk) = key_to_vk(key) else {
                    continue;
                };
                let m = mods_to_mask(mods);
                if m == 0 {
                    self.toast("热键需包含 Ctrl / Alt / Shift 至少一个修饰键", true);
                    continue;
                }
                self.apply_recording(target, m, vk, ctx);
                break;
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
            if self.search_has_focus {
                if k(Key::Escape) {
                    actions.push(InputAction::Back);
                }
                // 上下键离开搜索框回到列表导航（左右键仍交给文本框移动光标）
                if k(Key::ArrowDown) {
                    actions.push(InputAction::Dir(NavDir::Down));
                }
                if k(Key::ArrowUp) {
                    actions.push(InputAction::Dir(NavDir::Up));
                }
                return;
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
                actions.push(InputAction::GotoPage(Page::Settings));
            }
        });
        for a in actions {
            self.handle_input(a, ctx);
        }
    }

    fn start_recording(&mut self, target: RecordTarget, ctx: &Context) {
        self.recording = Some(target);
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = true;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        self.toast("正在录制热键：按下新组合键，Esc 取消", false);
        ctx.request_repaint();
    }

    fn cancel_recording(&mut self, ctx: &Context) {
        self.recording = None;
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.suspended = false;
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        self.toast("已取消录制", false);
        ctx.request_repaint();
    }

    fn apply_recording(&mut self, target: RecordTarget, mods: u32, vk: u32, ctx: &Context) {
        match target {
            RecordTarget::Freeze => {
                self.settings.freeze_mods = mods;
                self.settings.freeze_key = vk;
            }
            RecordTarget::Limit => {
                self.settings.limit_mods = mods;
                self.settings.limit_key = vk;
            }
        }
        self.settings.save();
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.freeze_mods = self.settings.freeze_mods;
            cfg.freeze_key = self.settings.freeze_key;
            cfg.limit_mods = self.settings.limit_mods;
            cfg.limit_key = self.settings.limit_key;
            cfg.suspended = false;
        }
        self.recording = None;
        input::reload_hotkeys(&self.hotkey_hwnd);
        self.toast(
            format!(
                "热键已保存：{}",
                if target == RecordTarget::Freeze {
                    self.settings.freeze_hotkey_text()
                } else {
                    self.settings.limit_hotkey_text()
                }
            ),
            false,
        );
        ctx.request_repaint();
    }

    // ------------------------------------------------------------ 动作分发

    pub fn handle_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::NAV_HOME => self.goto(Page::Home),
            ids::NAV_FRIDGE => self.goto(Page::Fridge),
            ids::NAV_LIMITER => self.goto(Page::Limiter),
            ids::NAV_SETTINGS => self.goto(Page::Settings),

            ids::HOME_FREEZE | ids::FRIDGE_TOGGLE => {
                self.action_freeze(ctx);
            }
            ids::HOME_LIMIT | ids::LIMIT_TOGGLE => {
                self.action_limit(ctx);
            }
            ids::HOME_REFRESH | ids::FRIDGE_REFRESH => self.do_refresh(),
            ids::HOME_GOTO_FRIDGE => self.goto(Page::Fridge),
            ids::HOME_GOTO_LIMITER => self.goto(Page::Limiter),

            ids::FRIDGE_SEARCH => {
                self.search_focus_req = true;
            }
            ids::FRIDGE_THAW => {
                if let Some(rec) = self.monitor.frozen.clone() {
                    self.fridge.start_thaw(rec);
                }
            }
            ids::LIMIT_MINUS => {
                let fps = self.limiter.target_fps - 5;
                self.limiter.set_target_fps(fps, &mut self.settings);
            }
            ids::LIMIT_PLUS => {
                let fps = self.limiter.target_fps + 5;
                self.limiter.set_target_fps(fps, &mut self.settings);
            }
            ids::LIMIT_BACKEND_BUILTIN => {
                self.limiter.set_backend(LimitBackend::BuiltIn, &mut self.settings);
                self.drain_limiter_toasts();
            }
            ids::LIMIT_BACKEND_RTSS => {
                self.limiter.set_backend(LimitBackend::Rtss, &mut self.settings);
                self.drain_limiter_toasts();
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
            ids::SET_HOTKEY_FREEZE => self.start_recording(RecordTarget::Freeze, ctx),
            ids::SET_HOTKEY_LIMIT => self.start_recording(RecordTarget::Limit, ctx),
            ids::SET_OPEN_DATA => {
                let dir = store::data_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
                self.toast(format!("已打开数据目录：{}", dir.display()), false);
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
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    // ------------------------------------------------------------ 主循环

    fn apply_scale_fit(&mut self, ctx: &Context) {
        if self.scale_init {
            return;
        }
        // 等窗口连上显示器后再取逻辑分辨率（monitor_size 为逻辑点）
        let Some(mon) = ctx.input(|i| i.viewport().monitor_size) else {
            return;
        };
        self.scale_init = true;
        if mon.y <= 780.0 && mon.x <= 1400.0 {
            // 7 寸掌机 1080p@150%（1280×720 逻辑分辨率）等小屏：直接最大化铺满工作区
            if !self.fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        } else if mon.x < 1100.0 {
            // 极窄屏：整体缩放 UI，保证内容不裁切
            let pp = ctx.pixels_per_point();
            let fit = (mon.x / 1100.0).max(0.75);
            ctx.set_pixels_per_point((pp * fit * 100.0).round() / 100.0);
        }
    }

    fn draw(&mut self, ui: &mut Ui, ctx: &Context) {
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, Rounding::ZERO, BG);

        let title_h = 40.0;
        let status_h = 32.0;
        let sidebar_w = 184.0;

        let title_rect = Rect::from_min_max(full.min, Pos2::new(full.max.x, full.min.y + title_h));
        let status_rect =
            Rect::from_min_max(Pos2::new(full.min.x, full.max.y - status_h), full.max);
        let sidebar_rect = Rect::from_min_max(
            Pos2::new(full.min.x, title_rect.bottom()),
            Pos2::new(full.min.x + sidebar_w, status_rect.top()),
        );
        let content = Rect::from_min_max(
            Pos2::new(sidebar_rect.right() + 18.0, title_rect.bottom() + 14.0),
            Pos2::new(full.max.x - 18.0, status_rect.top() - 12.0),
        );

        self.draw_title_bar(ui, ctx, title_rect);
        self.draw_sidebar(ui, sidebar_rect);
        match self.page {
            Page::Home => self.page_home(ui, content),
            Page::Fridge => self.page_fridge(ui, content),
            Page::Limiter => self.page_limiter(ui, content),
            Page::Settings => self.page_settings(ui, content),
        }
        self.draw_status_bar(ui, status_rect);

        if self.recording.is_some() {
            self.draw_recording_overlay(ctx, full);
        }
    }

    fn draw_title_bar(&mut self, ui: &mut Ui, ctx: &Context, rect: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(rect, Rounding::ZERO, TITLEBAR_BG);
        p.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0_f32, BORDER),
        );

        // 窗口按钮（鼠标专用，不进入手柄焦点）
        let bw = 44.0;
        let close_rect = Rect::from_min_size(Pos2::new(rect.right() - bw, rect.top()), egui::vec2(bw, rect.height()));
        let max_rect = close_rect.translate(egui::vec2(-bw, 0.0));
        let min_rect = max_rect.translate(egui::vec2(-bw, 0.0));

        let drag_rect = Rect::from_min_max(rect.min, Pos2::new(min_rect.left(), rect.bottom()));
        let drag = ui.interact(drag_rect, Id::new("titlebar.drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            self.toggle_fullscreen(ctx);
        }

        // Logo + 标题
        draw_icon(&p, "gamepad", Pos2::new(rect.left() + 24.0, rect.center().y), 9.0, BLUE, 1.8);
        p.text(
            Pos2::new(rect.left() + 42.0, rect.center().y + 0.5),
            Align2::LEFT_CENTER,
            "GAME TOOLBOX",
            bold(13.0),
            TEXT,
        );
        p.text(
            Pos2::new(rect.left() + 172.0, rect.center().y + 0.5),
            Align2::LEFT_CENTER,
            "掌机游戏工具箱 · 冰箱 + 锁帧",
            prop(11.5),
            TEXT3,
        );

        let mut close_hover = false;
        for (i, (r, icon, danger)) in [
            (min_rect, "min", false),
            (max_rect, if self.fullscreen { "restore" } else { "max" }, false),
            (close_rect, "close", true),
        ]
        .into_iter()
        .enumerate()
        {
            let id = [ids::TITLE_MIN, ids::TITLE_MAX, ids::TITLE_CLOSE][i];
            let resp = ui.interact(r, Id::new(id), Sense::click());
            let hover = resp.hovered();
            if hover {
                let bg = if danger {
                    Color32::from_rgb(0xC4, 0x3B, 0x3B)
                } else {
                    CARD2
                };
                p.rect_filled(r.shrink(2.0), Rounding::same(8.0), bg);
            }
            let fg = if hover { Color32::WHITE } else { TEXT2 };
            draw_icon(&p, icon, r.center(), 8.5, fg, 1.6);
            if resp.clicked() {
                match id {
                    ids::TITLE_MIN => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    ids::TITLE_MAX => self.toggle_fullscreen(ctx),
                    ids::TITLE_CLOSE => {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    _ => {}
                }
            }
            if id == ids::TITLE_CLOSE {
                close_hover = hover;
            }
        }
        let _ = close_hover;
    }

    fn toggle_fullscreen(&mut self, ctx: &Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        ctx.request_repaint();
    }

    fn draw_sidebar(&mut self, ui: &mut Ui, rect: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(rect, Rounding::ZERO, SIDEBAR_BG);
        p.line_segment(
            [rect.right_top(), rect.right_bottom()],
            Stroke::new(1.0_f32, BORDER),
        );

        let items = [
            (ids::NAV_HOME, "home", "总览", Page::Home),
            (ids::NAV_FRIDGE, "snow", "游戏冰箱", Page::Fridge),
            (ids::NAV_LIMITER, "gauge", "帧率锁定", Page::Limiter),
            (ids::NAV_SETTINGS, "gear", "设置", Page::Settings),
        ];
        let mut y = rect.top() + 14.0;
        for (id, icon, label, page) in items {
            let r = Rect::from_min_size(Pos2::new(rect.left() + 10.0, y), egui::vec2(rect.width() - 20.0, 46.0));
            let active = self.page == page;
            let resp = ui.interact(r, Id::new(id), Sense::click());
            let focused = self.nav.register(id, r);
            let hovered = resp.hovered();
            let clicked = resp.clicked();
            if clicked {
                self.nav.focus(id);
                self.pending_actions.push(id);
            }
            let bg = if active {
                BLUE_BG
            } else if hovered {
                CARD
            } else {
                Color32::TRANSPARENT
            };
            if bg != Color32::TRANSPARENT {
                p.rect_filled(r, Rounding::same(11.0), bg);
            }
            if active {
                let bar = Rect::from_min_size(Pos2::new(r.left() + 1.0, r.top() + 12.0), egui::vec2(3.0, r.height() - 24.0));
                p.rect_filled(bar, Rounding::same(1.5), BLUE);
            }
            let fg = if active {
                TEXT
            } else if hovered || focused {
                TEXT
            } else {
                TEXT2
            };
            let icon_color = if active { BLUE } else { fg };
            draw_icon(&p, icon, Pos2::new(r.left() + 30.0, r.center().y), 9.5, icon_color, 1.8);
            p.text(
                Pos2::new(r.left() + 52.0, r.center().y + 0.5),
                Align2::LEFT_CENTER,
                label,
                if active { bold(15.0) } else { prop(15.0) },
                fg,
            );
            focus_ring(ui, &p, id, r, 11.0, focused);
            y += 46.0 + 6.0;
        }

        // 底部当前目标小卡片
        let card_h = 96.0;
        let cr = Rect::from_min_size(
            Pos2::new(rect.left() + 10.0, rect.bottom() - card_h - 12.0),
            egui::vec2(rect.width() - 20.0, card_h),
        );
        p.rect(cr, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, BORDER));
        p.text(Pos2::new(cr.left() + 12.0, cr.top() + 16.0), Align2::LEFT_CENTER, "当前目标", prop(11.0), TEXT3);

        let (title, sub, pill_text, pill_bg, pill_fg) = if let Some(f) = &self.monitor.frozen {
            (
                f.title(),
                format!("{} · PID {}", f.process_name, f.pid),
                "已冻结".to_string(),
                AMBER_BG,
                AMBER,
            )
        } else if self.fridge.busy {
            (
                "处理中…".to_string(),
                self.fridge.busy_text.clone(),
                "忙碌".to_string(),
                BLUE_BG,
                BLUE,
            )
        } else if let Some(t) = self.monitor.target() {
            let (pt, pb, pf) = if self.limiter.active && self.limiter.active_pid == t.pid {
                ("已锁定".to_string(), GREEN_BG, GREEN)
            } else if t.is_foreground {
                ("前台".to_string(), BLUE_BG, BLUE)
            } else if t.fullscreen {
                ("全屏".to_string(), PURPLE_BG, PURPLE)
            } else {
                ("已选择".to_string(), CARD3, TEXT2)
            };
            (
                t.display_title(),
                format!("{} · PID {}", t.name, t.pid),
                pt,
                pb,
                pf,
            )
        } else {
            (
                "未检测到游戏".to_string(),
                "启动游戏后自动识别".to_string(),
                "空闲".to_string(),
                CARD3,
                TEXT2,
            )
        };
        text_elided(
            &p,
            Pos2::new(cr.left() + 12.0, cr.top() + 40.0),
            Align2::LEFT_CENTER,
            &title,
            bold(14.0),
            TEXT,
            cr.width() - 24.0,
        );
        text_elided(
            &p,
            Pos2::new(cr.left() + 12.0, cr.top() + 60.0),
            Align2::LEFT_CENTER,
            &sub,
            prop(11.5),
            TEXT2,
            cr.width() - 24.0,
        );
        pill(
            &p,
            Pos2::new(cr.left() + 12.0, cr.bottom() - 14.0),
            Align2::LEFT_CENTER,
            &pill_text,
            pill_bg,
            pill_fg,
            10.5,
        );
    }

    fn draw_status_bar(&mut self, ui: &Ui, rect: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(rect, Rounding::ZERO, TITLEBAR_BG);
        p.line_segment(
            [rect.left_top(), rect.right_top()],
            Stroke::new(1.0_f32, BORDER),
        );
        let (text, error) = self.current_status();
        let dot_color = if error { RED } else { GREEN };
        p.circle_filled(Pos2::new(rect.left() + 16.0, rect.center().y), 3.5, dot_color);
        let hint = "方向键 移动 · A 确认 · B 返回 · X 刷新 · LB/RB 切页";
        let hint_w = 330.0;
        let show_hint = rect.width() > 900.0;
        p.text(
            Pos2::new(rect.right() - 14.0, rect.center().y + 0.5),
            Align2::RIGHT_CENTER,
            hint,
            prop(11.0),
            TEXT3,
        );
        let text_max = rect.width() - 40.0 - if show_hint { hint_w } else { 0.0 };
        text_elided(
            &p,
            Pos2::new(rect.left() + 28.0, rect.center().y + 0.5),
            Align2::LEFT_CENTER,
            &text,
            prop(12.0),
            if error { RED } else { TEXT2 },
            text_max,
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
    let n = key.name();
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
        "Space" => 0x20,
        "Enter" => 0x0D,
        "Tab" => 0x09,
        "Backspace" => 0x08,
        "Delete" => 0x2E,
        "Insert" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        _ => return None,
    })
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.apply_scale_fit(ctx);

        // 1) 异步结果 / 热键 / 手柄事件
        self.poll_async(ctx);

        // 2) 键盘输入
        self.process_keyboard(ctx);

        // 3) 周期扫描 + 锁帧心跳（约 600ms 一次）
        if self.last_scan.elapsed() >= Duration::from_millis(600) {
            self.last_scan = Instant::now();
            self.monitor.refresh(&self.settings, false);
            self.rtss_installed = rtss::installed();
        }
        {
            let Monitor {
                entries, frozen, ..
            } = &self.monitor;
            let changed = self.limiter.tick(entries, frozen.as_ref(), &mut self.settings);
            if changed {
                self.drain_limiter_toasts();
            }
        }

        // 4) 绘制
        self.nav.begin_frame();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG))
            .show(ctx, |ui| {
                self.draw(ui, ctx);
            });
        if self.nav.end_frame() {
            ctx.request_repaint();
        }

        // 5) 鼠标点击触发的动作（绘制期间收集）
        let acts = std::mem::take(&mut self.pending_actions);
        for id in acts {
            self.handle_action(id, ctx);
        }

        // 6) 下一帧调度：事件驱动 + 低频心跳（比 WPF 版少很多无效重绘）
        let fast = self.limiter.active || self.limiter.busy || self.fridge.busy;
        ctx.request_repaint_after(Duration::from_millis(if fast { 200 } else { 500 }));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // 退出工具箱：先停止锁帧，再把冰箱里的游戏全部解冻（与原 WPF 版行为一致）
        self.limiter.shutdown();
        crate::fridge::thaw_all();
    }
}