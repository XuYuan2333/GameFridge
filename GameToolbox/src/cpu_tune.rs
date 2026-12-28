//! 进程 CPU 核心控制（无驱动，仅进程亲和性）：
//!   - 按 exe 完整路径记忆核心数量（规则存 %LOCALAPPDATA%\GameToolbox\cpu.json）；
//!   - 规则对该 exe 的所有运行中进程生效：启动工具箱后后台扫描自动套用，新进程出现自动套用；
//!   - 限制的是「物理核」数量（同核 SMT 成对保留），核心档位按本机实际物理核动态生成；
//!   - 清除规则或退出工具箱时恢复各进程原始亲和性；系统关键进程禁止限制；
//!   - 进程枚举、亲和性应用与周期维持全部放在后台工作线程，界面线程只做轻量状态读取。
use crate::native::{self, ProcessInfo};
use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// 旧式进程亲和性掩码是 usize（x64 为 64 位），单个处理器组最多 64 个逻辑处理器。
const MAX_AFFINITY_BITS: usize = 64;
/// 重新读取 CPU 拓扑的间隔：运行期 CPU 核心变化（如系统配置改变）时自动跟随。
const TOPOLOGY_REFRESH_INTERVAL: Duration = Duration::from_secs(3);
/// 已限制进程的周期性重设间隔：覆盖引擎新建线程 / 改写线程亲和性的情况。
const REASSERT_INTERVAL: Duration = Duration::from_secs(4);
/// 后台扫描节奏：进程页可见时更快，托盘隐藏时放慢以省电。
const SCAN_INTERVAL_PAGE: Duration = Duration::from_secs(2);
const SCAN_INTERVAL_PANEL: Duration = Duration::from_secs(3);
const SCAN_INTERVAL_HIDDEN: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct CpuProfile {
    pub exe_path: String,
    pub cores: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct CpuStore {
    profiles: Vec<CpuProfile>,
    /// 旧版本（v0.8.x 及更早）的限频电源方案记录：仅用于首次启动时恢复原电源方案，之后清空。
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
    fn find_key(&self, key: &str) -> Option<&CpuProfile> {
        self.profiles.iter().find(|p| norm_key(&p.exe_path) == key)
    }
    fn upsert(&mut self, p: CpuProfile) {
        let key = norm_key(&p.exe_path);
        if let Some(old) = self.profiles.iter_mut().find(|x| norm_key(&x.exe_path) == key) {
            *old = p;
        } else {
            self.profiles.push(p);
        }
    }
    fn remove_key(&mut self, key: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| norm_key(&p.exe_path) != key);
        self.profiles.len() != before
    }
}

fn norm_key(s: &str) -> String {
    s.trim().replace('/', "\\").to_lowercase()
}

fn display_name(path: &str) -> String {
    let s = path.trim().trim_end_matches(['\\', '/']);
    s.rsplit(['\\', '/']).next().unwrap_or(s).to_string()
}

fn stem_lower(name: &str) -> String {
    let n = name.trim();
    let lower = n.to_lowercase();
    lower
        .strip_suffix(".exe")
        .map(|s| s.to_string())
        .unwrap_or(lower)
}

/// 系统关键进程 / 工具箱自身：禁止限制核心，避免把系统外壳或关键服务掐死。
fn is_critical_name(name: &str) -> bool {
    const CRITICAL: &[&str] = &[
        "system",
        "idle",
        "registry",
        "memcompression",
        "smss",
        "csrss",
        "wininit",
        "winlogon",
        "services",
        "lsass",
        "svchost",
        "dwm",
        "explorer",
        "fontdrvhost",
        "sihost",
        "taskhostw",
        "ctfmon",
        "conhost",
        "spoolsv",
        "gametoolbox",
        "gamefridge",
    ];
    let stem = stem_lower(name);
    CRITICAL.iter().any(|p| *p == stem)
}

