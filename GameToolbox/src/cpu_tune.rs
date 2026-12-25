//! 无驱动智能 CPU 调度：
//!   - 用进程亲和性把游戏限制在指定数量的物理核（同核 SMT 成对保留）；
//!   - 克隆当前 Windows 电源方案，仅修改克隆方案的 PROCFREQMAX（最高频率上限），不动原方案；
//!   - 自动优化采用「帧率守护的渐进降频/降核」：先测基线，再逐档降低最高频率，最后尝试减少物理核；
//!     每一档观察数秒，掉帧或帧时间恶化就立即回退并记住稳定档；
//!   - 每游戏方案持久化到 cpu.json；游戏退出 / 工具箱退出 / 下次启动自检都会切回原电源方案。
use crate::fridge;
use crate::limiter::inject;
use crate::limiter::shm::Shm;
use crate::limiter::{FrameLimiter, LimitBackend};
use crate::native::{self, WindowEntry};
use crate::store::{self, Settings};
use serde::{Deserialize, Serialize};
use std::fs;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// 自动调频可选的最高频率上限（MHz）；0 表示不限制（使用原电源方案）。
pub const FREQ_OPTIONS: [(u32, &str); 7] = [
    (0, "不限"),
    (4800, "4.8"),
    (4500, "4.5"),
    (4200, "4.2"),
    (3900, "3.9"),
    (3600, "3.6"),
    (3300, "3.3"),
];
/// 手动可选物理核心数（掌机 8 核为准；不足 8 核时自动裁剪）。
pub const CORE_OPTIONS: [u8; 3] = [8, 6, 4];

const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
const SETTING_PROCFREQMAX: &str = "75b0ae3f-bce0-45a7-8c89-c9611c25e100";

