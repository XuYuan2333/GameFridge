//! 游戏冰箱：冻结 / 解冻进程（挂起线程、静音、最小化、裁剪工作集回收内存）。
//! 逻辑沿用 HaloDeck / GameFridge v2.1。
use crate::audio;
use crate::native::{self, WindowEntry};
use crate::store::{self, FrozenRecord, Settings};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

const ANTICHEAT_HINTS: &[&str] = &[
    "easyanticheat",
    "start_protected_game",
    "battleye",
    "beservice",
    "vgk.sys",
    "vgc.exe",
    "anticheatexpert",
    "sguard",
    "ace-guard",
    "ace-base",
    "ace-ssc",
    "eaaaticheat",
    "eaaanticheat",
    "randgrid.sys",
    "denuvoanticheat",
    "nprotect",
    "gameguard",
    "xigncode",
    "wellbia",
];

/// 粗筛：扫目标 exe 所在目录（2 层）的文件名，命中反作弊特征就返回名字。
pub fn detect_anti_cheat(pid: u32) -> Option<String> {
    let path = native::get_executable_path(pid)?;
    let exe_dir = Path::new(&path).parent()?.to_path_buf();
    if !exe_dir.is_dir() {
        return None;
    }
    let mut queue: VecDeque<(std::path::PathBuf, u32)> = VecDeque::new();
    queue.push_back((exe_dir, 0));
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs: Vec<std::path::PathBuf> = Vec::new();
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if p.is_file() {
                if ANTICHEAT_HINTS.iter().any(|h| name.contains(h)) {
                    return Some(name);
                }
            } else if p.is_dir() && depth < 2 {
                if matches!(name.as_str(), "archive" | "paks" | "shaders" | "movies") {
                    continue;
                }
                subdirs.push(p);
            }
        }
        for d in subdirs {
            queue.push_back((d, depth + 1));
        }
    }
    None
}

/// 丢弃已退出、进程名不符、或启动时间对不上的记录（防 PID 复用）。
pub fn prune(records: Vec<FrozenRecord>) -> Vec<FrozenRecord> {
    records
        .into_iter()
        .filter(|rec| {
            if rec.pid == 0 || !native::is_process_alive(rec.pid, &rec.process_name) {
                return false;
            }
            if rec.start_ticks_utc > 0 {
                if let Some(live) = native::process_start_ticks(rec.pid) {
                    if (live - rec.start_ticks_utc).abs() > 50_000_000 {
                        return false;
                    }
                }
            }
            true
        })
        .collect()
}

pub fn load_valid_frozen() -> Option<FrozenRecord> {
    prune(store::load_frozen()).into_iter().next()
}

fn title_for(pid: u32) -> String {
    let hwnd = native::find_main_window(pid);
    if !hwnd.is_null() {
        let t = native::window_title_of(hwnd);
        if !t.trim().is_empty() {
            return t;
        }
    }
    native::process_name(pid).unwrap_or_else(|| pid.to_string())
}