fn is_critical_process(name: &str, pid: u32, own_pid: u32) -> bool {
    if pid != 0 && (pid <= 4 || pid == own_pid) {
        return true;
    }
    is_critical_name(name)
}

/// 读取当前系统物理核掩码：最多 64 个逻辑处理器（与旧式进程亲和性掩码宽度一致），至少 1 核。
fn read_topology() -> Vec<u64> {
    let mut physical = native::physical_core_masks();
    physical.retain(|m| *m != 0);
    physical.truncate(MAX_AFFINITY_BITS);
    if physical.is_empty() {
        physical.push(1);
    }
    physical
}

/// 进程页列表行（当前运行中的进程 + 其规则 / 生效状态）。
#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub pid: u32,
    /// 快照中的 exe 文件名（含 .exe）。
    pub name: String,
    /// 完整 exe 路径；无权限读取时为空。
    pub exe_path: String,
    pub memory: u64,
    /// 上次扫描间隔内的 CPU 占用百分比（任务管理器口径：全核合计 100%）。
    pub cpu_pct: f32,
    /// 按 exe 路径记忆的核心数（全部核心 = None，表示未限制 / 无规则）。
    pub rule_cores: Option<u8>,
    /// 当前已成功应用的核心数；未限制或未生效时为 None。
    pub live_cores: Option<u8>,
    /// 系统关键进程或工具箱自身。
    pub protected: bool,
}

/// 「已记忆」规则行（含当前未运行的 exe）。
#[derive(Clone, Debug)]
pub struct RuleRow {
    pub exe_path: String,
    pub name: String,
    pub cores: u8,
    pub running: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JobKind {
    User,
    Auto,
    Enforce,
    Restore,
    /// 退出时唤醒并结束工作线程，保证不会在同步恢复后再套用限制
    Stop,
}

struct CoreJob {
    pid: u32,
    mask: usize,
    cores: u8,
    kind: JobKind,
}

struct CoreDone {
    pid: u32,
    cores: u8,
    kind: JobKind,
    result: Result<(), String>,
}

enum ScanCmd {
    Scan,
}

struct ManagedProc {
    orig_affinity: usize,
    exe_key: String,
    cores: u8,
    applied: bool,
    pending: bool,
    last_job: Instant,
    last_fail: Instant,
    fail_count: u32,
}

pub struct CpuTune {
    store: CpuStore,
    physical: Vec<u64>,
    last_topology_at: Instant,
    own_pid: u32,

    /// 后台亲和性工作线程（无锁竞争，UI 线程只发消息）
    job_tx: Option<Sender<CoreJob>>,
    done_rx: Receiver<CoreDone>,
    job_stop: Arc<AtomicBool>,
    job_thread: Option<JoinHandle<()>>,
    /// 后台进程扫描线程
    scan_tx: Option<Sender<ScanCmd>>,
    scan_done_rx: Receiver<Vec<ProcessInfo>>,
    scan_inflight: bool,
    scan_pending: bool,
    last_scan_at: Instant,

