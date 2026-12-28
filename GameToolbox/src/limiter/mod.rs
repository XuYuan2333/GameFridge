//! 帧率锁定服务：管理「当前锁定的游戏 / 目标帧率」，只使用内置 Present 钩子引擎。
//! 全部状态在 UI 线程读写，tick() 由界面定时（250ms）驱动。
pub mod inject;
pub mod shm;

use crate::fridge;
use crate::native::{self, WindowEntry};
use crate::store::{self, FrozenRecord, Settings, MAX_FPS, MIN_FPS};
use serde::{Deserialize, Serialize};
use shm::Shm;
use std::collections::HashMap;
use std::fs;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// 单个 exe 的上次锁帧设置（按 exe 完整路径记忆，支持多游戏）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct FpsProfile {
    exe_path: String,
    fps: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct FpsStore {
    profiles: Vec<FpsProfile>,
}

impl FpsStore {
    /// 读取 fps.json；首次从旧版「单游戏记住」设置迁移一条记录。
    fn load_or_migrate(settings: &Settings) -> Self {
        let existing = store::find_data_file("fps.json");
        let had_file = existing.exists();
        let mut s = fs::read_to_string(&existing)
            .ok()
            .and_then(|t| serde_json::from_str::<FpsStore>(&t).ok())
            .unwrap_or_default();
        if !had_file
            && settings.limit_enabled
            && !settings.limit_exe_path.trim().is_empty()
            && settings.limit_fps >= MIN_FPS
            && settings.limit_fps <= MAX_FPS
        {
            s.upsert(&settings.limit_exe_path, settings.limit_fps);
            s.save();
        }
        let before = s.profiles.len();
        s.profiles
            .retain(|p| !p.exe_path.trim().is_empty() && p.fps >= MIN_FPS && p.fps <= MAX_FPS);
        if s.profiles.len() != before {
            s.save();
        }
        s
    }

    fn save(&self) {
        let dir = store::data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string(self) {
            let _ = fs::write(dir.join("fps.json"), json);
        }
    }

    fn norm_key(s: &str) -> String {
        s.trim().replace('/', "\\").to_lowercase()
    }

    fn get(&self, exe_path: &str) -> Option<i32> {
        let key = Self::norm_key(exe_path);
        if key.is_empty() {
            return None;
        }
        self.profiles
            .iter()
            .find(|p| Self::norm_key(&p.exe_path) == key)
            .map(|p| clamp_fps(p.fps))
    }

    fn upsert(&mut self, exe_path: &str, fps: i32) -> bool {
        let key = Self::norm_key(exe_path);
        if key.is_empty() {
            return false;
        }
        let fps = clamp_fps(fps);
        if let Some(old) = self
            .profiles
            .iter_mut()
            .find(|p| Self::norm_key(&p.exe_path) == key)
        {
            if old.fps == fps {
                return false;
            }
            old.fps = fps;
            return true;
        }
        self.profiles.push(FpsProfile {
            exe_path: exe_path.trim().replace('/', "\\"),
            fps,
        });
        true
    }

    fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }
}

pub struct FrameLimiter {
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

    profiles: FpsStore,
    last_target_exe: String,
    refresh_hz: u32,

    shm: Option<Shm>,
    toasts: Vec<(String, bool)>,
    anti_cheat_cache: HashMap<String, Option<String>>,

    pending: Option<WindowEntry>,
    pending_auto: bool,
    last_attempt_pid: u32,
    start_phase: i32, // 0 空闲 / 1 内置注入等待
    start_deadline: Instant,
    inject_rx: Option<Receiver<Result<(), String>>>,

    last_frame_count: i64,
    last_sample: Instant,
    auto_blocked_pid: u32,
    clock_start: Instant,
}

