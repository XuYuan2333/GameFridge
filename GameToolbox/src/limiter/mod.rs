//! 帧率锁定服务：管理「当前锁定的游戏 / 目标帧率 / 引擎后端」，内置引擎与 RTSS 后端都在这里调度。
//! 全部状态在 UI 线程读写，tick() 由界面定时（250ms）驱动。
pub mod inject;
pub mod rtss;
pub mod shm;

use crate::fridge;
use crate::native::{self, WindowEntry};
use crate::store::{FrozenRecord, Settings, MAX_FPS, MIN_FPS};
use shm::Shm;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LimitBackend {
    BuiltIn = 0,
    Rtss = 1,
}

impl LimitBackend {
    pub fn label(self) -> &'static str {
        match self {
            LimitBackend::BuiltIn => "内置引擎",
            LimitBackend::Rtss => "RTSS",
        }
    }
}

struct RtssStartResult {
    ok: bool,
    error: String,
    notice: String,
}

pub struct FrameLimiter {
    pub backend: LimitBackend,
    pub target_fps: i32,

    pub active: bool,
    pub busy: bool,
    pub busy_text: String,
    pub active_pid: u32,
    pub active_title: String,
    pub active_proc_name: String,
    pub active_exe_path: String,
    pub last_error: String,
    pub notice: String,
    pub measured_fps: f64,

    shm: Option<Shm>,
    toasts: Vec<(String, bool)>,
    anti_cheat_cache: HashMap<String, Option<String>>,

    pending: Option<WindowEntry>,
    pending_auto: bool,
    last_attempt_pid: u32,
    start_phase: i32, // 0 空闲 / 1 内置注入等待 / 3 RTSS 等待
    start_deadline: Instant,
    inject_rx: Option<Receiver<Result<(), String>>>,
    rtss_rx: Option<Receiver<RtssStartResult>>,

    last_frame_count: i64,
    last_sample: Instant,
    auto_blocked_pid: u32,
    rtss_ticks: u32,
    clock_start: Instant,
}

impl FrameLimiter {
    pub fn new(settings: &Settings) -> Self {
        let limiter = Self {
            backend: if settings.limit_backend == 1 {
                LimitBackend::Rtss
            } else {
                LimitBackend::BuiltIn
            },
            target_fps: clamp_fps(settings.limit_fps),
            active: false,
            busy: false,
            busy_text: String::new(),
            active_pid: 0,
            active_title: String::new(),
            active_proc_name: String::new(),
            active_exe_path: String::new(),
            last_error: String::new(),
            notice: String::new(),
            measured_fps: 0.0,
            shm: None,
            toasts: Vec::new(),
            anti_cheat_cache: HashMap::new(),
            pending: None,
            pending_auto: false,
            last_attempt_pid: 0,
            start_phase: 0,
            start_deadline: Instant::now(),
            inject_rx: None,
            rtss_rx: None,
            last_frame_count: -1,
            last_sample: Instant::now(),
            auto_blocked_pid: 0,
            rtss_ticks: 0,
            clock_start: Instant::now(),
        };
        // 已选 RTSS 且记住了锁帧：启动时就静默申请授权拉起 RTSS，保证它早于游戏启动。
        if limiter.backend == LimitBackend::Rtss && Self::has_remembered_target(settings) {
            rtss::prewarm_async(false);
        }
        limiter
    }

    fn now_ms(&self) -> u64 {
        self.clock_start.elapsed().as_millis() as u64
    }