/// 冻结目标进程。返回记录与过程细节（"线程已挂起 · 已静音 · 释放 xxx MB"）。
pub fn freeze(
    pid: u32,
    mute: bool,
    minimize: bool,
    trim: bool,
    force: bool,
) -> Result<(FrozenRecord, Vec<String>), String> {
    let proc_name = native::process_name(pid).ok_or_else(|| "进程不存在或无法访问。".to_string())?;
    if native::is_protected_name(&proc_name.to_lowercase()) {
        return Err(format!("安全保护：拒绝冻结系统进程 {}。", proc_name));
    }
    if !force {
        if let Some(hit) = detect_anti_cheat(pid) {
            return Err(format!(
                "检测到反作弊特征（{}），已拒绝冻结以防掉线或封号。",
                hit
            ));
        }
    }
    let start_ticks = native::process_start_ticks(pid).unwrap_or(0);
    let ws_before = native::process_working_set(pid);

    let mut details: Vec<String> = Vec::new();

    // 1) 先静音：挂起瞬间声卡缓冲里还有残留，不静音会"滋"一下
    let mut muted_by_fridge = false;
    let mut was_muted_before = false;
    if mute {
        if let Some(was) = audio::set_muted(pid, true) {
            muted_by_fridge = true;
            was_muted_before = was;
            if !was {
                details.push("已静音".into());
            }
        }
    }

    // 2) 先最小化：进程还活着时窗口才会正常响应
    if minimize {
        let hwnd = native::find_main_window(pid);
        if !hwnd.is_null() && native::is_window(hwnd) && !native::is_iconic(hwnd) {
            native::show_window_async(hwnd, native::SW_MINIMIZE);
            thread::sleep(Duration::from_millis(50));
        }
    }

    // 3) 打开句柄（拿不到 SET_QUOTA 就只申请挂起权限，放弃 trim）
    let mut can_trim = trim;
    let mut handle = unsafe { native::OpenProcess(native::FRIDGE_ACCESS, 0, pid) };
    if handle.is_null() {
        can_trim = false;
        handle = unsafe { native::OpenProcess(native::PROCESS_SUSPEND_RESUME, 0, pid) };
    }
    if handle.is_null() {
        let err = unsafe { native::GetLastError() };
        if muted_by_fridge && !was_muted_before {
            audio::set_muted(pid, false);
        }
        return Err(format!(
            "无法获取进程句柄（Win32={}），可能需要管理员权限。",
            err
        ));
    }

    let mut released_mb: i32 = 0;
    let suspend_status;
    unsafe {
        suspend_status = native::NtSuspendProcess(handle);
    }
    if suspend_status < 0 {
        unsafe { native::CloseHandle(handle) };
        if muted_by_fridge && !was_muted_before {
            audio::set_muted(pid, false);
        }
        return Err(format!(
            "挂起失败（NTSTATUS=0x{:08X}），可能需要管理员权限。",
            suspend_status as u32
        ));
    }
    details.push("线程已挂起".into());

    // 4) 回收工作集（必须在挂起之后，否则进程立刻把页踩回来）
    if can_trim && native::empty_working_set(handle) {
        let ws_after = native::process_working_set(pid);
        if ws_before > ws_after {
            released_mb = ((ws_before - ws_after) as f64 / 1_048_576.0).round() as i32;
        }
        if released_mb >= 10 {
            details.push(format!("释放 {} MB", released_mb));
        }
    }
    unsafe { native::CloseHandle(handle) };

    let record = FrozenRecord {
        pid,
        process_name: proc_name,
        display_name: title_for(pid),
        start_ticks_utc: start_ticks,
        was_muted_before,
        muted_by_fridge,
        released_ram_mb: released_mb,
        frozen_at_utc: store::now_iso_utc(),
        exe_path: native::get_executable_path(pid).unwrap_or_default(),
    };

    // 单槽语义：同一时刻只保留一个冻结记录
    store::save_frozen(std::slice::from_ref(&record));
    Ok((record, details))
}

/// 解冻单个进程。返回是否成功恢复。
pub fn thaw(record: &FrozenRecord, restore_window: bool) -> bool {
    let Some(name) = native::process_name(record.pid) else {
        return false;
    };
    if !name.eq_ignore_ascii_case(&record.process_name) {
        return false;
    }
    let handle = unsafe { native::OpenProcess(native::PROCESS_SUSPEND_RESUME, 0, record.pid) };
    if handle.is_null() {
        return false;
    }
    let mut ok = false;
    for _ in 0..8 {
        let st = unsafe { native::NtResumeProcess(handle) };
        if st < 0 {
            break;
        }
        ok = true;
        if !native::is_effectively_suspended(record.pid) {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    unsafe { native::CloseHandle(handle) };
    if ok && native::is_effectively_suspended(record.pid) {
        ok = false;
    }
    if !ok {
        return false;
    }

    if record.muted_by_fridge && !record.was_muted_before {
        audio::set_muted(record.pid, false);
    }
    if restore_window {
        let pid = record.pid;
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            let hwnd = native::find_main_window(pid);
            if hwnd.is_null() || !native::is_window(hwnd) {
                return;
            }
            if native::is_iconic(hwnd) {
                native::show_window_async(hwnd, native::SW_RESTORE);
                thread::sleep(Duration::from_millis(80));
            }
            native::set_foreground(hwnd);
        });
    }

    let list: Vec<FrozenRecord> = prune(store::load_frozen())
        .into_iter()
        .filter(|x| x.pid != record.pid)
        .collect();
    store::save_frozen(&list);
    true
}

