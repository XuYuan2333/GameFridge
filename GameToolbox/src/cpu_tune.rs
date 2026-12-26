//! 无驱动智能 CPU 调度：
//!   - 用进程亲和性把游戏限制在指定数量的物理核（同核 SMT 成对保留）；
//!   - 克隆当前 Windows 电源方案，仅修改克隆方案的 PROCFREQMAX（最高频率上限），不动原方案；
//!   - 自动优化采用「帧率守护的渐进降频」：先测基线，再逐档降低最高频率到 1000 MHz；
//!     每一档观察数秒，掉帧或帧时间恶化就立即回退并记住稳定档；核心数始终由用户手动控制（8–1 核）；
//!   - 每游戏方案持久化到 cpu.json；游戏退出 / 工具箱退出 / 下次启动自检都会切回原电源方案。
use crate::fridge;
use crate::limiter::inject;
use crate::limiter::shm::Shm;
use crate::limiter::FrameLimiter;
use crate::native::{self, WindowEntry};
use crate::store::{self, Settings};
use serde::{Deserialize, Serialize};
use std::fs;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// 最高频率调节范围（MHz）。0 表示不限制（使用原电源方案）。
pub const FREQ_MIN_MHZ: u32 = 1000;
pub const FREQ_MAX_MHZ: u32 = 5100;
pub const FREQ_STEP_MHZ: u32 = 100;
/// 自动调优逐档尝试的最高频率上限（MHz），从 4800 一路降到 1000；0 表示不限。
pub const AUTO_FREQ_STEPS: [u32; 14] = [
    4800, 4500, 4200, 3900, 3600, 3300, 3000, 2700, 2400, 2100, 1800, 1500, 1200, 1000,
];
/// 核心数量手动可选范围 8 到 1，不超过本机物理核心数。
pub const MAX_CORE_SELECT: u8 = 8;

const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
const SETTING_PROCFREQMAX: &str = "75b0ae3f-bce0-45a7-8c89-c9611c25e100";
/// 最高处理器状态（百分比）：很多 AMD 机型上 PROCFREQMAX 单独不生效，需要与百分比上限配合。
const SETTING_PROCTHROTTLEMAX: &str = "bc5038f7-23e0-4960-96da-33abaf5935ec";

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
    /// 核心数是否由用户手动选择（旧版自动选核生成的方案此字段为 false，加载时回退到全部物理核）
    pub cores_manual: bool,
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

/// CPU 页面实时显示：实际生效的核心 / 频率 / 系统上限 / 电源方案状态。
#[derive(Clone, Debug, Default)]
pub struct CpuLiveView {
    pub current_max_mhz: u32,
    pub current_avg_mhz: u32,
    /// Windows 当前实际生效的频率上限（MhzLimit）；未限频时约等于最高频率。
    pub limit_mhz: u32,
    pub max_clock_mhz: u32,
    pub cores: u8,
    pub logical: u8,
    pub cpu_list: String,
    pub target_cores: u8,
    pub target_mhz: u32,
    pub plan_ok: bool,
    pub overlay_ok: bool,
    pub limit_ok: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    WaitTelemetry,
    Warmup,
    Baseline,
    TrialFreq(usize),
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
    stable_mhz: u32,
    freq_supported: bool,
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