    pub fn take_toasts(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.toasts)
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push((text.into(), error));
    }

    // ------------------------------------------------------------ 用户操作

    pub fn set_target_fps(&mut self, fps: i32, settings: &mut Settings) {
        let fps = clamp_fps(fps);
        if fps == self.target_fps {
            return;
        }
        self.target_fps = fps;
        settings.limit_fps = fps;
        settings.save();
        if self.active {
            match self.backend {
                LimitBackend::BuiltIn => {
                    if let Some(s) = &self.shm {
                        s.set_target_fps(fps);
                    }
                }
                LimitBackend::Rtss => match rtss::apply(fps) {
                    Ok(()) => self.last_error.clear(),
                    Err(e) => self.last_error = format!("修改 RTSS 帧率失败：{}", e),
                },
            }
        }
    }

    pub fn set_backend(&mut self, backend: LimitBackend, settings: &mut Settings) {
        if backend == self.backend || self.busy {
            return;
        }
        let old_entry = if self.active {
            Some(WindowEntry {
                pid: self.active_pid,
                name: self.active_proc_name.clone(),
                title: self.active_title.clone(),
                exe_path: self.active_exe_path.clone(),
                ..Default::default()
            })
        } else {
            None
        };
        // 先按旧后端停掉运行时状态（例如 RTSS → 内置时要把 RTSS 全局上限恢复），再切换后端。
        if old_entry.is_some() {
            self.stop_runtime();
        }
        self.backend = backend;
        settings.limit_backend = backend as i32;
        settings.save();
        self.last_error.clear();
        self.notice.clear();
        if let Some(entry) = old_entry {
            self.begin_start(entry, false, settings);
        } else if backend == LimitBackend::Rtss {
            if rtss::installed() {
                self.notify("正在请求管理员权限启动 RTSS（用于 Vulkan / OpenGL 游戏）…", false);
                rtss::prewarm_async(true);
            } else {
                self.notify("未检测到 RTSS：请先安装 RTSS，或切回内置引擎。", true);
            }
        }
    }

    pub fn set_remember(&mut self, remember: bool, settings: &mut Settings) {
        settings.limit_remember = remember;
        if !remember {
            settings.limit_enabled = false;
        }
        settings.save();
    }

    pub fn remember_enabled(settings: &Settings) -> bool {
        settings.limit_remember
    }

    pub fn has_remembered_target(settings: &Settings) -> bool {
        settings.limit_remember && settings.limit_enabled && !settings.limit_exe_path.is_empty()
    }

    pub fn remember_exe_name(settings: &Settings) -> String {
        native::file_name_of(&settings.limit_exe_path)
    }

    pub fn anti_cheat_hit(&mut self, e: &WindowEntry) -> Option<String> {
        let key = if !e.exe_path.is_empty() {
            e.exe_path.clone()
        } else {
            e.name.clone()
        };
        if let Some(v) = self.anti_cheat_cache.get(&key) {
            return v.clone();
        }
        let hit = fridge::detect_anti_cheat(e.pid);
        self.anti_cheat_cache.insert(key, hit.clone());
        hit
    }

    /// 页面上的大按钮：开启 / 关闭 / 改锁到当前目标。
    pub fn toggle_for(
        &mut self,
        target: Option<&WindowEntry>,
        frozen: Option<&FrozenRecord>,
        settings: &mut Settings,
    ) {
        if self.busy {
            return;
        }
        if self.active {
            if let Some(t) = target {
                if t.pid != self.active_pid {
                    if frozen.map(|f| f.pid == t.pid).unwrap_or(false) {
                        self.notify("当前目标正在冰箱中冻结，请先解冻再开启锁帧。", true);
                        return;
                    }
                    let entry = t.clone();
                    self.stop_runtime();
                    self.begin_start(entry, false, settings);
                } else {
                    self.stop_by_user(settings);
                }
            } else {
                self.stop_by_user(settings);
            }
            return;
        }
        let Some(t) = target else {
            self.notify("没有可锁帧的目标：请先启动游戏，再选定一个窗口。", true);
            return;
        };
        if frozen.map(|f| f.pid == t.pid).unwrap_or(false) {
            self.notify("当前目标正在冰箱中冻结，请先解冻再开启锁帧。", true);
            return;
        }
        let entry = t.clone();
        self.begin_start(entry, false, settings);
    }

    pub fn toggle_by_hotkey(
        &mut self,
        target: Option<&WindowEntry>,
        frozen: Option<&FrozenRecord>,
        settings: &mut Settings,
    ) {
        if self.busy {
            return;
        }
        if self.active {
            self.stop_by_user(settings);
            self.notify("已关闭锁帧", false);
            return;
        }
        let Some(t) = target else {
            self.notify("没有可锁帧的目标游戏", true);
            return;
        };
        let entry = t.clone();
        self.toggle_for(Some(&entry), frozen, settings);
    }

    fn stop_by_user(&mut self, settings: &mut Settings) {
        let title = self.active_title.clone();
        self.stop_runtime();
        settings.limit_enabled = false;
        settings.save();
        self.last_error.clear();
        self.notice.clear();
        if title.is_empty() {
            self.notify("已关闭锁帧", false);
        } else {
            self.notify(format!("已关闭「{}」的锁帧", title), false);
        }
    }

    /// 冰箱页「结束任务」关闭了正在锁帧的游戏：先恢复锁帧运行时，避免内置引擎报“不再响应”。
    pub fn stop_for_closed_pid(&mut self, pid: u32) {
        if !self.active || self.active_pid != pid {
            return;
        }
        let title = self.active_title.clone();
        self.stop_runtime();
        if !title.is_empty() {
            self.notify(format!("「{}」已关闭，锁帧已停止", title), false);
        }
    }

    // ------------------------------------------------------------ 启动流程

    fn begin_start(&mut self, target: WindowEntry, auto: bool, settings: &mut Settings) {
        if self.busy {
            return;
        }
        self.last_error.clear();
        self.notice.clear();
        self.busy = true;
        self.busy_text = if auto {
            "正在恢复锁帧…".into()
        } else {
            "正在启动锁帧…".into()
        };
        self.last_attempt_pid = target.pid;
        self.inject_rx = None;
        self.rtss_rx = None;
        // RTSS 启动包含 UAC 等待 + 拉起 RTSS，给更宽裕的兜底超时（真正的错误会由工作线程立即返回）
        let wait_ms = if self.backend == LimitBackend::Rtss { 120_000 } else { 9000 };
        self.start_deadline = Instant::now() + Duration::from_millis(wait_ms);
        self.pending = Some(target.clone());

        match self.backend {
            LimitBackend::BuiltIn => {
                if let Some(anti) = self.anti_cheat_hit(&target) {
                    self.fail_start(&format!(
                        "检测到反作弊特征（{}），为避免封号拒绝注入内置引擎。可以换用 RTSS 引擎，或在游戏内设置帧率上限。",
                        anti
                    ));
                    return;
                }
                if self.shm.is_none() {
                    self.shm = Shm::open_or_create();
                }
                let Some(shm) = self.shm.as_ref() else {
                    self.fail_start("无法创建共享内存（Local\\GameToolboxLimiter），内置引擎启动失败。");
                    return;
                };
                let pid = target.pid;
                // 该进程里已经有上一轮装好的钩子 → 直接复用
                if shm.dll_ready() == 1
                    && shm.hook_pid() == pid as i32
                    && shm.dll_error() == 0
                    && shm.hooked_api() != 0
                {
                    shm.write_session(pid, self.target_fps);
                    self.activate(&target, LimitBackend::BuiltIn, "", settings);
                    return;
                }
                // 以前锁过这个进程、后来切去锁别的游戏：DLL 已驻留，直接复用仍生效的钩子
                if inject::is_limiter_module_loaded(pid) {
                    shm.write_session(pid, self.target_fps);
                    shm.mark_loaded(pid);
                    self.activate(&target, LimitBackend::BuiltIn, "", settings);
                    return;
                }
                let (Some(dll64), Some(dll86)) = (inject::ensure_dll(false), inject::ensure_dll(true))
                else {
                    self.fail_start("无法释放锁帧引擎文件（%LOCALAPPDATA%\\GameToolbox\\bin 写入失败）。");
                    return;
                };
                if let Some(shm) = self.shm.as_ref() {
                    shm.reset_hook_state();
                    shm.write_session(pid, self.target_fps);
                }
                self.start_phase = 1;
                let (tx, rx) = mpsc::channel();
                self.inject_rx = Some(rx);
                thread::spawn(move || {
                    let res = inject::inject_dll(pid, &dll64, &dll86);
                    let _ = tx.send(res);
                });
            }
            LimitBackend::Rtss => {
                self.start_phase = 3;
                let (tx, rx) = mpsc::channel();
                self.rtss_rx = Some(rx);
                let fps = self.target_fps;
                let pid = target.pid;
                thread::spawn(move || {
                    let res = rtss_worker(pid, fps);
                    let _ = tx.send(res);
                });
            }
        }
    }

    fn activate(
        &mut self,
        entry: &WindowEntry,
        backend: LimitBackend,
        notice: &str,
        settings: &mut Settings,
    ) {
        self.busy = false;
        self.busy_text.clear();
        self.active = true;
        self.active_pid = entry.pid;
        self.active_title = entry.display_title();
        self.active_proc_name = entry.name.clone();
        self.active_exe_path = entry.exe_path.clone();
        self.measured_fps = 0.0;
        self.last_error.clear();
        self.notice = notice.to_string();
        self.pending = None;
        self.start_phase = 0;
        self.inject_rx = None;
        self.rtss_rx = None;
        self.rtss_ticks = 0;
        self.auto_blocked_pid = 0;
        self.last_frame_count = if backend == LimitBackend::BuiltIn {
            self.shm.as_ref().map(|s| s.frame_count()).unwrap_or(-1)
        } else {
            -1
        };
        self.last_sample = Instant::now();

        settings.limit_fps = self.target_fps;
        settings.limit_exe_path = entry.exe_path.clone();
        settings.limit_process_name = entry.name.clone();
        settings.limit_enabled = settings.limit_remember;
        settings.save();

        let suffix = if backend == LimitBackend::Rtss { "（RTSS）" } else { "" };
        self.notify(
            format!("已锁定「{}」到 {} FPS{}", self.active_title, self.target_fps, suffix),
            false,
        );
        if !self.notice.is_empty() {
            let n = self.notice.clone();
            self.notify(n, true);
        }
    }

    fn fail_start(&mut self, message: &str) {
        if self.backend == LimitBackend::BuiltIn {
            if let Some(s) = &self.shm {
                s.set_target_fps(0);
            }
        }
        if self.pending_auto {
            self.auto_blocked_pid = self.last_attempt_pid;
        }
        self.busy = false;
        self.busy_text.clear();
        self.pending = None;
        self.start_phase = 0;
        self.inject_rx = None;
        self.rtss_rx = None;
        self.last_error = message.to_string();
        self.notify(message, true);
    }

    fn stop_runtime(&mut self) {
        match self.backend {
            LimitBackend::BuiltIn => {
                if let Some(s) = &self.shm {
                    s.set_target_fps(0);
                }
            }
            LimitBackend::Rtss => {
                let _ = rtss::apply(0);
            }
        }
        self.active = false;
        self.active_pid = 0;
        self.active_title.clear();
        self.active_proc_name.clear();
        self.active_exe_path.clear();
        self.measured_fps = 0.0;
        self.notice.clear();
        self.last_frame_count = -1;
        self.start_phase = 0;
    }

    // ------------------------------------------------------------ 定时驱动

    pub fn tick(
        &mut self,
        entries: &[WindowEntry],
        frozen: Option<&FrozenRecord>,
        settings: &mut Settings,
    ) -> bool {
        let mut changed = false;
        let rtss_notes = rtss::take_notices();
        if !rtss_notes.is_empty() {
            self.toasts.extend(rtss_notes);
            changed = true;
        }
        if self.busy {
            changed |= self.tick_busy(settings);
        }
        if self.active {
            changed |= self.tick_active();
        }
        if !self.active && !self.busy && Self::has_remembered_target(settings) {
            changed |= self.try_auto_start(entries, frozen, settings);
        }
        changed
    }

    fn tick_busy(&mut self, settings: &mut Settings) -> bool {
        if self.pending.is_none() {
            self.busy = false;
            self.busy_text.clear();
            return true;
        }
        let expired = Instant::now() > self.start_deadline;

        if self.start_phase == 1 {
            if let Some(s) = &self.shm {
                s.touch_heartbeat();
            }
            if let Some(rx) = &self.inject_rx {
                match rx.try_recv() {
                    Ok(Ok(())) => {
                        self.inject_rx = None;
                    }
                    Ok(Err(err)) => {
                        self.inject_rx = None;
                        self.fail_start(&format!("注入失败：{}", err));
                        return true;
                    }
                    Err(mpsc::TryRecvError::Empty) => return false,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.inject_rx = None;
                        self.fail_start("注入失败。");
                        return true;
                    }
                }
            }
            if self.inject_rx.is_some() {
                return false;
            }
            let (dll_error, ready, hook_pid, hooked_api) = match &self.shm {
                Some(s) => (s.dll_error(), s.dll_ready(), s.hook_pid(), s.hooked_api()),
                None => (0, 0, 0, 0),
            };
            if dll_error != 0 {
                self.fail_start(&map_dll_error(dll_error));
                return true;
            }
            let pending_pid = self.pending.as_ref().map(|p| p.pid).unwrap_or(0);
            if ready == 1 && hook_pid == pending_pid as i32 && hooked_api != 0 {
                let entry = self.pending.clone().unwrap();
                self.activate(&entry, LimitBackend::BuiltIn, "", settings);
                return true;
            }
            if expired {
                let suffix = if self.backend == LimitBackend::BuiltIn {
                    "如果游戏使用 Vulkan/OpenGL（内置引擎不支持），请改用 RTSS 引擎。"
                } else {
                    ""
                };
                self.fail_start(&format!(
                    "内置引擎未能在游戏内完成初始化（超时）。{}",
                    suffix
                ));
                return true;
            }
            return false;
        }

        if self.start_phase == 3 {
            if let Some(rx) = &self.rtss_rx {
                match rx.try_recv() {
                    Ok(res) => {
                        self.rtss_rx = None;
                        if !res.ok {
                            self.fail_start(&format!("RTSS 启动失败：{}", res.error));
                            return true;
                        }
                        let entry = self.pending.clone().unwrap();
                        self.activate(&entry, LimitBackend::Rtss, &res.notice, settings);
                        return true;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.rtss_rx = None;
                        self.fail_start("RTSS 启动失败。");
                        return true;
                    }
                }
            }
            if expired {
                self.fail_start("RTSS 启动超时。");
                return true;
            }
            return false;
        }

        self.busy = false;
        true
    }

    fn tick_active(&mut self) -> bool {
        if self.active_pid == 0
            || !native::is_process_alive(self.active_pid, &self.active_proc_name)
        {
            self.on_game_gone();
            return true;
        }

        if self.backend == LimitBackend::BuiltIn {
            let Some(shm) = self.shm.as_ref() else {
                self.stop_with_error("锁帧共享内存已失效，锁帧已停止。");
                return true;
            };
            shm.touch_heartbeat();
            if shm.dll_error() != 0 && shm.hook_pid() == self.active_pid as i32 {
                let msg = map_dll_error(shm.dll_error());
                self.stop_with_error(&msg);
                return true;
            }
            if shm.hook_pid() != self.active_pid as i32 || shm.dll_ready() != 1 {
                self.stop_with_error("锁帧引擎不再响应（游戏可能重启了进程），已停止锁帧。");
                return true;
            }
            let now = Instant::now();
            let dt = now.duration_since(self.last_sample).as_secs_f64();
            let fc = shm.frame_count();
            if dt >= 0.15 {
                let mut inst = if fc >= self.last_frame_count {
                    (fc - self.last_frame_count) as f64 / dt
                } else {
                    0.0
                };
                if inst < 0.0 {
                    inst = 0.0;
                }
                if inst > 600.0 {
                    inst = 600.0;
                }
                let old = self.measured_fps;
                if dt > 1.6 && fc == self.last_frame_count {
                    self.measured_fps = (self.measured_fps * 0.4).max(0.0);
                } else if self.measured_fps <= 0.01 {
                    self.measured_fps = inst;
                } else {
                    self.measured_fps = self.measured_fps * 0.5 + inst * 0.5;
                }
                self.last_frame_count = fc;
                self.last_sample = now;
                return (self.measured_fps - old).abs() > 0.05;
            }
            return false;
        }

        // ---- RTSS ----
        self.rtss_ticks = self.rtss_ticks.wrapping_add(1);
        if self.rtss_ticks % 8 == 0 {
            if let Err(e) = rtss::check_active() {
                self.stop_with_error(&e);
                return true;
            }
        }
        false
    }

    fn on_game_gone(&mut self) {
        let title = self.active_title.clone();
        match self.backend {
            LimitBackend::BuiltIn => {
                if let Some(s) = &self.shm {
                    s.set_target_fps(0);
                }
            }
            LimitBackend::Rtss => {
                let _ = rtss::apply(0);
            }
        }
        self.active = false;
        self.active_pid = 0;
        self.active_title.clear();
        self.active_proc_name.clear();
        self.active_exe_path.clear();
        self.measured_fps = 0.0;
        self.notice.clear();
        self.last_frame_count = -1;
        self.start_phase = 0;
        // 保留 LimitEnabled：同一游戏重新启动时会自动恢复锁帧
        self.notify(format!("「{}」已退出，锁帧已停止", title), false);
    }

    fn stop_with_error(&mut self, message: &str) {
        self.stop_runtime();
        self.last_error = message.to_string();
        self.notify(message, true);
    }

    fn try_auto_start(
        &mut self,
        entries: &[WindowEntry],
        frozen: Option<&FrozenRecord>,
        settings: &mut Settings,
    ) -> bool {
        let exe = settings.limit_exe_path.clone();
        if exe.is_empty() {
            return false;
        }
        let entry = entries
            .iter()
            .find(|e| e.exe_path.eq_ignore_ascii_case(&exe))
            .cloned();
        let Some(entry) = entry else {
            self.auto_blocked_pid = 0;
            return false;
        };
        if entry.pid == self.auto_blocked_pid {
            return false;
        }
        if frozen.map(|f| f.pid == entry.pid).unwrap_or(false) {
            return false;
        }
        self.begin_start(entry, true, settings);
        true
    }

    // ------------------------------------------------------------ 退出

    /// 退出工具箱时调用：停止运行时锁帧（保留「记住的锁帧设置」，下次打开自动恢复）。
    pub fn shutdown(&mut self) {
        if self.active {
            match self.backend {
                LimitBackend::BuiltIn => {
                    if let Some(s) = &self.shm {
                        s.set_target_fps(0);
                    }
                }
                LimitBackend::Rtss => {
                    let _ = rtss::apply(0);
                }
            }
            self.active = false;
        }
        self.shm = None;
    }
}