impl FrameLimiter {
    pub fn new(settings: &Settings, refresh_hz: u32) -> Self {
        let profiles = FpsStore::load_or_migrate(settings);
        let limiter = Self {
            target_fps: store::clamp_fps_to_refresh(
                clamp_fps(settings.limit_fps),
                refresh_hz,
            ),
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
            profiles,
            last_target_exe: String::new(),
            refresh_hz: refresh_hz.clamp(MIN_FPS as u32, MAX_FPS as u32),
            shm: None,
            toasts: Vec::new(),
            anti_cheat_cache: HashMap::new(),
            pending: None,
            pending_auto: false,
            last_attempt_pid: 0,
            start_phase: 0,
            start_deadline: Instant::now(),
            inject_rx: None,
            last_frame_count: -1,
            last_sample: Instant::now(),
            auto_blocked_pid: 0,
            clock_start: Instant::now(),
        };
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
            if let Some(s) = &self.shm {
                s.set_target_fps(fps);
            }
            // 当前正在锁帧的游戏：同步更新它记住的帧率
            let active_path = self.active_exe_path.clone();
            if self.profiles.upsert(&active_path, fps) {
                self.profiles.save();
            }
        }
    }

    /// 当前显示器刷新率（用于把记住的帧率夹到本机屏幕可用的上限内）。
    pub fn set_refresh_hz(&mut self, refresh_hz: u32) {
        self.refresh_hz = refresh_hz.clamp(MIN_FPS as u32, MAX_FPS as u32);
    }

    fn clamp_to_refresh(&self, fps: i32) -> i32 {
        store::clamp_fps_to_refresh(clamp_fps(fps), self.refresh_hz)
    }

    /// 该 exe 记住的上次锁帧帧率（用于锁帧页「上次 N FPS」展示；按当前屏幕刷新率取有效值）。
    pub fn profile_fps_for(&self, exe_path: &str) -> Option<i32> {
        self.profiles.get(exe_path).map(|fps| self.clamp_to_refresh(fps))
    }

    /// 记录当前目标的帧率（用户调整目标帧率但尚未开启锁帧时调用）。
    pub fn remember_target_fps(&mut self, target: Option<&WindowEntry>) {
        let Some(t) = target else { return };
        if self.profiles.upsert(&t.exe_path, self.target_fps) {
            self.profiles.save();
        }
    }

    /// 目标切换到另一个 exe 时：若该游戏记住过帧率，自动把目标帧率切到上次的值。
    /// 返回 true 表示帧率发生变化（需要重绘）。
    pub fn sync_target_profile(
        &mut self,
        target: Option<&WindowEntry>,
        settings: &mut Settings,
    ) -> bool {
        let exe = target
            .map(|t| t.exe_path.trim().to_string())
            .unwrap_or_default();
        let key = FpsStore::norm_key(&exe);
        if key == self.last_target_exe {
            return false;
        }
        self.last_target_exe = key;
        if self.active || exe.is_empty() {
            return false;
        }
        if let Some(fps) = self.profiles.get(&exe) {
            let fps = self.clamp_to_refresh(fps);
            if fps != self.target_fps {
                self.target_fps = fps;
                settings.limit_fps = fps;
                settings.save();
                return true;
            }
        }
        false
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
                    if let Some(fps) = self.profiles.get(&entry.exe_path) {
                        self.target_fps = self.clamp_to_refresh(fps);
                        settings.limit_fps = self.target_fps;
                        settings.save();
                    }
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
        // 用户主动关闭当前游戏的锁帧：本次运行实例不再自动重新套用（其他记住的游戏不受影响）
        self.auto_blocked_pid = self.active_pid;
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
        let was_active = self.active && self.active_pid == pid;
        let was_busy = self.busy && self.pending.as_ref().map(|p| p.pid) == Some(pid);
        if !was_active && !was_busy {
            return;
        }
        // 被结束任务 / 已关闭的进程：本次运行实例不再自动恢复锁帧
        self.auto_blocked_pid = pid;
        let title = if was_active {
            self.active_title.clone()
        } else {
            self.pending
                .as_ref()
                .map(|p| p.display_title())
                .unwrap_or_default()
        };
        if was_active {
            self.stop_runtime();
        }
        if was_busy {
            if let Some(s) = &self.shm {
                s.set_target_fps(0);
            }
            self.busy = false;
            self.busy_text.clear();
            self.pending = None;
            self.start_phase = 0;
            self.inject_rx = None;
        }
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
        self.start_deadline = Instant::now() + Duration::from_millis(9000);
        self.pending = Some(target.clone());

        if let Some(anti) = self.anti_cheat_hit(&target) {
            self.fail_start(&format!(
                "检测到反作弊特征（{}），为避免封号拒绝注入内置引擎。请在游戏内设置帧率上限。",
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
            self.activate(&target, settings);
            return;
        }
        // 以前锁过这个进程、后来切去锁别的游戏：DLL 已驻留，直接复用仍生效的钩子
        if inject::is_limiter_module_loaded(pid) {
            shm.write_session(pid, self.target_fps);
            shm.mark_loaded(pid);
            self.activate(&target, settings);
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

    fn activate(&mut self, entry: &WindowEntry, settings: &mut Settings) {
        self.busy = false;
        self.busy_text.clear();
        self.active = true;
        self.active_pid = entry.pid;
        self.active_title = entry.display_title();
        self.active_proc_name = entry.name.clone();
        self.active_exe_path = entry.exe_path.clone();
        self.measured_fps = 0.0;
        self.last_error.clear();
        self.notice.clear();
        self.pending = None;
        self.start_phase = 0;
        self.inject_rx = None;
        self.auto_blocked_pid = 0;
        self.last_frame_count = self.shm.as_ref().map(|s| s.frame_count()).unwrap_or(-1);
        self.last_sample = Instant::now();

        // 按 exe 记住该游戏的上次锁帧帧率（多游戏分别记忆）
        if self.profiles.upsert(&entry.exe_path, self.target_fps) {
            self.profiles.save();
        }
        settings.limit_fps = self.target_fps;
        settings.limit_exe_path = entry.exe_path.clone();
        settings.limit_process_name = entry.name.clone();
        settings.limit_enabled = settings.limit_remember;
        settings.save();

        self.notify(
            format!("已锁定「{}」到 {} FPS", self.active_title, self.target_fps),
            false,
        );
    }

    fn fail_start(&mut self, message: &str) {
        if let Some(s) = &self.shm {
            s.set_target_fps(0);
        }
        self.auto_blocked_pid = self.last_attempt_pid;
        self.busy = false;
        self.busy_text.clear();
        self.pending = None;
        self.start_phase = 0;
        self.inject_rx = None;
        self.last_error = message.to_string();
        self.notify(message, true);
    }

    fn stop_runtime(&mut self) {
        if let Some(s) = &self.shm {
            s.set_target_fps(0);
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
        target_pid: u32,
        settings: &mut Settings,
    ) -> bool {
        let mut changed = false;
        if self.busy {
            changed |= self.tick_busy(settings);
        }
        if self.active {
            changed |= self.tick_active();
        }
        if !self.active
            && !self.busy
            && settings.limit_remember
            && !self.profiles.is_empty()
        {
            changed |= self.try_auto_start(entries, frozen, target_pid, settings);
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
                self.activate(&entry, settings);
                return true;
            }
            if expired {
                self.fail_start("内置引擎未能在游戏内完成初始化（超时）。如果游戏使用 Vulkan/OpenGL（内置引擎不支持），请在游戏内设置帧率上限。");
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
        false
    }

    fn on_game_gone(&mut self) {
        let title = self.active_title.clone();
        // 已退出的进程本次实例不再自动恢复，避免同一 tick 里拿旧监控快照再次开始启动/注入
        if self.active_pid != 0 {
            self.auto_blocked_pid = self.active_pid;
        }
        if let Some(s) = &self.shm {
            s.set_target_fps(0);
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
        target_pid: u32,
        settings: &mut Settings,
    ) -> bool {
        if self.profiles.is_empty() {
            return false;
        }
        // 只在「当前目标」是记住过的游戏时自动恢复；目标不在列表时退回前台窗口。
        // 不随便挑后台的已记住程序，避免把别的游戏/启动器误锁帧。
        // 监控窗口列表可能比进程晚一拍更新：候选进程必须仍存活，避免对刚退出/已结束的 PID 注入。
        let mut candidate: Option<(WindowEntry, i32)> = None;
        if target_pid != 0 {
            if let Some(e) = entries.iter().find(|e| e.pid == target_pid) {
                if native::is_process_alive(e.pid, &e.name) {
                    if let Some(fps) = self.profiles.get(&e.exe_path) {
                        candidate = Some((e.clone(), fps));
                    }
                }
            }
        }
        if candidate.is_none() {
            for e in entries.iter().filter(|e| e.is_foreground) {
                if !native::is_process_alive(e.pid, &e.name) {
                    continue;
                }
                if let Some(fps) = self.profiles.get(&e.exe_path) {
                    candidate = Some((e.clone(), fps));
                    break;
                }
            }
        }
        let Some((entry, fps)) = candidate else {
            self.auto_blocked_pid = 0;
            return false;
        };
        if entry.pid == self.auto_blocked_pid {
            return false;
        }
        if frozen.map(|f| f.pid == entry.pid).unwrap_or(false) {
            return false;
        }
        let fps = self.clamp_to_refresh(fps);
        if self.target_fps != fps {
            self.target_fps = fps;
            settings.limit_fps = fps;
        }
        self.begin_start(entry, true, settings);
        true
    }

    // ------------------------------------------------------------ 退出

    /// 退出工具箱时调用：停止运行时锁帧（保留「记住的锁帧设置」，下次打开自动恢复）。
    pub fn shutdown(&mut self) {
        if self.active {
            if let Some(s) = &self.shm {
                s.set_target_fps(0);
            }
            self.active = false;
        }
        self.shm = None;
    }
}

pub fn clamp_fps(fps: i32) -> i32 {
    fps.clamp(MIN_FPS, MAX_FPS)
}

fn map_dll_error(code: i32) -> String {
    match code {
        1 => "锁帧引擎无法访问共享内存，启动失败。".into(),
        2 => "在游戏内创建临时交换链失败。".into(),
        3 => "修改交换链虚表失败。".into(),
        4 => "未找到可挂钩的 Present 地址：游戏可能使用 Vulkan / OpenGL，内置引擎不支持该图形接口。".into(),
        _ => format!("锁帧引擎初始化失败（错误码 {}）。", code),
    }
}