pub fn thaw_all() -> i32 {
    let list = prune(store::load_frozen());
    let mut resumed = 0;
    for rec in &list {
        if thaw(rec, true) {
            resumed += 1;
        }
    }
    let remaining: Vec<FrozenRecord> = prune(store::load_frozen())
        .into_iter()
        .filter(|r| native::is_effectively_suspended(r.pid))
        .collect();
    store::save_frozen(&remaining);
    resumed
}

// ------------------------------------------------------------ 异步服务（给 UI 用）

pub enum FridgeResult {
    Frozen {
        ok: bool,
        name: String,
        path: String,
        title: String,
        record: Option<FrozenRecord>,
        details: Vec<String>,
        error: String,
    },
    Thawed {
        ok: bool,
        title: String,
    },
}

pub struct FridgeService {
    pub busy: bool,
    pub busy_text: String,
    rx: Option<Receiver<FridgeResult>>,
}

impl Default for FridgeService {
    fn default() -> Self {
        Self {
            busy: false,
            busy_text: String::new(),
            rx: None,
        }
    }
}

impl FridgeService {
    pub fn has_frozen(&self) -> bool {
        self.busy || true
    }

    /// 大按钮语义：有冻结记录 → 解冻；否则冻结目标。
    pub fn toggle(
        &mut self,
        settings: &mut Settings,
        target: Option<&WindowEntry>,
        limiter_active_pid: Option<u32>,
        frozen: Option<&FrozenRecord>,
        toasts: &mut Vec<(String, bool)>,
    ) -> bool {
        if self.busy {
            return false;
        }
        if let Some(rec) = frozen.cloned() {
            self.start_thaw(rec);
            return false;
        }
        let Some(target) = target else {
            toasts.push((
                "没有可冻结的进程：请先启动游戏，或在游戏冰箱页的列表中选定一个。".into(),
                true,
            ));
            return false;
        };
        if limiter_active_pid == Some(target.pid) {
            toasts.push(("这个游戏正在锁帧，请先关闭锁帧再冻结。".into(), true));
            return false;
        }
        let pid = target.pid;
        let name = target.name.clone();
        let path = target.exe_path.clone();
        let title = target.display_title();
        self.busy = true;
        self.busy_text = "正在冻结…".into();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            for other in prune(store::load_frozen()) {
                thaw(&other, false);
            }
            let result = match freeze(pid, true, true, true, false) {
                Ok((record, details)) => FridgeResult::Frozen {
                    ok: true,
                    name,
                    path,
                    title,
                    record: Some(record),
                    details,
                    error: String::new(),
                },
                Err(e) => FridgeResult::Frozen {
                    ok: false,
                    name,
                    path,
                    title,
                    record: None,
                    details: Vec::new(),
                    error: e,
                },
            };
            let _ = tx.send(result);
        });
        // 让调用方之后立刻保存设置（在 poll 结果时由 App 处理）
        let _ = settings;
        true
    }

    pub fn start_thaw(&mut self, rec: FrozenRecord) {
        if self.busy {
            return;
        }
        let title = rec.title();
        self.busy = true;
        self.busy_text = "正在解冻…".into();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let ok = thaw(&rec, true);
            let _ = tx.send(FridgeResult::Thawed { ok, title });
        });
    }

    pub fn poll(&mut self) -> Option<FridgeResult> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(res) => {
                self.busy = false;
                self.busy_text.clear();
                self.rx = None;
                Some(res)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.busy = false;
                self.busy_text.clear();
                self.rx = None;
                None
            }
        }
    }
}