pub fn clamp_fps(fps: i32) -> i32 {
    fps.clamp(MIN_FPS, MAX_FPS)
}

fn rtss_worker(pid: u32, fps: i32) -> RtssStartResult {
    let game_start = native::process_start_ticks(pid);
    match rtss::apply_start(fps) {
        Err(e) => RtssStartResult {
            ok: false,
            error: e,
            notice: String::new(),
        },
        Ok(()) => {
            let mut notice = String::new();
            if let (Some(gs), Some(rtss_pid)) = (game_start, rtss::running()) {
                if let Some(rs) = native::process_start_ticks(rtss_pid) {
                    if rs > gs + 10_000_000 {
                        notice = "RTSS 是在游戏启动之后才运行的，通常挂接不到已在运行的游戏；重启游戏后锁帧才会真正生效。".into();
                    }
                }
            }
            RtssStartResult {
                ok: true,
                error: String::new(),
                notice,
            }
        }
    }
}

fn map_dll_error(code: i32) -> String {
    match code {
        1 => "锁帧引擎无法访问共享内存，启动失败。".into(),
        2 => "在游戏内创建临时交换链失败。".into(),
        3 => "修改交换链虚表失败。".into(),
        4 => "未找到可挂钩的 Present 地址：游戏可能使用 Vulkan/OpenGL，请把引擎切换为 RTSS。".into(),
        _ => format!("锁帧引擎初始化失败（错误码 {}）。", code),
    }
}