    /// 已施加限制的进程：PID → 原始亲和性 / 规则信息
    managed: HashMap<u32, ManagedProc>,
    snapshot: Vec<ProcessInfo>,
    rows: Vec<ProcessRow>,
    /// 上一次扫描的进程 CPU 累计时间（PID → (100ns, 采样时刻)）与折算占用
    cpu_prev: HashMap<u32, (u64, Instant)>,
    cpu_pct: HashMap<u32, f32>,
    auto_fail_notified: HashSet<String>,
    toasts: Vec<(String, bool)>,
}

impl CpuTune {
    pub fn new() -> Self {
        let mut store = CpuStore::load();
        // 旧版限频可能异常退出后仍停在克隆电源方案上：首次启动时在后台切回原方案，绝不阻塞界面。
        if !store.limit_scheme.is_empty() {
            let limit = store.limit_scheme.clone();
            let orig = store.original_scheme.clone();
            let _ = thread::Builder::new()
                .name("legacy-power-restore".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    if orig.is_empty() || orig.eq_ignore_ascii_case(&limit) {
                        return;
                    }
                    if let Some(active) = native::active_power_scheme_guid() {
                        if active.eq_ignore_ascii_case(&limit) {
                            let _ = restore_power_scheme(&orig);
                        }
                    }
                });
            store.limit_scheme.clear();
            store.original_scheme.clear();
            store.save();
        }
        let physical = read_topology();
        let all = physical.len().clamp(1, 255) as u8;
        // 旧版可能保存过「全部核心」或已经失效的规则：清理掉，只保留真正限制物理核的规则。
        let before = store.profiles.len();
        store.profiles.retain(|p| {
            !p.exe_path.trim().is_empty() && p.cores >= 1 && p.cores < all
        });
        if store.profiles.len() != before {
            store.save();
        }