const WARMUP_STABLE_SECS: f32 = 5.0;
const BASELINE_SECS: f32 = 5.0;
const TRIAL_SETTLE_SECS: f32 = 1.5;
const TRIAL_EVAL_SECS: f32 = 5.0;
const FPS_TOLERANCE: f64 = 0.025;
const P99_TOLERANCE: f64 = 0.12;
const P99_ABS_SLACK_MS: f64 = 0.6;
const TUNING_TIMEOUT_SECS: u64 = 150;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct CpuProfile {
    pub exe_path: String,
    pub cores: u8,
    pub mhz: u32,
    pub manual: bool,
    pub tuned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct CpuStore {
    profiles: Vec<CpuProfile>,
    limit_scheme: String,
    original_scheme: String,
}

impl CpuStore {
    fn load() -> Self {
        let path = store::find_data_file("cpu.json");
        fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<CpuStore>(&t).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        let dir = store::data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string(self) {
            let _ = fs::write(dir.join("cpu.json"), json);
        }
    }
    fn find(&self, exe_path: &str) -> Option<&CpuProfile> {
        let key = norm_key(exe_path);
        self.profiles
            .iter()
            .find(|p| norm_key(&p.exe_path) == key)
    }
    fn upsert(&mut self, p: CpuProfile) {
        let key = norm_key(&p.exe_path);
        if let Some(old) = self.profiles.iter_mut().find(|x| norm_key(&x.exe_path) == key) {
            *old = p;
        } else {
            self.profiles.push(p);
        }
    }
    fn remove(&mut self, exe_path: &str) {
        let key = norm_key(exe_path);
        self.profiles.retain(|p| norm_key(&p.exe_path) != key);
    }
}

fn norm_key(s: &str) -> String {
    s.trim().replace('/', "\\").to_lowercase()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CpuMode {
    Idle,
    Off,
    WaitFrames,
    Tuning,
    Auto,
    Manual,
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    WaitTelemetry,
    Warmup,
    Baseline,
    TrialFreq(usize),
    TrialCore(usize),
    Stable,
    Unavailable,
}

pub struct CpuTune {
    store: CpuStore,
    physical: Vec<u64>,
    target_pid: u32,
    target_exe: String,
    suspended_pid: u32,
    orig_affinity: Option<usize>,
    session_mhz: u32,
    session_cores: u8,
    plan_active: bool,
    mode: CpuMode,
    phase: Phase,
    unavailable_reason: String,

    // ---- 调优状态 ----
    baseline_fps: f64,
    baseline_p99: f64,
    warmup_fps: f64,
    warmup_acc: f32,
    acc_time: f32,
    acc_fps: f64,
    acc_p99: f64,
    trial_settle: f32,
    trial_eval: f32,
    trial_fps: f64,
    trial_p99: f64,
    stable_freq_idx: usize,
    stable_cores: u8,
    core_choices: Vec<u8>,
    core_next: usize,
    freq_supported: bool,
    core_supported: bool,
    tune_started: Instant,
    paused_at: Option<Instant>,

    // ---- 帧率遥测 ----
    shm: Option<Shm>,
    tele_pid: u32,
    tele_ready: bool,
    tele_via_limiter: bool,
    inject_rx: Option<Receiver<Result<(), String>>>,
    inject_attempts: u32,
    inject_started: Instant,
    tele_wait_since: Instant,
    last_hb: Instant,
    last_fc: i64,
    last_sample_at: Instant,
    skip_sample: bool,
    ring_start: i32,
    last_fw: i32,

    toasts: Vec<(String, bool)>,
}

impl CpuTune {
    pub fn new() -> Self {
        let physical = native::physical_core_masks();
        let all_cores = Self::default_all_cores_static(&physical);
        let mut tune = Self {
            store: CpuStore::load(),
            physical,
            target_pid: 0,
            target_exe: String::new(),
            suspended_pid: 0,
            orig_affinity: None,
            session_mhz: 0,
            session_cores: all_cores,
            plan_active: false,
            mode: CpuMode::Idle,
            phase: Phase::Idle,
            unavailable_reason: String::new(),
            baseline_fps: 0.0,
            baseline_p99: 0.0,
            warmup_fps: 0.0,
            warmup_acc: 0.0,
            acc_time: 0.0,
            acc_fps: 0.0,
            acc_p99: 0.0,
            trial_settle: 0.0,
            trial_eval: 0.0,
            trial_fps: 0.0,
            trial_p99: 0.0,
            stable_freq_idx: 0,
            stable_cores: 0,
            core_choices: Vec::new(),
            core_next: 0,
            freq_supported: true,
            core_supported: true,
            tune_started: Instant::now(),
            paused_at: None,
            shm: None,
            tele_pid: 0,
            tele_ready: false,
            tele_via_limiter: false,
            inject_rx: None,
            inject_attempts: 0,
            inject_started: Instant::now(),
            tele_wait_since: Instant::now(),
            last_hb: Instant::now(),
            last_fc: 0,
            last_sample_at: Instant::now(),
            skip_sample: true,
            ring_start: 0,
            last_fw: 0,
            toasts: Vec::new(),
        };
        if tune.physical.len() > 64 {
            tune.physical.truncate(64);
        }
        let all = tune.all_cores();
        tune.session_cores = all;
        tune.stable_cores = all;
        // 启动自检：若上次异常退出时正使用克隆限频方案，立即切回原方案。
        if let Ok(active) = active_scheme() {
            if !tune.store.limit_scheme.is_empty() && active == tune.store.limit_scheme {
                let orig = tune.store.original_scheme.clone();
                if !orig.is_empty() && orig != active {
                    let _ = run_powercfg(&["/setactive", orig.as_str()]);
                    if let Ok(a2) = active_scheme() {
                        tune.store.original_scheme = a2;
                    }
                    tune.store.save();
                }
            }
        }
        tune
    }

    fn default_all_cores_static(physical: &[u64]) -> u8 {
        physical.len().clamp(1, 255) as u8
    }

    pub fn all_cores(&self) -> u8 {
        self.physical.len().clamp(1, 255) as u8
    }

    pub fn is_tuning(&self) -> bool {
        matches!(
            self.phase,
            Phase::WaitTelemetry | Phase::Warmup | Phase::Baseline | Phase::TrialFreq(_) | Phase::TrialCore(_)
        )
    }

    pub fn take_toasts(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.toasts)
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push((text.into(), error));
    }

    pub fn mode(&self) -> CpuMode {
        self.mode
    }

    /// UI 手动选择项当前对应的值（目标尚未进入会话时回退到已保存方案 / 默认值）。
    pub fn manual_values(&self, target: Option<&WindowEntry>) -> (u8, u32) {
        let all = self.all_cores();
        if let Some(t) = target {
            if t.pid == self.target_pid
                && matches!(self.mode, CpuMode::Auto | CpuMode::Manual | CpuMode::Tuning)
            {
                return (self.session_cores, self.session_mhz);
            }
            if let Some(p) = self.store.find(&t.exe_path) {
                return (p.cores.clamp(1, all.max(1)), p.mhz);
            }
        }
        (all, 0)
    }

    pub fn status_text(&self) -> String {
        match self.mode {
            CpuMode::Idle => "未检测到游戏".to_string(),
            CpuMode::Off => "已关闭".to_string(),
            CpuMode::Unavailable => {
                if self.unavailable_reason.is_empty() {
                    "不可用".to_string()
                } else {
                    self.unavailable_reason.clone()
                }
            }
            CpuMode::WaitFrames => "等待帧率".to_string(),
            CpuMode::Tuning => match self.phase {
                Phase::WaitTelemetry => "等待帧率".to_string(),
                Phase::Warmup | Phase::Baseline => "计算中".to_string(),
                Phase::TrialFreq(i) => {
                    let label = FREQ_OPTIONS.get(i).map(|x| x.1).unwrap_or("?");
                    format!("计算中 · {}", label)
                }
                Phase::TrialCore(i) => {
                    let c = self.core_choices.get(i).copied().unwrap_or(self.session_cores);
                    format!("计算中 · {} 核", c)
                }
                _ => "计算中".to_string(),
            },
            CpuMode::Auto => format!("已优化 · {}", summary_text(self.session_cores, self.session_mhz)),
            CpuMode::Manual => format!("手动 · {}", summary_text(self.session_cores, self.session_mhz)),
        }
    }

    /// 状态卡副标题：游戏名 + 当前摘要。
    pub fn is_default_config(&self) -> bool {
        self.session_cores >= self.all_cores() && self.session_mhz == 0
    }

    // ------------------------------------------------------------ 生命周期

    fn reset_sampling_clock(&mut self) {
        self.last_sample_at = Instant::now();
        self.last_fc = self.shm.as_ref().map(|s| s.frame_count()).unwrap_or(0);
        self.last_fw = self.shm.as_ref().map(|s| s.frame_write()).unwrap_or(0);
        self.ring_start = self.last_fw;
        self.skip_sample = true;
    }

    fn pause_sampling(&mut self) {
        if self.tele_ready && !self.tele_via_limiter {
            if let Some(s) = &self.shm {
                if self.last_hb.elapsed() >= Duration::from_millis(700) {
                    s.touch_heartbeat();
                    self.last_hb = Instant::now();
                }
            }
        }
        self.last_sample_at = Instant::now();
        self.last_fc = self.shm.as_ref().map(|s| s.frame_count()).unwrap_or(0);
        self.last_fw = self.shm.as_ref().map(|s| s.frame_write()).unwrap_or(0);
        self.skip_sample = true;
    }

    pub fn tick(
        &mut self,
        settings: &mut Settings,
        target: Option<&WindowEntry>,
        frozen_pid: u32,
        foreground_pid: u32,
        limiter: &FrameLimiter,
    ) {
        let Some(t) = target else {
            self.suspended_pid = 0;
            if self.target_pid != 0 {
                self.stop_session();
            } else if self.mode != CpuMode::Idle {
                self.mode = CpuMode::Idle;
                self.phase = Phase::Idle;
            }
            return;
        };

        // 游戏被冰箱冻结：先恢复 CPU 设置；解冻后重新接入。
        if frozen_pid != 0 && frozen_pid == t.pid {
            if self.target_pid != 0 {
                self.stop_session();
            }
            self.suspended_pid = t.pid;
            return;
        }
        let was_suspended = self.suspended_pid == t.pid;
        if was_suspended {
            self.suspended_pid = 0;
        }
        if t.pid != self.target_pid || (was_suspended && self.target_pid == 0) {
            if self.target_pid != 0 {
                self.stop_session();
            }
            self.attach(t, settings);
        }
        if self.target_pid == 0 {
            return;
        }

        // 工具箱面板打开 / 切到桌面：暂停调优计时，不改变已应用的设置。
        if foreground_pid != t.pid {
            if self.is_tuning() {
                if self.paused_at.is_none() {
                    self.paused_at = Some(Instant::now());
                }
                self.pause_sampling();
            }
            return;
        }
        // 回到游戏：暂停期间不计入调优超时
        if let Some(p) = self.paused_at.take() {
            self.tune_started += p.elapsed();
        }

        if !self.is_tuning() {
            return;
        }

        // 调优超时保护：长时间停在菜单/加载时回滚到当前已确认的稳定档并结束本次调优。
        if self.tune_started.elapsed() > Duration::from_secs(TUNING_TIMEOUT_SECS) {
            self.abort_tuning_keep_stable();
            return;
        }

        if !self.ensure_telemetry(t, limiter) {
            return;
        }
        if self.phase == Phase::WaitTelemetry {
            self.phase = Phase::Warmup;
            self.mode = CpuMode::Tuning;
            self.warmup_fps = 0.0;
            self.warmup_acc = 0.0;
            self.reset_sampling_clock();
            return;
        }

        self.consume_sample();
    }

    fn attach(&mut self, t: &WindowEntry, settings: &Settings) {
        self.target_pid = t.pid;
        self.target_exe = t.exe_path.clone();
        self.session_cores = self.all_cores();
        self.session_mhz = 0;
        self.orig_affinity = None;
        self.unavailable_reason.clear();

        let prof = self.store.find(&t.exe_path).cloned();
        match prof {
            Some(p) if p.manual => {
                let cores = p.cores.clamp(1, self.all_cores().max(1));
                let mhz = p.mhz;
                let mut errs = Vec::new();
                if cores < self.all_cores() {
                    if let Err(e) = self.apply_cores(cores) {
                        errs.push(e);
                    }
                }
                if mhz != 0 {
                    if let Err(e) = self.apply_frequency(mhz) {
                        errs.push(e);
                    }
                }
                self.session_cores = cores;
                self.session_mhz = mhz;
                self.phase = Phase::Stable;
                if errs.is_empty() {
                    self.mode = CpuMode::Manual;
                } else {
                    self.mode = CpuMode::Unavailable;
                    self.phase = Phase::Unavailable;
                    self.unavailable_reason = errs.join("；");
                }
            }
            Some(p) if settings.cpu_smart => {
                let cores = p.cores.clamp(1, self.all_cores().max(1));
                let mhz = p.mhz;
                let mut errs = Vec::new();
                if cores < self.all_cores() {
                    if let Err(e) = self.apply_cores(cores) {
                        errs.push(e);
                    }
                }
                if mhz != 0 {
                    if let Err(e) = self.apply_frequency(mhz) {
                        errs.push(e);
                    }
                }
                self.session_cores = cores;
                self.session_mhz = mhz;
                self.phase = Phase::Stable;
                if errs.is_empty() {
                    self.mode = CpuMode::Auto;
                } else {
                    self.mode = CpuMode::Unavailable;
                    self.phase = Phase::Unavailable;
                    self.unavailable_reason = errs.join("；");
                }
            }
            Some(_) => {
                // 自动生成的方案但用户关闭了智能 CPU：不应用
                self.mode = CpuMode::Off;
                self.phase = Phase::Idle;
            }
            None if settings.cpu_smart => {
                self.start_tuning(t);
            }
            None => {
                self.mode = CpuMode::Off;
                self.phase = Phase::Idle;
            }
        }
    }

    fn start_tuning(&mut self, t: &WindowEntry) {
        self.restore_defaults();
        self.session_cores = self.all_cores();
        self.session_mhz = 0;
        self.mode = CpuMode::Tuning;
        self.phase = Phase::WaitTelemetry;
        self.unavailable_reason.clear();
        self.baseline_fps = 0.0;
        self.baseline_p99 = 0.0;
        self.warmup_fps = 0.0;
        self.warmup_acc = 0.0;
        self.acc_time = 0.0;
        self.trial_settle = 0.0;
        self.trial_eval = 0.0;
        self.stable_freq_idx = 0;
        self.stable_cores = self.all_cores();
        self.freq_supported = true;
        self.core_supported = self.physical.len() >= 4;
        let all = self.all_cores();
        let mut choices = Vec::new();
        for c in [6u8, 4u8] {
            if c < all && c >= 4 {
                choices.push(c);
            }
        }
        self.core_choices = choices;
        self.core_next = 0;
        self.tune_started = Instant::now();
        self.paused_at = None;
        self.reset_telemetry();
        let _ = t;
    }

    fn reset_telemetry(&mut self) {
        self.tele_pid = 0;
        self.tele_ready = false;
        self.tele_via_limiter = false;
        self.inject_rx = None;
        self.inject_attempts = 0;
        self.tele_wait_since = Instant::now();
        self.last_sample_at = Instant::now();
        self.skip_sample = true;
        // 注意：不改写共享内存中的限帧参数；若之前复用了 limiter 的会话，由心跳自然接管。
    }

    fn stop_session(&mut self) {
        let pid = self.target_pid;
        self.paused_at = None;
        self.restore_defaults();
        self.stop_telemetry();
        self.target_pid = 0;
        self.target_exe.clear();
        self.orig_affinity = None;
        self.phase = Phase::Idle;
        self.mode = CpuMode::Idle;
        self.session_cores = self.all_cores();
        self.session_mhz = 0;
        self.unavailable_reason.clear();
        let _ = pid;
    }

    fn stop_telemetry(&mut self) {
        if self.tele_ready && !self.tele_via_limiter {
            if let Some(s) = &self.shm {
                // 把监控会话从当前 PID 上摘下，避免后续被误当作限帧会话
                if s.game_pid() == self.target_pid as i32 {
                    s.set_target_fps(0);
                }
            }
        }
        self.shm = None;
        self.inject_rx = None;
        self.tele_pid = 0;
        self.tele_ready = false;
        self.tele_via_limiter = false;
        self.skip_sample = true;
    }

    pub fn shutdown(&mut self) {
        self.stop_session();
        self.store.save();
    }

    fn restore_defaults(&mut self) {
        if self.plan_active {
            let _ = self.restore_original_plan();
        }
        if let Some(orig) = self.orig_affinity.take() {
            if self.target_pid != 0 {
                let _ = native::set_process_affinity(self.target_pid, orig);
            }
        }
        self.session_mhz = 0;
        self.session_cores = self.all_cores();
    }

    fn apply_cores(&mut self, cores: u8) -> Result<(), String> {
        if self.physical.is_empty() {
            return Err("无法获取物理核心信息".into());
        }
        let c = cores.clamp(1, self.physical.len() as u8) as usize;
        let mut mask: u64 = 0;
        for m in self.physical.iter().take(c) {
            mask |= *m;
        }
        if mask == 0 {
            return Err("无效的核心掩码".into());
        }
        if self.orig_affinity.is_none() {
            self.orig_affinity = native::get_process_affinity(self.target_pid);
        }
        native::set_process_affinity(self.target_pid, mask as usize)
    }

    fn apply_frequency(&mut self, mhz: u32) -> Result<(), String> {
        if mhz == 0 {
            return self.restore_original_plan();
        }
        self.ensure_plan()?;
        let scheme = self.store.limit_scheme.clone();
        if scheme.is_empty() {
            return Err("无法创建限频电源方案".into());
        }
        let mhz_s = mhz.to_string();
        run_powercfg(&[
            "/setacvalueindex",
            scheme.as_str(),
            SUB_PROCESSOR,
            SETTING_PROCFREQMAX,
            mhz_s.as_str(),
        ])?;
        run_powercfg(&[
            "/setdcvalueindex",
            scheme.as_str(),
            SUB_PROCESSOR,
            SETTING_PROCFREQMAX,
            mhz_s.as_str(),
        ])?;
        run_powercfg(&["/setactive", scheme.as_str()])?;
        self.plan_active = true;
        Ok(())
    }

    fn ensure_plan(&mut self) -> Result<(), String> {
        let active = active_scheme()?;
        if self.store.original_scheme.is_empty()
            || (!self.plan_active && active != self.store.limit_scheme)
        {
            self.store.original_scheme = active.clone();
        }
        if self.store.limit_scheme.is_empty() || !scheme_exists(&self.store.limit_scheme) {
            let orig = self.store.original_scheme.clone();
            let new_guid = duplicate_scheme(&orig)?;
            let _ = run_powercfg(&["/changename", new_guid.as_str(), "GameToolbox 限频"]);
            self.store.limit_scheme = new_guid;
        }
        self.store.save();
        Ok(())
    }

    fn restore_original_plan(&mut self) -> Result<(), String> {
        if self.store.original_scheme.is_empty() {
            self.plan_active = false;
            return Ok(());
        }
        // 只在当前活动方案就是我们克隆的方案（或正由我们切换中）时才切回，避免覆盖用户手动切换。
        let active = active_scheme().unwrap_or_default();
        if active == self.store.original_scheme && !self.plan_active {
            return Ok(());
        }
        if !self.store.limit_scheme.is_empty() && active == self.store.limit_scheme {
            run_powercfg(&["/setactive", self.store.original_scheme.as_str()])?;
        }
        self.plan_active = false;
        Ok(())
    }

    // ------------------------------------------------------------ 遥测

    fn fail_unavailable(&mut self, reason: String, toast: bool) {
        self.unavailable_reason = reason;
        self.mode = CpuMode::Unavailable;
        self.phase = Phase::Unavailable;
        self.stop_telemetry();
        if toast {
            let msg = self.unavailable_reason.clone();
            self.notify(format!("CPU 自动优化不可用：{}", msg), true);
        }
    }

    fn ensure_telemetry(&mut self, t: &WindowEntry, limiter: &FrameLimiter) -> bool {
        let pid = t.pid;
        // 1) 内置锁帧正在同一游戏上运行：直接复用它的共享内存帧计数，不重复注入。
        if limiter.active && limiter.active_pid == pid {
            if limiter.backend == LimitBackend::Rtss {
                self.fail_unavailable("RTSS 模式无帧率遥测".into(), true);
                return false;
            }
            if self.shm.is_none() {
                self.shm = Shm::open_or_create();
            }
            if self.shm.is_none() {
                self.fail_unavailable("无法打开帧率共享内存".into(), true);
                return false;
            }
            if !self.tele_via_limiter || self.tele_pid != pid || !self.tele_ready {
                self.tele_via_limiter = true;
                self.tele_pid = pid;
                self.tele_ready = true;
                self.reset_sampling_clock();
            }
            return true;
        }
        if limiter.busy {
            return false;
        }

        let now = Instant::now();
        // 2) 之前复用 limiter，现在 limiter 已停止：若同一游戏仍装着钩子则转为监控模式。
        if self.tele_via_limiter {
            self.tele_via_limiter = false;
            self.tele_ready = false;
            self.tele_pid = 0;
            self.skip_sample = true;
        }

        if self.shm.is_none() {
            self.shm = Shm::open_or_create();
        }
        let Some(shm) = self.shm.as_ref() else {
            self.fail_unavailable("无法打开帧率共享内存".into(), true);
            return false;
        };

        if self.tele_pid != pid {
            self.tele_pid = pid;
            self.tele_ready = false;
            self.inject_rx = None;
            self.inject_attempts = 0;
            self.tele_wait_since = now;
            self.last_sample_at = now;
            self.skip_sample = true;
            // 若进程里还没装过钩子才清理旧状态位；已装好的钩子（例如之前调优/锁帧留下的）
            // 直接复用即可，否则会把 dllReady 清掉导致无法重新标记就绪。
            if !inject::is_limiter_module_loaded(pid) {
                shm.reset_hook_state();
            }
            shm.write_session(pid, 0);
            self.last_hb = now;
        }

        // 3) 检查刚注入线程的结果
        if let Some(rx) = &self.inject_rx {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.inject_rx = None;
                }
                Ok(Err(e)) => {
                    self.inject_rx = None;
                    self.fail_unavailable(short_err(&e), true);
                    return false;
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.inject_rx = None;
                    self.fail_unavailable("帧率监控注入失败".into(), true);
                    return false;
                }
            }
        }

        let ready = shm.dll_ready() == 1 && shm.hook_pid() == pid as i32 && shm.dll_error() == 0;
        if ready {
            if !self.tele_ready {
                shm.write_session(pid, 0);
                self.tele_ready = true;
                self.tele_via_limiter = false;
                self.last_hb = now;
                self.reset_sampling_clock();
            } else if self.last_hb.elapsed() >= Duration::from_millis(700) {
                shm.touch_heartbeat();
                self.last_hb = now;
            }
            return true;
        }

        // 钩子已加载但还没就绪：等待几秒；若报错 / 超时，则判定不可用
        if shm.hook_pid() == pid as i32 && shm.dll_error() != 0 {
            self.fail_unavailable("帧率钩子初始化失败".into(), true);
            return false;
        }
        if inject::is_limiter_module_loaded(pid) {
            if self.inject_rx.is_none() && self.inject_started.elapsed() > Duration::from_secs(4)
                && self.inject_attempts > 0
            {
                self.fail_unavailable("帧率钩子未就绪".into(), true);
                return false;
            }
            if self.inject_attempts == 0 && self.tele_wait_since.elapsed() > Duration::from_secs(4) {
                // 模块被外部/旧会话加载但未就绪：无法重复加载初始化，判不可用
                self.fail_unavailable("帧率钩子未就绪".into(), true);
                return false;
            }
            return false;
        }

        // 4) 发起注入（非阻塞线程，避免卡 UI）
        if self.inject_attempts >= 2 {
            self.fail_unavailable("帧率监控注入失败".into(), true);
            return false;
        }
        if self.tele_wait_since.elapsed() < Duration::from_millis(350) {
            return false;
        }
        if let Some(ac) = fridge::detect_anti_cheat(pid) {
            self.fail_unavailable(format!("反作弊保护（{}）", ac), true);
            return false;
        }
        let Some(dll64) = inject::ensure_dll(false) else {
            self.fail_unavailable("无法释放帧率监控模块".into(), true);
            return false;
        };
        let Some(dll86) = inject::ensure_dll(true) else {
            self.fail_unavailable("无法释放帧率监控模块".into(), true);
            return false;
        };
        shm.reset_hook_state();
        shm.write_session(pid, 0);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = inject::inject_dll(pid, &dll64, &dll86);
            let _ = tx.send(res);
        });
        self.inject_rx = Some(rx);
        self.inject_attempts += 1;
        self.inject_started = now;
        self.tele_wait_since = now;
        false
    }

    fn consume_sample(&mut self) {
        let Some(shm) = self.shm.as_ref() else { return };
        let now = Instant::now();
        let dt = now.duration_since(self.last_sample_at).as_secs_f32();
        if dt < 0.15 {
            return;
        }
        let fc = shm.frame_count();
        let old_fc = self.last_fc;
        self.last_fc = fc;
        self.last_fw = shm.frame_write();
        self.last_sample_at = now;
        if self.skip_sample {
            self.skip_sample = false;
            return;
        }
        if fc < old_fc {
            self.skip_sample = true;
            return;
        }
        let df = fc - old_fc;
        if dt > 2.0 || df <= 0 {
            return;
        }
        let fps = df as f64 / dt as f64;
        if fps < 1.0 {
            return;
        }
        let p99 = match self.phase {
            Phase::Baseline | Phase::TrialFreq(_) | Phase::TrialCore(_) => {
                compute_p99_ms(shm.frame_times_since(self.ring_start), fps)
            }
            _ => compute_p99_ms(shm.recent_frame_times(), fps),
        };

        // ---- 状态机 ----
        match self.phase {
            Phase::Warmup => {
                if self.warmup_fps <= 0.0 {
                    self.warmup_fps = fps;
                    self.warmup_acc = 0.0;
                }
                let diff = (fps - self.warmup_fps).abs() / self.warmup_fps.max(1.0);
                if fps < 12.0 || diff > 0.20 {
                    self.warmup_fps = fps;
                    self.warmup_acc = 0.0;
                } else {
                    self.warmup_fps = self.warmup_fps * 0.75 + fps * 0.25;
                    self.warmup_acc += dt;
                }
                if self.warmup_acc >= WARMUP_STABLE_SECS {
                    self.phase = Phase::Baseline;
                    self.acc_time = 0.0;
                    self.acc_fps = 0.0;
                    self.acc_p99 = 0.0;
                    // 基线窗口从此刻开始的帧算起
                    self.ring_start = self.last_fw;
                }
            }
            Phase::Baseline => {
                let dt64 = dt as f64;
                self.acc_time += dt;
                self.acc_fps += fps * dt64;
                self.acc_p99 += p99 * dt64;
                if self.acc_time >= BASELINE_SECS {
                    self.baseline_fps = self.acc_fps / self.acc_time as f64;
                    self.baseline_p99 = self.acc_p99 / self.acc_time as f64;
                    if self.baseline_fps < 12.0 {
                        self.fail_unavailable("帧率数据不足".into(), true);
                        return;
                    }
                    self.begin_freq_trial(1);
                }
            }
            Phase::TrialFreq(idx) => self.consume_trial_sample(true, idx, fps, p99, dt),
            Phase::TrialCore(idx) => self.consume_trial_sample(false, idx, fps, p99, dt),
            _ => {}
        }
    }

    fn consume_trial_sample(&mut self, is_freq: bool, idx: usize, fps: f64, p99: f64, dt: f32) {
        if self.trial_settle > 0.0 {
            self.trial_settle -= dt;
            if self.trial_settle <= 0.0 {
                self.trial_settle = 0.0;
                self.trial_eval = 0.0;
                self.trial_fps = 0.0;
                self.trial_p99 = 0.0;
                // 稳定期结束：从下一帧开始只评估当前档位产生的帧
                self.ring_start = self.last_fw;
            }
            return;
        }
        self.trial_eval += dt;
        let dt64 = dt as f64;
        self.trial_fps += fps * dt64;
        self.trial_p99 += p99 * dt64;
        if self.trial_eval < TRIAL_EVAL_SECS {
            return;
        }
        let avg_fps = self.trial_fps / self.trial_eval as f64;
        let avg_p99 = self.trial_p99 / self.trial_eval as f64;
        let fps_ok = avg_fps >= self.baseline_fps * (1.0 - FPS_TOLERANCE);
        let p99_ok = avg_p99 <= self.baseline_p99 * (1.0 + P99_TOLERANCE) + P99_ABS_SLACK_MS;
        let passed = fps_ok && p99_ok && avg_fps >= 12.0;

        if passed {
            if is_freq {
                self.stable_freq_idx = idx;
                self.begin_freq_trial(idx + 1);
            } else {
                if let Some(&c) = self.core_choices.get(idx) {
                    self.stable_cores = c;
                }
                self.core_next = idx + 1;
                self.begin_core_phase();
            }
        } else if is_freq {
            // 回退到上一稳定频率
            let mhz = FREQ_OPTIONS.get(self.stable_freq_idx).map(|x| x.0).unwrap_or(0);
            match self.apply_frequency(mhz) {
                Ok(()) => self.session_mhz = mhz,
                Err(_) => self.session_mhz = 0,
            }
            self.begin_core_phase();
        } else {
            // 回退到上一稳定核心数并结束调优
            let cores = self.stable_cores;
            let _ = self.apply_cores(cores);
            self.session_cores = cores;
            self.finish_tuning();
        }
    }

    fn begin_freq_trial(&mut self, idx: usize) {
        if !self.freq_supported || idx >= FREQ_OPTIONS.len() {
            self.begin_core_phase();
            return;
        }
        let mhz = FREQ_OPTIONS[idx].0;
        match self.apply_frequency(mhz) {
            Ok(()) => {
                self.session_mhz = mhz;
                self.phase = Phase::TrialFreq(idx);
                self.trial_settle = TRIAL_SETTLE_SECS;
                self.trial_eval = 0.0;
                self.trial_fps = 0.0;
                self.trial_p99 = 0.0;
                // 应用新电源方案可能耗时数百毫秒：丢弃之后的第一段采样
                self.reset_sampling_clock();
            }
            Err(e) => {
                self.freq_supported = false;
                self.notify(format!("CPU 限频不可用：{}", short_err(&e)), true);
                self.begin_core_phase();
            }
        }
    }

    fn begin_core_phase(&mut self) {
        if !self.core_supported || self.core_next >= self.core_choices.len() {
            self.finish_tuning();
            return;
        }
        let idx = self.core_next;
        let cores = self.core_choices[idx];
        match self.apply_cores(cores) {
            Ok(()) => {
                self.session_cores = cores;
                self.phase = Phase::TrialCore(idx);
                self.trial_settle = TRIAL_SETTLE_SECS;
                self.trial_eval = 0.0;
                self.trial_fps = 0.0;
                self.trial_p99 = 0.0;
                self.reset_sampling_clock();
            }
            Err(e) => {
                self.core_supported = false;
                self.notify(format!("CPU 核心限制不可用：{}", short_err(&e)), true);
                self.finish_tuning();
            }
        }
    }

    fn finish_tuning(&mut self) {
        // 应用最终稳定档（频率与核心数应在最近一次操作后已处于正确状态，这里兜底一次）
        let mhz = FREQ_OPTIONS.get(self.stable_freq_idx).map(|x| x.0).unwrap_or(0);
        if self.session_mhz != mhz || (mhz == 0 && self.plan_active) {
            if self.apply_frequency(mhz).is_ok() {
                self.session_mhz = mhz;
            }
        }
        if self.session_cores != self.stable_cores {
            if self.apply_cores(self.stable_cores).is_ok() {
                self.session_cores = self.stable_cores;
            }
        }
        self.phase = Phase::Stable;
        self.mode = CpuMode::Auto;
        self.stop_telemetry();
        let profile = CpuProfile {
            exe_path: self.target_exe.clone(),
            cores: self.stable_cores,
            mhz,
            manual: false,
            tuned: true,
        };
        self.store.upsert(profile);
        self.store.save();
        let summary = summary_text(self.session_cores, self.session_mhz);
        self.notify(format!("CPU 优化完成：{}", summary), false);
    }

    fn abort_tuning_keep_stable(&mut self) {
        let mhz = FREQ_OPTIONS.get(self.stable_freq_idx).map(|x| x.0).unwrap_or(0);
        let _ = self.apply_frequency(mhz);
        let _ = self.apply_cores(self.stable_cores);
        self.session_mhz = mhz;
        self.session_cores = self.stable_cores;
        self.finish_tuning();
    }

    // ------------------------------------------------------------ 用户操作

    pub fn on_auto_toggled(&mut self, on: bool, settings: &mut Settings, target: Option<&WindowEntry>) {
        settings.cpu_smart = on;
        settings.save();
        if let Some(t) = target {
            if t.pid == self.target_pid {
                if !on {
                    if self.mode != CpuMode::Manual {
                        self.stop_session();
                    }
                } else if matches!(
                    self.mode,
                    CpuMode::Off | CpuMode::Idle | CpuMode::Unavailable
                ) {
                    self.stop_session();
                }
            }
        }
        self.notify(if on { "已开启智能 CPU 优化" } else { "已关闭智能 CPU 优化" }, false);
    }

    pub fn apply_manual(
        &mut self,
        cores: Option<u8>,
        mhz: Option<u32>,
        settings: &mut Settings,
        target: Option<&WindowEntry>,
    ) {
        let Some(t) = target else {
            self.notify("未检测到游戏", true);
            return;
        };
        if t.pid != self.target_pid {
            if self.target_pid != 0 {
                self.stop_session();
            }
            self.target_pid = t.pid;
            self.target_exe = t.exe_path.clone();
            self.session_cores = self.all_cores();
            self.session_mhz = 0;
            self.orig_affinity = None;
        }
        // 先记下当前界面显示的数值（用户可能只改了其中一项），再取消正在进行的调优
        let (cur_cores, cur_mhz) = (self.session_cores, self.session_mhz);
        let new_cores = cores.unwrap_or(cur_cores).clamp(1, self.all_cores().max(1));
        let new_mhz = mhz.unwrap_or(cur_mhz);
        if self.is_tuning() {
            self.restore_defaults();
            self.stop_telemetry();
        }
        let mut err: Option<String> = None;
        if new_cores != self.session_cores {
            if new_cores >= self.all_cores() {
                if let Some(orig) = self.orig_affinity.take() {
                    if let Err(e) = native::set_process_affinity(t.pid, orig) {
                        err = Some(e);
                    }
                }
                self.session_cores = self.all_cores();
            } else {
                match self.apply_cores(new_cores) {
                    Ok(()) => self.session_cores = new_cores,
                    Err(e) => err = Some(e),
                }
            }
        }
        let freq_needed = new_mhz != self.session_mhz
            || (new_mhz != 0 && !self.plan_active)
            || (new_mhz == 0 && self.plan_active);
        if freq_needed {
            match self.apply_frequency(new_mhz) {
                Ok(()) => self.session_mhz = new_mhz,
                Err(e) => {
                    if err.is_none() {
                        err = Some(e);
                    }
                }
            }
        }
        if let Some(e) = err {
            self.unavailable_reason = short_err(&e);
            self.mode = CpuMode::Unavailable;
            self.phase = Phase::Unavailable;
            self.notify(format!("CPU 设置失败：{}", self.unavailable_reason), true);
            return;
        }
        self.mode = CpuMode::Manual;
        self.phase = Phase::Stable;
        self.unavailable_reason.clear();
        let profile = CpuProfile {
            exe_path: t.exe_path.clone(),
            cores: self.session_cores,
            mhz: self.session_mhz,
            manual: true,
            tuned: true,
        };
        self.store.upsert(profile);
        self.store.save();
        let summary = summary_text(self.session_cores, self.session_mhz);
        self.notify(format!("已应用：{}", summary), false);
        let _ = settings;
    }

    pub fn retune(&mut self, settings: &mut Settings, target: Option<&WindowEntry>) {
        if !settings.cpu_smart {
            return;
        }
        let Some(t) = target else {
            self.notify("未检测到游戏", true);
            return;
        };
        if t.pid != self.target_pid {
            if self.target_pid != 0 {
                self.stop_session();
            }
            self.target_pid = t.pid;
            self.target_exe = t.exe_path.clone();
        }
        self.store.remove(&t.exe_path);
        self.store.save();
        self.restore_defaults();
        self.start_tuning(t);
        self.notify("开始计算 CPU 最优调度", false);
    }
}

