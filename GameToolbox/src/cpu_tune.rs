//! CPU 核心控制（无驱动，仅进程亲和性）：
//!   - 把游戏限制在指定数量的物理核（同核 SMT 成对保留），核心档位按本机实际物理核动态生成；
//!   - 不修改 Windows 电源方案、不碰频率、不注入进程；
//!   - 按游戏 exe 持久化核心数量到 cpu.json，游戏切换 / 退出 / 冻结时恢复；
//!   - 亲和性应用与周期维持全部丢到后台工作线程，界面线程只做轻量读取与状态展示。
use crate::native::{self, WindowEntry};
use crate::store;
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

/// 旧式进程亲和性掩码是 usize（x64 为 64 位），单个处理器组最多 64 个逻辑处理器。
const MAX_AFFINITY_BITS: usize = 64;
/// 重新读取 CPU 拓扑的间隔：运行期 CPU 核心变化（如系统配置改变）时自动跟随。
const TOPOLOGY_REFRESH_INTERVAL: Duration = Duration::from_secs(3);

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
}

fn norm_key(s: &str) -> String {
    s.trim().replace('/', "\\").to_lowercase()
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JobKind {
    User,
    Attach,
    Enforce,
    Restore,
}

struct CoreJob {
    pid: u32,
    mask: usize,
    kind: JobKind,
}

struct CoreDone {
    pid: u32,
    kind: JobKind,
    result: Result<(), String>,
}

pub struct CpuTune {
    store: CpuStore,
    physical: Vec<u64>,
    last_topology_at: Instant,
    target_pid: u32,
    target_exe: String,
    suspended_pid: u32,
    orig_affinity: Option<usize>,
    session_cores: u8,
    /// 后台亲和性工作线程（无锁竞争，UI 线程只发消息）
    job_tx: Option<Sender<CoreJob>>,
    done_rx: Receiver<CoreDone>,
    enforce_inflight: bool,
    last_enforce_at: Instant,

    // 实时生效状态
    live_mask: usize,
    live_cores: u8,
    live_logical: u8,
    live_cpus: String,
    last_live_at: Instant,
    reassert_noticed: bool,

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
        let (job_tx, job_rx) = mpsc::channel::<CoreJob>();
        let (done_tx, done_rx) = mpsc::channel::<CoreDone>();
        let spawned = thread::Builder::new()
            .name("cpu-affinity".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let result = native::set_process_affinity_all_threads(job.pid, job.mask)
                        .map(|_| ())
                        .map_err(|e| e);
                    let _ = done_tx.send(CoreDone {
                        pid: job.pid,
                        kind: job.kind,
                        result,
                    });
                }
            })
            .is_ok();
        let all = physical.len().clamp(1, 255) as u8;
        Self {
            store,
            physical,
            last_topology_at: Instant::now(),
            target_pid: 0,
            target_exe: String::new(),
            suspended_pid: 0,
            orig_affinity: None,
            session_cores: all,
            job_tx: if spawned { Some(job_tx) } else { None },
            done_rx,
            enforce_inflight: false,
            last_enforce_at: Instant::now(),
            live_mask: 0,
            live_cores: 0,
            live_logical: 0,
            live_cpus: String::new(),
            last_live_at: Instant::now() - Duration::from_secs(2),
            reassert_noticed: false,
            toasts: Vec::new(),
        }
    }

    pub fn all_cores(&self) -> u8 {
        self.physical.len().clamp(1, MAX_AFFINITY_BITS) as u8
    }

    fn clamp_cores(&self, cores: u8) -> u8 {
        cores.clamp(1, self.all_cores().max(1))
    }

    /// 重新读取本机物理核拓扑；返回是否发生变化。
    fn refresh_topology(&mut self) -> bool {
        self.last_topology_at = Instant::now();
        let old_all = self.all_cores();
        let fresh = read_topology();
        if fresh == self.physical {
            return false;
        }
        let was_all = self.session_cores >= old_all;
        self.physical = fresh;
        let all = self.all_cores();
        // 原方案是“全部核心”时跟随新拓扑；原方案是限制核心时按新核心数重新收口。
        self.session_cores = if was_all {
            all
        } else {
            self.session_cores.min(all).max(1)
        };
        true
    }

    /// 目标游戏当前选择的核心数（未接入时读取已保存方案，默认全部物理核）。
    pub fn cores_for(&self, target: Option<&WindowEntry>) -> u8 {
        let all = self.all_cores();
        if let Some(t) = target {
            if t.pid == self.target_pid && self.target_pid != 0 {
                return self.session_cores;
            }
            if let Some(p) = self.store.find(&t.exe_path) {
                if p.cores > 0 {
                    return self.clamp_cores(p.cores);
                }
            }
        }
        all
    }

    /// 冰箱页实时状态行：实际生效的物理核 / 逻辑处理器列表。
    pub fn live_text(&self) -> String {
        if self.target_pid == 0 {
            return String::new();
        }
        if self.live_mask == 0 {
            return "读取中…".to_string();
        }
        if self.live_cpus.is_empty() {
            return format!("生效 {} 核", self.live_cores);
        }
        format!("生效 {} 核 · {}", self.live_cores, self.live_cpus)
    }

    pub fn is_limited(&self) -> bool {
        self.target_pid != 0 && self.session_cores < self.all_cores()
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

    /// 恢复目标进程原始亲和性时，剔除当前系统拓扑里不存在的位。
    fn restore_mask(&self) -> usize {
        let all = self.all_mask();
        self.orig_affinity
            .map(|m| m & all)
            .filter(|m| *m != 0)
            .unwrap_or(all)
    }

    fn send_job(&self, pid: u32, mask: usize, kind: JobKind) -> bool {
        if pid == 0 || mask == 0 {
            return false;
        }
        let Some(tx) = &self.job_tx else {
            return false;
        };
        tx.send(CoreJob { pid, mask, kind }).is_ok()
    }

    fn refresh_live(&mut self) {
        if self.target_pid == 0 {
            self.live_mask = 0;
            self.live_cores = 0;
            self.live_logical = 0;
            self.live_cpus.clear();
        } else {
            self.live_mask = native::get_process_affinity(self.target_pid).unwrap_or(0);
            let (c, l, list) = self.compute_mask_summary(self.live_mask);
            self.live_cores = c;
            self.live_logical = l;
            self.live_cpus = list;
        }
        self.last_live_at = Instant::now();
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
        let mut ids: Vec<u32> =
            (0..usize::BITS).filter(|b| mask & (1usize << b) != 0).collect();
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

    fn drain_done(&mut self) {
        loop {
            match self.done_rx.try_recv() {
                Ok(done) => {
                    if done.kind == JobKind::Enforce {
                        self.enforce_inflight = false;
                    }
                    if done.pid == self.target_pid && self.target_pid != 0 {
                        self.refresh_live();
                        if let Err(err) = done.result {
                            if matches!(done.kind, JobKind::User | JobKind::Attach) {
                                self.notify(format!("CPU 核心设置失败：{}", err), true);
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn stop_session(&mut self) {
        let pid = self.target_pid;
        if pid != 0 {
            let restore_mask = self.restore_mask();
            if restore_mask != 0 {
                // 恢复原亲和性同样放到后台线程，不阻塞切页 / 游戏退出
                self.send_job(pid, restore_mask, JobKind::Restore);
            }
        }
        self.target_pid = 0;
        self.target_exe.clear();
        self.orig_affinity = None;
        self.session_cores = self.all_cores();
        self.live_mask = 0;
        self.live_cores = 0;
        self.live_logical = 0;
        self.live_cpus.clear();
        self.enforce_inflight = false;
        self.reassert_noticed = false;
        self.last_live_at = Instant::now() - Duration::from_secs(2);
    }

    fn attach(&mut self, t: &WindowEntry) {
        // 接入新游戏前重新读一次实际物理核，保证档位与当前机器一致。
        self.refresh_topology();
        let all = self.all_cores();
        let cores = self
            .store
            .find(&t.exe_path)
            .map(|p| self.clamp_cores(p.cores))
            .unwrap_or(all);
        self.target_pid = t.pid;
        self.target_exe = t.exe_path.clone();
        self.orig_affinity = native::get_process_affinity(t.pid);
        self.session_cores = cores;
        self.reassert_noticed = false;
        self.enforce_inflight = false;
        self.last_enforce_at = Instant::now();
        if cores < all {
            let mask = self.core_mask(cores);
            let _ = self.send_job(t.pid, mask, JobKind::Attach);
        }
        self.refresh_live();
    }

    /// 用户手动选择核心数：立即保存并异步应用到当前目标游戏。
    pub fn apply_cores(&mut self, cores: u8, target: Option<&WindowEntry>) {
        let Some(t) = target else {
            self.notify("没有可设置的游戏目标", true);
            return;
        };
        if t.pid != self.target_pid || self.target_pid == 0 {
            if self.target_pid != 0 {
                self.stop_session();
            }
            self.attach(t);
        }
        let all = self.all_cores();
        let cores = self.clamp_cores(cores);
        self.session_cores = cores;
        self.reassert_noticed = false;
        self.store.upsert(CpuProfile {
            exe_path: t.exe_path.clone(),
            cores,
        });
        self.store.save();

        if cores >= all {
            // 恢复完整物理核（保留当前进程亲和的原始上限）
            let mask = self.restore_mask();
            let _ = self.send_job(t.pid, mask, JobKind::User);
        } else {
            if self.orig_affinity.is_none() {
                self.orig_affinity = native::get_process_affinity(t.pid);
            }
            let mask = self.core_mask(cores);
            let _ = self.send_job(t.pid, mask, JobKind::User);
        }
        self.last_enforce_at = Instant::now();
        let msg = if cores >= all {
            format!("已恢复全部 {} 核", cores)
        } else {
            format!("已限制为 {} 核", cores)
        };
        self.notify(msg, false);
    }

    /// 每帧由 UI 轻调用：没有目标时自动复原；目标切换 / 冻结时恢复；其余时间异步维持亲和性。
    pub fn tick(&mut self, target: Option<&WindowEntry>, frozen_pid: u32) {
        self.drain_done();
        let Some(t) = target else {
            self.suspended_pid = 0;
            if self.target_pid != 0 {
                self.stop_session();
            }
            return;
        };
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
            self.attach(t);
        }
        if self.target_pid == 0 {
            return;
        }
        let now = Instant::now();
        // 运行期每 3 秒重读一次物理核拓扑；若核心数变化，自动重新应用/恢复亲和性。
        if now.duration_since(self.last_topology_at) >= TOPOLOGY_REFRESH_INTERVAL
            && self.refresh_topology()
        {
            let all = self.all_cores();
            let mask = if self.session_cores < all {
                self.core_mask(self.session_cores)
            } else {
                self.restore_mask()
            };
            self.reassert_noticed = false;
            self.last_enforce_at = now;
            self.enforce_inflight = true;
            if !self.send_job(self.target_pid, mask, JobKind::Enforce) {
                self.enforce_inflight = false;
            }
            self.refresh_live();
        }
        if now.duration_since(self.last_live_at) >= Duration::from_millis(450) {
            self.refresh_live();
        }
        // 引擎可能新建线程或改写亲和性：每 1.6s 异步重设一次全部线程亲和性
        if self.session_cores < self.all_cores()
            && !self.enforce_inflight
            && now.duration_since(self.last_enforce_at) >= Duration::from_millis(1600)
        {
            self.last_enforce_at = now;
            self.enforce_inflight = true;
            let want = self.core_mask(self.session_cores);
            let actual = native::get_process_affinity(self.target_pid).unwrap_or(0);
            if actual != want && !self.reassert_noticed {
                self.reassert_noticed = true;
                self.notify("检测到核心亲和性被改写，已重新应用限制", false);
            }
            if !self.send_job(self.target_pid, want, JobKind::Enforce) {
                self.enforce_inflight = false;
            }
        }
    }

    pub fn shutdown(&mut self) {
        // 退出工具箱时必须同步恢复一次，保证工作线程先于本进程结束也不会把游戏留在限制核心状态
        let pid = self.target_pid;
        if pid != 0 {
            let restore_mask = self.restore_mask();
            if restore_mask != 0 {
                let _ = native::set_process_affinity_all_threads(pid, restore_mask);
            }
        }
        self.target_pid = 0;
        self.target_exe.clear();
        self.orig_affinity = None;
        self.live_mask = 0;
        self.live_cores = 0;
        self.live_cpus.clear();
        self.enforce_inflight = false;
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