        let (job_tx, job_rx) = mpsc::channel::<CoreJob>();
        let (done_tx, done_rx) = mpsc::channel::<CoreDone>();
        let job_stop = Arc::new(AtomicBool::new(false));
        let stop_worker = job_stop.clone();
        let job_thread = thread::Builder::new()
            .name("cpu-affinity".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    if job.kind == JobKind::Stop || stop_worker.load(Ordering::SeqCst) {
                        break;
                    }
                    let result = native::set_process_affinity_all_threads(job.pid, job.mask)
                        .map(|_| ())
                        .map_err(|e| e);
                    let _ = done_tx.send(CoreDone {
                        pid: job.pid,
                        cores: job.cores,
                        kind: job.kind,
                        result,
                    });
                }
            })
            .ok();
        let job_spawned = job_thread.is_some();

        let (scan_tx, scan_rx) = mpsc::channel::<ScanCmd>();
        let (scan_done_tx, scan_done_rx) = mpsc::channel::<Vec<ProcessInfo>>();
        let scan_spawned = thread::Builder::new()
            .name("proc-scan".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(ScanCmd::Scan) = scan_rx.recv() {
                    let list = native::list_processes();
                    if scan_done_tx.send(list).is_err() {
                        break;
                    }
                }
            })
            .is_ok();

        let scan_tx = if scan_spawned { Some(scan_tx) } else { None };
        let own_pid = unsafe { native::GetCurrentProcessId() };
        let mut me = Self {
            store,
            physical,
            last_topology_at: Instant::now(),
            own_pid,
            job_tx: if job_spawned { Some(job_tx) } else { None },
            done_rx,
            job_stop,
            job_thread,
            scan_tx,
            scan_done_rx,
            scan_inflight: false,
            scan_pending: false,
            last_scan_at: Instant::now() - SCAN_INTERVAL_HIDDEN,
            managed: HashMap::new(),
            snapshot: Vec::new(),
            rows: Vec::new(),
            cpu_prev: HashMap::new(),
            cpu_pct: HashMap::new(),
            auto_fail_notified: HashSet::new(),
            toasts: Vec::new(),
        };
        // 启动后立即在后台扫描一次，让已记忆规则自动套用到正在运行的进程。
        me.start_scan();
        me
    }

    pub fn all_cores(&self) -> u8 {
        self.physical.len().clamp(1, MAX_AFFINITY_BITS) as u8
    }

    fn clamp_cores(&self, cores: u8) -> u8 {
        cores.clamp(1, self.all_cores().max(1))
    }

    /// 按 exe 路径取当前生效规则核数（全部核心 / 无规则返回 None）。
    fn effective_cores_by_key(&self, key: &str) -> Option<u8> {
        let all = self.all_cores();
        self.store.find_key(key).and_then(|p| {
            if p.cores >= 1 && p.cores < all {
                Some(self.clamp_cores(p.cores))
            } else {
                None
            }
        })
    }

    pub fn rule_for_exe(&self, exe_path: &str) -> Option<u8> {
        if exe_path.trim().is_empty() {
            return None;
        }
        self.effective_cores_by_key(&norm_key(exe_path))
    }

    /// 当前运行中的进程列表（按工作集从大到小）。
    pub fn rows(&self) -> &[ProcessRow] {
        &self.rows
    }

    /// 已记忆规则（含当前未运行的 exe）。
    pub fn rules(&self) -> Vec<RuleRow> {
        let all = self.all_cores();
        let mut out: Vec<RuleRow> = self
            .store
            .profiles
            .iter()
            .filter_map(|p| {
                if p.exe_path.trim().is_empty() || p.cores < 1 || p.cores >= all {
                    return None;
                }
                let key = norm_key(&p.exe_path);
                let running = self
                    .rows
                    .iter()
                    .filter(|r| {
                        r.pid != 0
                            && !r.exe_path.is_empty()
                            && norm_key(&r.exe_path) == key
                    })
                    .count() as u32;
                Some(RuleRow {
                    exe_path: p.exe_path.clone(),
                    name: display_name(&p.exe_path),
                    cores: self.clamp_cores(p.cores),
                    running,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.exe_path.cmp(&b.exe_path))
        });
        out
    }

    pub fn take_toasts(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.toasts)
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push((text.into(), error));
    }

    fn core_mask(&self, cores: u8) -> usize {
        let c = self.clamp_cores(cores) as usize;
        let mut mask: u64 = 0;
        for m in self.physical.iter().take(c) {
            mask |= *m;
        }
        mask as usize
    }

    fn all_mask(&self) -> usize {
        let mut mask: u64 = 0;
        for m in &self.physical {
            mask |= *m;
        }
        mask as usize
    }

    /// 恢复原始亲和性时剔除当前系统拓扑里不存在的位。
    fn restore_mask_for(&self, orig: Option<usize>) -> usize {
        let all = self.all_mask();
        orig.map(|m| m & all).filter(|m| *m != 0).unwrap_or(all)
    }

    fn send_job(&self, pid: u32, mask: usize, cores: u8, kind: JobKind) -> bool {
        if pid == 0 || mask == 0 {
            return false;
        }
        let Some(tx) = &self.job_tx else {
            return false;
        };
        tx.send(CoreJob {
            pid,
            mask,
            cores,
            kind,
        })
        .is_ok()
    }

    fn start_scan(&mut self) -> bool {
        if self.scan_inflight {
            self.scan_pending = true;
            return false;
        }
        let Some(tx) = &self.scan_tx else {
            return false;
        };
        match tx.send(ScanCmd::Scan) {
            Ok(()) => {
                self.scan_inflight = true;
                self.scan_pending = false;
                self.last_scan_at = Instant::now();
                true
            }
            Err(_) => false,
        }
    }

    /// 立即请求一次后台进程扫描（进入进程页 / 点击刷新时调用）。
    pub fn request_scan(&mut self) {
        if self.scan_inflight {
            self.scan_pending = true;
        } else {
            let _ = self.start_scan();
        }
    }

    fn drain_scan(&mut self) {
        let mut got_any = false;
        loop {
            match self.scan_done_rx.try_recv() {
                Ok(list) => {
                    self.scan_inflight = false;
                    // 用相邻两次扫描的进程 CPU 时间差折算占用；仅一次少量 HashMap 运算，开销可忽略
                    let now = Instant::now();
                    let logical = native::logical_processor_count().max(1) as f64;
                    let mut pcts: HashMap<u32, f32> = HashMap::with_capacity(list.len());
                    let mut next_prev: HashMap<u32, (u64, Instant)> =
                        HashMap::with_capacity(list.len());
                    for p in &list {
                        let pct = if let Some((prev_cpu, prev_t)) = self.cpu_prev.get(&p.pid) {
                            let dt = now.duration_since(*prev_t).as_secs_f64();
                            if dt > 0.1 && p.cpu_time >= *prev_cpu {
                                let dcpu = (p.cpu_time - *prev_cpu) as f64;
                                ((dcpu / (dt * 1e7 * logical)) * 100.0).clamp(0.0, 100.0)
                                    as f32
                            } else {
                                0.0
                            }
                        } else {
                            0.0
                        };
                        pcts.insert(p.pid, pct);
                        if p.cpu_time > 0 {
                            next_prev.insert(p.pid, (p.cpu_time, now));
                        }
                    }
                    self.cpu_prev = next_prev;
                    self.cpu_pct = pcts;
                    self.snapshot = list;
                    self.reconcile();
                    self.rebuild_rows();
                    got_any = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.scan_inflight = false;
                    self.scan_tx = None;
                    self.scan_pending = false;
                    break;
                }
            }
        }
        if got_any && self.scan_pending {
            self.scan_pending = false;
            let _ = self.start_scan();
        }
    }

    fn drain_done(&mut self) {
        loop {
            let done = match self.done_rx.try_recv() {
                Ok(d) => d,
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            };
            if done.kind == JobKind::Restore {
                if !self.managed.contains_key(&done.pid) {
                    if let Some(row) = self.rows.iter_mut().find(|r| r.pid == done.pid) {
                        row.live_cores = None;
                    }
                }
                continue;
            }
            let mut toast: Option<(String, bool)> = None;
            let mut found = false;
            if let Some(m) = self.managed.get_mut(&done.pid) {
                found = true;
                m.pending = false;
                match &done.result {
                    Ok(_) => {
                        m.applied = true;
                        m.cores = done.cores;
                        m.fail_count = 0;
                    }
                    Err(e) => {
                        m.applied = false;
                        m.last_fail = Instant::now();
                        m.fail_count = m.fail_count.saturating_add(1);
                        match done.kind {
                            JobKind::User => {
                                toast = Some((format!("限制核心失败：{}", e), true));
                            }
                            JobKind::Auto if m.fail_count == 1 => {
                                toast = Some((format!("自动应用核心限制失败：{}", e), true));
                            }
                            _ => {}
                        }
                    }
                }
            }
            if found {
                if let Some(row) = self.rows.iter_mut().find(|r| r.pid == done.pid) {
                    row.live_cores = if done.result.is_ok() {
                        Some(done.cores)
                    } else {
                        None
                    };
                }
                if let Some((t, e)) = toast {
                    self.notify(t, e);
                }
            }
        }
    }

    fn note_auto_fail(&mut self, key: &str, name: &str, cores: u8) {
        let k = format!("{}|{}", key, cores);
        if self.auto_fail_notified.insert(k) {
            self.notify(
                format!(
                    "自动限制「{}」为 {} 核失败：无法打开进程（可能需要管理员权限）",
                    name, cores
                ),
                true,
            );
        }
    }

    /// 根据最新进程快照与规则表，决定哪些进程需要施加 / 重设 / 恢复亲和性。
    fn reconcile(&mut self) {
        let entries: Vec<(u32, String, String)> = self
            .snapshot
            .iter()
            .map(|p| (p.pid, p.name.clone(), p.exe_path.clone()))
            .collect();
        let own = self.own_pid;
        let all = self.all_cores();

        // 1) 已消失 / 规则已删除 / 变成受保护进程：恢复原始亲和性或直接移除记录
        let mut drop_pids: Vec<u32> = Vec::new();
        let mut restores: Vec<(u32, usize)> = Vec::new();
        for (&pid, m) in self.managed.iter() {
            let entry = entries.iter().find(|(p, _, _)| *p == pid);
            let still_valid = entry
                .map(|(_, name, path)| {
                    !path.is_empty()
                        && norm_key(path) == m.exe_key
                        && !is_critical_process(name, pid, own)
                })
                .unwrap_or(false);
            let has_rule = still_valid && self.effective_cores_by_key(&m.exe_key).is_some();
            if !has_rule {
                drop_pids.push(pid);
                if still_valid {
                    let mask = self.restore_mask_for(Some(m.orig_affinity));
                    if mask != 0 {
                        restores.push((pid, mask));
                    }
                }
            }
        }
        for pid in drop_pids {
            self.managed.remove(&pid);
            if let Some(row) = self.rows.iter_mut().find(|r| r.pid == pid) {
                row.live_cores = None;
            }
        }
        for (pid, mask) in restores {
            self.send_job(pid, mask, 0, JobKind::Restore);
        }

        // 2) 规则匹配：新进程接入并立即套用；已有进程在规则变化 / 周期到达时重设
        let mut jobs: Vec<(u32, usize, u8, JobKind)> = Vec::new();
        for (pid, name, path) in &entries {
            if *pid == 0 || *pid == own || path.is_empty() {
                continue;
            }
            if is_critical_process(name, *pid, own) {
                continue;
            }
            let key = norm_key(path);
            let Some(cores) = self.effective_cores_by_key(&key) else {
                continue;
            };
            if cores >= all {
                continue;
            }
            let want = self.core_mask(cores);
            let now = Instant::now();
            if let Some(m) = self.managed.get_mut(pid) {
                if m.exe_key != key {
                    continue;
                }
                let rule_changed = m.cores != cores;
                let retry_ok = m.fail_count == 0
                    || now.duration_since(m.last_fail) >= Duration::from_secs(10);
                let due = !m.pending
                    && (rule_changed
                        || (now.duration_since(m.last_job) >= REASSERT_INTERVAL && retry_ok));
                if due {
                    m.cores = cores;
                    m.pending = true;
                    m.last_job = now;
                    jobs.push((*pid, want, cores, JobKind::Enforce));
                }
            } else {
                let Some(orig) = native::get_process_affinity(*pid) else {
                    self.note_auto_fail(&key, name, cores);
                    continue;
                };
                self.managed.insert(
                    *pid,
                    ManagedProc {
                        orig_affinity: orig,
                        exe_key: key.clone(),
                        cores,
                        applied: false,
                        pending: true,
                        last_job: now,
                        last_fail: now - Duration::from_secs(60),
                        fail_count: 0,
                    },
                );
                jobs.push((*pid, want, cores, JobKind::Auto));
            }
        }
        for (pid, mask, cores, kind) in jobs {
            self.send_job(pid, mask, cores, kind);
        }
    }

    fn rebuild_rows(&mut self) {
        let own = self.own_pid;
        let all = self.all_cores();
        let mut rows: Vec<ProcessRow> = Vec::with_capacity(self.snapshot.len());
        for p in &self.snapshot {
            let protected = is_critical_process(&p.name, p.pid, own);
            let rule_cores = if !p.exe_path.is_empty() && !protected {
                self.store
                    .find_key(&norm_key(&p.exe_path))
                    .and_then(|pr| {
                        if pr.cores >= 1 && pr.cores < all {
                            Some(self.clamp_cores(pr.cores))
                        } else {
                            None
                        }
                    })
            } else {
                None
            };
            let live_cores = self
                .managed
                .get(&p.pid)
                .filter(|m| m.applied)
                .map(|m| m.cores);
            rows.push(ProcessRow {
                pid: p.pid,
                name: p.name.clone(),
                exe_path: p.exe_path.clone(),
                memory: p.memory,
                cpu_pct: self.cpu_pct.get(&p.pid).copied().unwrap_or(0.0),
                rule_cores,
                live_cores,
                protected,
            });
        }
        rows.sort_by(|a, b| {
            b.memory
                .cmp(&a.memory)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.pid.cmp(&b.pid))
        });
        self.rows = rows;
    }

    fn refresh_topology(&mut self) -> bool {
        self.last_topology_at = Instant::now();
        let fresh = read_topology();
        if fresh == self.physical {
            return false;
        }
        self.physical = fresh;
        let all = self.all_cores();
        let before = self.store.profiles.len();
        self.store
            .profiles
            .retain(|p| !p.exe_path.trim().is_empty() && p.cores >= 1 && p.cores < all);
        if self.store.profiles.len() != before {
            self.store.save();
        }
        let pids: Vec<u32> = self.managed.keys().copied().collect();
        for pid in pids {
            let Some((key, orig)) = self
                .managed
                .get(&pid)
                .map(|m| (m.exe_key.clone(), m.orig_affinity))
            else {
                continue;
            };
            if let Some(cores) = self.effective_cores_by_key(&key) {
                let want = self.core_mask(cores);
                if let Some(m) = self.managed.get_mut(&pid) {
                    m.cores = cores;
                    m.pending = true;
                    m.last_job = Instant::now();
                }
                self.send_job(pid, want, cores, JobKind::Enforce);
            } else {
                self.managed.remove(&pid);
                let mask = self.restore_mask_for(Some(orig));
                if mask != 0 {
                    self.send_job(pid, mask, 0, JobKind::Restore);
                }
            }
        }
        true
    }

    /// 用户为某个 exe 设置核心数（N → 1），或选择全部核心 / 清除记忆恢复原亲和性。
    /// 规则按 exe 路径记忆；对当前运行中的同路径进程立即异步应用。
    pub fn set_rule(&mut self, exe_path: &str, cores: u8) {
        let path = exe_path.trim();
        if path.is_empty() {
            self.notify("无法读取程序路径，不能记忆核心规则", true);
            return;
        }
        let key = norm_key(path);
        let name = display_name(path);
        if is_critical_name(&name) {
            self.notify("系统关键进程，禁止限制核心", true);
            return;
        }
        let all = self.all_cores();
        let cores = self.clamp_cores(cores);
        let pids: Vec<u32> = self
            .rows
            .iter()
            .filter(|r| {
                r.pid != 0
                    && !r.protected
                    && !r.exe_path.is_empty()
                    && norm_key(&r.exe_path) == key
            })
            .map(|r| r.pid)
            .collect();

        if cores >= all {
            // 选择「全部核心」= 清除该 exe 的记忆并恢复原亲和性
            let had = self.store.remove_key(&key);
            if had {
                self.store.save();
            }
            self.auto_fail_notified
                .retain(|k| !k.starts_with(&format!("{}|", key)));
            let managed_pids: Vec<u32> = self
                .managed
                .iter()
                .filter(|(_, m)| m.exe_key == key)
                .map(|(pid, _)| *pid)
                .collect();
            let had_running = !pids.is_empty() || !managed_pids.is_empty();
            for pid in managed_pids {
                if let Some(m) = self.managed.remove(&pid) {
                    let mask = self.restore_mask_for(Some(m.orig_affinity));
                    if mask != 0 {
                        self.send_job(pid, mask, 0, JobKind::Restore);
                    }
                }
            }
            self.rebuild_rows();
            if had_running {
                self.notify(format!("已恢复「{}」全部 {} 核", name, all), false);
            } else {
                self.notify(format!("已清除「{}」的核心记忆", name), false);
            }
            return;
        }

        // 保存规则（先落盘，确保下次启动 / 进程重启自动套用）
        self.store.upsert(CpuProfile {
            exe_path: path.to_string(),
            cores,
        });
        self.store.save();
        self.auto_fail_notified
            .retain(|k| !k.starts_with(&format!("{}|", key)));

        let mut applied = 0usize;
        let mut failed = 0usize;
        let mut last_err = String::new();
        let now = Instant::now();
        for pid in &pids {
            let Some(orig) = native::get_process_affinity(*pid) else {
                failed += 1;
                last_err = "无法打开进程（可能需要管理员权限）".into();
                continue;
            };
            if let Some(m) = self.managed.get_mut(pid) {
                m.cores = cores;
                m.pending = true;
                m.last_job = now;
                m.fail_count = 0;
                m.applied = false;
            } else {
                self.managed.insert(
                    *pid,
                    ManagedProc {
                        orig_affinity: orig,
                        exe_key: key.clone(),
                        cores,
                        applied: false,
                        pending: true,
                        last_job: now,
                        last_fail: now - Duration::from_secs(60),
                        fail_count: 0,
                    },
                );
            }
            let mask = self.core_mask(cores);
            if self.send_job(*pid, mask, cores, JobKind::User) {
                applied += 1;
            } else {
                failed += 1;
                last_err = "后台工作线程不可用".into();
            }
        }
        self.rebuild_rows();

        if pids.is_empty() {
            self.notify(
                format!("已记忆「{}」{} 核（启动时自动应用）", name, cores),
                false,
            );
        } else if applied > 0 {
            if failed == 0 {
                self.notify(format!("已限制「{}」为 {} 核", name, cores), false);
            } else {
                self.notify(
                    format!(
                        "已限制「{}」为 {} 核（{} 个实例权限不足）",
                        name, cores, failed
                    ),
                    true,
                );
            }
        } else {
            self.notify(
                format!(
                    "已记忆「{}」{} 核，但应用失败：{}",
                    name, cores, last_err
                ),
                true,
            );
        }
    }

    /// 清除某个 exe 的核心记忆并恢复全部核心（等价于 set_rule(全部核心)）。
    pub fn clear_rule(&mut self, exe_path: &str) {
        let all = self.all_cores();
        self.set_rule(exe_path, all);
    }

    /// 每帧由 UI 轻调用：异步结果回收、按节奏后台扫描新进程并自动套用规则。
    pub fn tick(&mut self, panel_visible: bool, process_page_visible: bool) {
        self.drain_done();
        self.drain_scan();
        if self.last_topology_at.elapsed() >= TOPOLOGY_REFRESH_INTERVAL
            && self.refresh_topology()
        {
            self.rebuild_rows();
        }
        let interval = if process_page_visible {
            SCAN_INTERVAL_PAGE
        } else if panel_visible {
            SCAN_INTERVAL_PANEL
        } else {
            SCAN_INTERVAL_HIDDEN
        };
        if !self.scan_inflight
            && self.scan_tx.is_some()
            && self.last_scan_at.elapsed() >= interval
        {
            let _ = self.start_scan();
        }
    }

    pub fn shutdown(&mut self) {
        // 1) 先让亲和性工作线程停下并等它退出，防止同步恢复后又有排队中的任务重新套用限制
        self.job_stop.store(true, Ordering::SeqCst);
        if let Some(tx) = &self.job_tx {
            let _ = tx.send(CoreJob {
                pid: 0,
                mask: 0,
                cores: 0,
                kind: JobKind::Stop,
            });
        }
        if let Some(handle) = self.job_thread.take() {
            let _ = handle.join();
        }
        self.job_tx = None;
        self.scan_tx = None;
        // 2) 同步恢复所有已限制进程的原始亲和性
        let pids: Vec<u32> = self.managed.keys().copied().collect();
        for pid in pids {
            if let Some(m) = self.managed.remove(&pid) {
                let mask = self.restore_mask_for(Some(m.orig_affinity));
                if mask != 0 {
                    let _ = native::set_process_affinity_all_threads(pid, mask);
                }
            }
        }
        self.rows.clear();
        self.snapshot.clear();
    }
}

#[cfg(windows)]
fn restore_power_scheme(guid: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let ok = Command::new("powercfg.exe")
        .args(["/setactive", guid])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok { Ok(()) } else { Err("恢复原电源方案失败".into()) }
}

#[cfg(not(windows))]
fn restore_power_scheme(_guid: &str) -> Result<(), String> {
    Ok(())
}