    // ---- 实时生效状态 ----
    live_snap: native::CpuPowerSnapshot,
    live_mask: usize,
    live_cores: u8,
    live_logical: u8,
    live_cpus: String,
    plan_ok: bool,
    overlay_ok: bool,
    last_live_at: Instant,
    last_enforce_at: Instant,
    reassert_noticed: bool,
    // 限频前的 Windows 电源模式（overlay）原值，退出/关闭限频时恢复
    overlay_saved: bool,
    orig_overlay_ac: String,
    orig_overlay_dc: String,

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
            stable_mhz: 0,
            freq_supported: true,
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
            live_snap: native::CpuPowerSnapshot::default(),
            live_mask: 0,
            live_cores: 0,
            live_logical: 0,
            live_cpus: String::new(),
            plan_ok: true,
            overlay_ok: true,
            last_live_at: Instant::now() - Duration::from_secs(2),
            last_enforce_at: Instant::now() - Duration::from_secs(5),
            reassert_noticed: false,
            overlay_saved: false,
            orig_overlay_ac: String::new(),
            orig_overlay_dc: String::new(),
            toasts: Vec::new(),
        };
        if tune.physical.len() > 64 {
            tune.physical.truncate(64);
        }
        let all = tune.all_cores();
        tune.session_cores = all;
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
            Phase::WaitTelemetry | Phase::Warmup | Phase::Baseline | Phase::TrialFreq(_)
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
                let cores = if p.manual || p.cores_manual {
                    p.cores.clamp(1, all.max(1))
                } else {
                    all
                };
                return (cores, normalize_limit_mhz(p.mhz));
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
                Phase::TrialFreq(i) => match AUTO_FREQ_STEPS.get(i) {
                    Some(mhz) => format!("计算中 · {:.1} GHz", *mhz as f64 / 1000.0),
                    None => "计算中".to_string(),
                },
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

    /// 当前 CPU 页实时显示数据（最近一次 tick 采样）。
    pub fn live_view(&self) -> CpuLiveView {
        let target_mhz = self.session_mhz;
        let tol = (target_mhz as f64 * 0.08).max(100.0) as u32;
        let lim_ok = target_mhz == 0
            || (self.live_snap.max_limit_mhz > 0 && self.live_snap.max_limit_mhz <= target_mhz + tol);
        let cur_ok = target_mhz == 0 || self.live_snap.max_current_mhz == 0 || self.live_snap.max_current_mhz <= target_mhz + tol;
        CpuLiveView {
            current_max_mhz: self.live_snap.max_current_mhz,
            current_avg_mhz: self.live_snap.avg_current_mhz,
            limit_mhz: self.live_snap.max_limit_mhz,
            max_clock_mhz: self.live_snap.max_clock_mhz,
            cores: self.live_cores,
            logical: self.live_logical,
            cpu_list: self.live_cpus.clone(),
            target_cores: self.session_cores,
            target_mhz,
            plan_ok: self.plan_ok,
            overlay_ok: self.overlay_ok,
            limit_ok: lim_ok && cur_ok && (target_mhz == 0 || (self.plan_ok && self.overlay_ok)),
        }
    }

    fn compute_mask_summary(&self, mask: usize) -> (u8, u8, String) {
        if mask == 0 {
            return (0, 0, String::new());
        }
        let logical = mask.count_ones() as u8;
        let cores = self
            .physical
            .iter()
            .filter(|m| (**m as usize & mask) != 0)
            .count() as u8;
        // 连续区间写法：CPU 0-7 / CPU 4-11；零散时写 CPU 0,2,4
        let mut ids: Vec<u32> = (0..64u32).filter(|b| mask & (1usize << b) != 0).collect();
        ids.sort_unstable();
        let mut parts: Vec<String> = Vec::new();
        let mut i = 0usize;
        while i < ids.len() {
            let start = ids[i];
            let mut end = start;
            while i + 1 < ids.len() && ids[i + 1] == end + 1 {
                i += 1;
                end = ids[i];
            }
            if end > start {
                parts.push(format!("{}-{}", start, end));
            } else {
                parts.push(format!("{}", start));
            }
            i += 1;
        }
        (cores, logical, format!("CPU {}", parts.join(",")))
    }

    fn refresh_live(&mut self) {
        self.live_snap = native::cpu_power_info().unwrap_or_default();
        if self.target_pid != 0 {
            self.live_mask = native::get_process_affinity(self.target_pid).unwrap_or(0);
        } else {
            self.live_mask = 0;
        }
        let (c, l, list) = self.compute_mask_summary(self.live_mask);
        self.live_cores = c;
        self.live_logical = l;
        self.live_cpus = list;
        let active = native::active_power_scheme_guid().unwrap_or_default();
        self.plan_ok = self.session_mhz == 0
            || self.store.limit_scheme.is_empty()
            || active.eq_ignore_ascii_case(&self.store.limit_scheme);
        self.overlay_ok = self.session_mhz == 0 || native::current_power_overlay().is_empty();
        self.last_live_at = Instant::now();
    }

    /// 限频期间低频自检：奥创等软件切走电源方案 / 把 Windows 电源模式切到「最佳性能」时立刻拉回来；
    /// 游戏或引擎改写线程亲和性时，把进程 + 所有线程重新压回目标核心。
    fn maintain_controls(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_live_at) >= Duration::from_millis(350) {
            self.refresh_live();
        }
        if now.duration_since(self.last_enforce_at) < Duration::from_millis(1400) {
            return;
        }
        self.last_enforce_at = now;
        if self.target_pid == 0 {
            return;
        }
        let mut fixed = false;
        if self.plan_active && self.session_mhz != 0 {
            let active = native::active_power_scheme_guid().unwrap_or_default();
            let scheme_bad = !self.store.limit_scheme.is_empty()
                && !active.eq_ignore_ascii_case(&self.store.limit_scheme);
            let overlay_bad = !native::current_power_overlay().is_empty();
            if scheme_bad || overlay_bad {
                if scheme_bad && !self.store.limit_scheme.is_empty() {
                    let _ = run_powercfg(&["/setactive", self.store.limit_scheme.as_str()]);
                }
                if overlay_bad {
                    native::clear_power_overlays();
                }
                fixed = true;
            }
        }
        if self.session_cores < self.all_cores() && self.session_cores >= 1 {
            let desired = self.core_mask(self.session_cores);
            let actual = native::get_process_affinity(self.target_pid).unwrap_or(0);
            // 每轮都重设一次线程亲和性：新创建的线程和引擎自行改写的线程也能被拉回
            let _ = native::set_process_affinity_all_threads(self.target_pid, desired);
            if actual != desired {
                fixed = true;
            }
        }
        if fixed {
            self.refresh_live();
            if !self.reassert_noticed {
                self.reassert_noticed = true;
                self.notify("检测到电源方案或核心亲和性被改写，已重新应用 CPU 限制", false);
            }
        }
    }

    fn core_mask(&self, cores: u8) -> usize {
        let c = cores.clamp(1, self.physical.len().max(1) as u8) as usize;
        let mut mask: u64 = 0;
        for m in self.physical.iter().take(c) {
            mask |= *m;
        }
        mask as usize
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
            // 无目标时也低频刷新系统实时频率，CPU 页不显示死数据
            if self.last_live_at.elapsed() >= Duration::from_millis(350) {
                self.refresh_live();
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
        // 无论游戏是否在前台（面板打开时前台是工具箱）都持续更新实时数据并维持限制
        self.maintain_controls();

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
                let all = self.all_cores();
                let cores = p.cores.clamp(1, all.max(1));
                let mhz = normalize_limit_mhz(p.mhz);
                let mut errs = Vec::new();
                if cores < all {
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
                let all = self.all_cores();
                // 自动方案只自动决定频率；旧版自动选核（cores_manual=false）回退到全部物理核
                let cores = if p.cores_manual {
                    p.cores.clamp(1, all.max(1))
                } else {
                    all
                };
                let mhz = normalize_limit_mhz(p.mhz);
                let mut errs = Vec::new();
                if cores < all {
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
                    if p.cores != cores || p.mhz != mhz || p.cores_manual != (cores < all) {
                        let tuned = p.tuned;
                        self.store.upsert(CpuProfile {
                            exe_path: t.exe_path.clone(),
                            cores,
                            mhz,
                            manual: false,
                            tuned,
                            cores_manual: cores < all,
                        });
                        self.store.save();
                    }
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
        // 频率回到默认不限制再开始基线；核心数保持用户当前选择，自动调优不再改动核心
        self.restore_frequency();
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
        self.stable_mhz = 0;
        self.freq_supported = true;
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
        self.plan_ok = true;
        self.overlay_ok = true;
        self.reassert_noticed = false;
        self.live_mask = 0;
        self.live_cores = 0;
        self.live_logical = 0;
        self.live_cpus.clear();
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

    fn restore_frequency(&mut self) {
        if self.plan_active {
            let _ = self.restore_original_plan();
        }
        self.session_mhz = 0;
    }

    fn restore_defaults(&mut self) {
        self.restore_frequency();
        if let Some(orig) = self.orig_affinity.take() {
            if self.target_pid != 0 && orig != 0 {
                let _ = native::set_process_affinity_all_threads(self.target_pid, orig);
            }
        }
        self.session_cores = self.all_cores();
    }

    fn apply_cores(&mut self, cores: u8) -> Result<(), String> {
        if self.physical.is_empty() {
            return Err("无法获取物理核心信息".into());
        }
        let mask = self.core_mask(cores);
        if mask == 0 {
            return Err("无效的核心掩码".into());
        }
        if self.orig_affinity.is_none() {
            self.orig_affinity = native::get_process_affinity(self.target_pid);
        }
        native::set_process_affinity_all_threads(self.target_pid, mask).map(|_| ())?;
        self.refresh_live();
        Ok(())
    }

    fn set_power_value(&self, scheme: &str, setting: &str, value: u32) -> Result<(), String> {
        let v = value.to_string();
        run_powercfg(&["/setacvalueindex", scheme, SUB_PROCESSOR, setting, v.as_str()])?;
        run_powercfg(&["/setdcvalueindex", scheme, SUB_PROCESSOR, setting, v.as_str()])?;
        Ok(())
    }

    /// 设置限频方案里的一对上限：MHz（PROCFREQMAX）与百分比（PROCTHROTTLEMAX），再激活并清掉电源模式 overlay。
    fn write_and_activate(&self, scheme: &str, mhz: u32, pct: u32) -> Result<(), String> {
        self.set_power_value(scheme, SETTING_PROCFREQMAX, mhz)?;
        self.set_power_value(scheme, SETTING_PROCTHROTTLEMAX, pct)?;
        run_powercfg(&["/setactive", scheme])?;
        // 清掉 Windows 电源模式（最佳性能 / 最佳效率）overlay，否则它会覆盖基础方案的限频设置
        native::clear_power_overlays();
        Ok(())
    }

    fn read_limit_mhz(&self) -> u32 {
        native::cpu_power_info().map(|s| s.max_limit_mhz).unwrap_or(0)
    }

    /// 写完后等 Windows 电源管理器把新的 MhzLimit 生效（通常几十毫秒，异步策略应用）；
    /// 若一直等于旧值也最多等到 260ms，避免把陈旧读数当成新值反复校准。
    fn wait_limit_after_write(&self, prev: u32, expect_change: bool) -> u32 {
        let start = Instant::now();
        let mut last = prev;
        loop {
            std::thread::sleep(Duration::from_millis(35));
            let v = self.read_limit_mhz();
            if v > 0 {
                last = v;
            }
            let elapsed = start.elapsed().as_millis() as u64;
            if expect_change && last != prev && last > 0 {
                break;
            }
            if elapsed >= if expect_change { 520 } else { 210 } {
                break;
            }
        }
        last
    }

    fn apply_frequency(&mut self, mhz: u32) -> Result<(), String> {
        if mhz == 0 {
            return self.restore_original_plan();
        }
        let mhz = normalize_limit_mhz(mhz);
        self.ensure_plan()?;
        let scheme = self.store.limit_scheme.clone();
        if scheme.is_empty() {
            return Err("无法创建限频电源方案".into());
        }
        // 第一次进入限频：记下用户原本的 AC / DC 电源模式，结束时恢复
        if !self.overlay_saved {
            let (ac, dc) = native::active_power_overlays();
            self.orig_overlay_ac = ac;
            self.orig_overlay_dc = dc;
            self.overlay_saved = true;
        }
        let snap0 = native::cpu_power_info();
        let prev_lim = snap0.as_ref().map(|s| s.max_limit_mhz).unwrap_or(0);
        let tol = (mhz as f64 * 0.06).max(90.0) as u32;
        // 第一步：只写 PROCFREQMAX（MHz 上限），最高处理器状态保持 100%，避免百分比语义把频率压到基频。
        // 同时激活克隆方案并清掉 Windows 电源模式 overlay（最佳性能 / 最佳效率会覆盖限频）。
        self.write_and_activate(&scheme, mhz, 100)?;
        self.plan_active = true;
        let mut cur_lim = self.wait_limit_after_write(prev_lim, prev_lim != mhz);
        if cur_lim > mhz + tol {
            // PROCFREQMAX 单独没被系统接受（部分 AMD 机型），改用 PROCTHROTTLEMAX（%）校准。
            // 高于标称频率的目标若仅靠百分比无法线性表达，就不强压（避免掉到基频），由界面如实显示未生效。
            let nominal = native::nominal_cpu_mhz().unwrap_or(0);
            if nominal == 0 || mhz <= nominal + 100 {
                let mut pct: u32 = (((mhz as u64 * 100 + (cur_lim as u64) / 2)
                    / (cur_lim.max(1) as u64)) as u32)
                    .clamp(5, 99);
                let mut prev_written = cur_lim;
                for _ in 0..4 {
                    self.write_and_activate(&scheme, mhz, pct)?;
                    let next_lim = self.wait_limit_after_write(prev_written, true);
                    cur_lim = next_lim;
                    if cur_lim <= mhz + tol && cur_lim + tol >= mhz {
                        break;
                    }
                    let next_pct = if cur_lim > mhz {
                        ((pct as f64) * (mhz as f64) / (cur_lim as f64)).floor() as u32
                    } else {
                        ((pct as f64) * (mhz as f64) / (cur_lim as f64)).ceil() as u32
                    }
                    .clamp(5, 100);
                    if next_pct == pct {
                        break;
                    }
                    prev_written = cur_lim;
                    pct = next_pct;
                }
            }
        }
        self.refresh_live();
        Ok(())
    }

    fn ensure_plan(&mut self) -> Result<(), String> {
        let active = active_scheme()?;
        if self.store.original_scheme.is_empty()
            || (!self.plan_active && !active.eq_ignore_ascii_case(&self.store.limit_scheme))
        {
            self.store.original_scheme = active.clone();
        }
        if self.store.limit_scheme.is_empty() || !scheme_exists(&self.store.limit_scheme) {
            let orig = self.store.original_scheme.clone();
            let new_guid = duplicate_scheme(&orig)?;
            let _ = run_powercfg(&["/changename", new_guid.as_str(), "GameToolbox 限频"]);
            // 新克隆的方案继承原方案的设置；先清掉限频项，避免残留旧值
            self.store.limit_scheme = new_guid;
        }
        self.store.save();
        Ok(())
    }

    fn restore_original_plan(&mut self) -> Result<(), String> {
        let mut err = None;
        if !self.store.original_scheme.is_empty() {
            let active = active_scheme().unwrap_or_default();
            if !(active.eq_ignore_ascii_case(&self.store.original_scheme) && !self.plan_active) {
                if !self.store.limit_scheme.is_empty()
                    && active.eq_ignore_ascii_case(&self.store.limit_scheme)
                {
                    if let Err(e) = run_powercfg(&["/setactive", self.store.original_scheme.as_str()]) {
                        err = Some(e);
                    }
                }
            }
        }
        if self.overlay_saved {
            native::restore_power_overlays(&self.orig_overlay_ac, &self.orig_overlay_dc);
            self.overlay_saved = false;
            self.orig_overlay_ac.clear();
            self.orig_overlay_dc.clear();
        }
        self.plan_active = false;
        self.session_mhz = 0;
        self.reassert_noticed = false;
        self.refresh_live();
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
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
            Phase::Baseline | Phase::TrialFreq(_) => {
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
                    self.begin_freq_trial(0);
                }
            }
            Phase::TrialFreq(idx) => self.consume_trial_sample(idx, fps, p99, dt),
            _ => {}
        }
    }

    fn consume_trial_sample(&mut self, idx: usize, fps: f64, p99: f64, dt: f32) {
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
            if let Some(&mhz) = AUTO_FREQ_STEPS.get(idx) {
                self.stable_mhz = mhz;
            }
            self.begin_freq_trial(idx + 1);
        } else {
            // 回退到上一稳定频率并结束调优
            let mhz = self.stable_mhz;
            match self.apply_frequency(mhz) {
                Ok(()) => {
                    self.session_mhz = mhz;
                    self.finish_tuning();
                }
                Err(e) => {
                    self.notify(format!("恢复 CPU 限频失败：{}", short_err(&e)), true);
                    self.fail_unavailable(short_err(&e), false);
                }
            }
        }
    }

    fn begin_freq_trial(&mut self, idx: usize) {
        if !self.freq_supported || idx >= AUTO_FREQ_STEPS.len() {
            self.finish_tuning();
            return;
        }
        let mhz = AUTO_FREQ_STEPS[idx];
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
                let msg = short_err(&e);
                if idx == 0 && self.stable_mhz == 0 {
                    // 第一档就写不进去：这套机器（或当前权限）不支持通过克隆方案限频
                    self.freq_supported = false;
                    self.notify(format!("CPU 限频不可用：{}", msg), true);
                    if self.session_mhz != 0 && self.apply_frequency(0).is_ok() {
                        self.session_mhz = 0;
                    }
                    self.fail_unavailable("CPU 限频不可用".into(), false);
                } else {
                    // 中间某一档（如过低的 1000 MHz）写不进去：保留上一稳定档结束
                    let stable = self.stable_mhz;
                    match self.apply_frequency(stable) {
                        Ok(()) => {
                            self.session_mhz = stable;
                            self.finish_tuning();
                        }
                        Err(e2) => {
                            self.notify(format!("恢复 CPU 限频失败：{}", short_err(&e2)), true);
                            self.fail_unavailable(short_err(&e2), false);
                        }
                    }
                }
            }
        }
    }

    fn finish_tuning(&mut self) {
        // 应用最终稳定频率（核心数保持用户选择，不参与自动计算）
        let mhz = self.stable_mhz;
        if self.session_mhz != mhz || (mhz == 0 && self.plan_active) {
            if self.apply_frequency(mhz).is_ok() {
                self.session_mhz = mhz;
            }
        }
        self.phase = Phase::Stable;
        self.mode = CpuMode::Auto;
        self.stop_telemetry();
        let cores = self.session_cores.min(self.all_cores()).max(1);
        self.session_cores = cores;
        let profile = CpuProfile {
            exe_path: self.target_exe.clone(),
            cores,
            mhz,
            manual: false,
            tuned: true,
            cores_manual: cores < self.all_cores(),
        };
        self.store.upsert(profile);
        self.store.save();
        let summary = summary_text(cores, mhz);
        self.notify(format!("CPU 优化完成：{}", summary), false);
    }

    fn abort_tuning_keep_stable(&mut self) {
        let mhz = self.stable_mhz;
        if self.apply_frequency(mhz).is_ok() {
            self.session_mhz = mhz;
        }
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
        let new_mhz = normalize_limit_mhz(mhz.unwrap_or(cur_mhz));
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
            cores_manual: self.session_cores < self.all_cores(),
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
        let all = self.all_cores();
        // 保留用户当前（或已保存方案里）的核心数选择，只重新计算频率
        let keep_cores = self.manual_values(Some(t)).0.clamp(1, all.max(1));
        self.stop_telemetry();
        self.store.remove(&t.exe_path);
        self.store.save();
        self.restore_defaults();
        if keep_cores < all {
            if self.apply_cores(keep_cores).is_ok() {
                self.session_cores = keep_cores;
            }
        } else {
            self.session_cores = all;
        }
        self.start_tuning(t);
        self.notify("开始计算 CPU 最优调度", false);
    }
}

/// 将手动输入的频率归一化到 1000–5100 MHz、100 MHz 步进；0 表示不限制。
pub fn normalize_limit_mhz(mhz: u32) -> u32 {
    if mhz == 0 {
        return 0;
    }
    let steps = (FREQ_MAX_MHZ - FREQ_MIN_MHZ) / FREQ_STEP_MHZ;
    let clamped = mhz.clamp(FREQ_MIN_MHZ, FREQ_MAX_MHZ) - FREQ_MIN_MHZ;
    let idx = ((clamped + FREQ_STEP_MHZ / 2) / FREQ_STEP_MHZ).min(steps);
    FREQ_MIN_MHZ + idx * FREQ_STEP_MHZ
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