fn summary_text(cores: u8, mhz: u32) -> String {
    if mhz == 0 {
        format!("{} 核 · 默认", cores)
    } else {
        format!("{} 核 · {:.1} GHz", cores, mhz as f64 / 1000.0)
    }
}

fn short_err(s: &str) -> String {
    let s = s.trim();
    if s.len() > 46 {
        format!("{}…", &s[..s.floor_char_boundary(46)])
    } else {
        s.to_string()
    }
}

fn compute_p99_ms(mut times_us: Vec<u32>, fps: f64) -> f64 {
    if times_us.len() < 12 {
        return 1000.0 / fps.max(1.0);
    }
    times_us.sort_unstable();
    let idx = ((times_us.len() - 1) * 99) / 100;
    let v = times_us[idx] as f64 / 1000.0;
    if v > 0.0 && v < 1000.0 {
        v
    } else {
        1000.0 / fps.max(1.0)
    }
}

// ------------------------------------------------------------ 电源方案（powercfg）

#[cfg(windows)]
fn run_powercfg(args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powercfg.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法调用 powercfg：{}", e))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        let msg = msg.trim();
        return Err(if msg.is_empty() {
            "powercfg 执行失败".into()
        } else {
            format!("powercfg 失败：{}", msg)
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(not(windows))]
fn run_powercfg(_args: &[&str]) -> Result<String, String> {
    Err("仅支持 Windows".into())
}

fn extract_guid(text: &str) -> Option<String> {
    let b = text.as_bytes();
    if b.len() < 36 {
        return None;
    }
    let hex = |c: u8| c.is_ascii_hexdigit();
    for i in 0..=b.len() - 36 {
        let s = &b[i..i + 36];
        let ok = s[8] == b'-'
            && s[13] == b'-'
            && s[18] == b'-'
            && s[23] == b'-'
            && s.iter().enumerate().all(|(k, c)| {
                if k == 8 || k == 13 || k == 18 || k == 23 {
                    true
                } else {
                    hex(*c)
                }
            });
        if ok {
            return Some(String::from_utf8_lossy(s).to_lowercase());
        }
    }
    None
}

fn active_scheme() -> Result<String, String> {
    let out = run_powercfg(&["/getactivescheme"])?;
    extract_guid(&out).ok_or_else(|| "无法解析当前电源方案".to_string())
}

fn scheme_exists(guid: &str) -> bool {
    run_powercfg(&["/query", guid]).is_ok()
}

fn duplicate_scheme(orig: &str) -> Result<String, String> {
    let out = run_powercfg(&["/duplicatescheme", orig])?;
    // 输出第一行是克隆出来的新方案 GUID；若同时出现原 GUID，跳过原 GUID
    let mut found = None;
    let mut rest = out.as_str();
    while let Some(g) = extract_guid(rest) {
        if g != orig {
            found = Some(g);
            break;
        }
        if let Some(pos) = rest.find(&g) {
            rest = &rest[pos + g.len()..];
        } else {
            break;
        }
    }
    found.ok_or_else(|| "无法解析克隆的电源方案 GUID".to_string())
}
